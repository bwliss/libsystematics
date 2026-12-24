// SPDX-License-Identifier: MIT
//! Parsers for `playerctl` output and MPRIS metadata dictionaries.

use std::collections::HashMap;

use zbus::zvariant::OwnedValue;

use super::{
    LoopStatus, MediaControls, MediaStatus, PlaybackState, PlayerSummary, QueueEntry,
    MAX_ART_URL_FIELD, MAX_PLAYER_LIST, MAX_QUEUE_ENTRIES, MAX_TEXT_FIELD,
};

/// Parses an MPRIS `LoopStatus` string (`None`, `Track`, or `Playlist`).
pub fn parse_loop_status(value: &str) -> Option<LoopStatus> {
    LoopStatus::parse(value)
}

/// Parses a `playerctl shuffle` status line (`On`, `Off`, `true`, `false`).
pub fn parse_shuffle_state(value: &str) -> Option<bool> {
    let trimmed = value.trim();
    if trimmed.eq_ignore_ascii_case("On") || trimmed.eq_ignore_ascii_case("true") {
        Some(true)
    } else if trimmed.eq_ignore_ascii_case("Off") || trimmed.eq_ignore_ascii_case("false") {
        Some(false)
    } else {
        None
    }
}

fn owned_bool(value: &OwnedValue) -> Option<bool> {
    value.downcast_ref::<bool>().ok()
}

fn owned_f64(value: &OwnedValue) -> Option<f64> {
    value.downcast_ref::<f64>().ok().filter(|v| v.is_finite())
}

/// Extracts capability flags, identity, volume, shuffle and loop status from
/// MPRIS root (`org.mpris.MediaPlayer2`) and player (`...Player`) property maps.
pub fn controls_from_mpris_props(
    root: &HashMap<String, OwnedValue>,
    player: &HashMap<String, OwnedValue>,
) -> MediaControls {
    let identity = root
        .get("Identity")
        .map(owned_value_string)
        .map(|value| clean_field(value.trim()))
        .filter(|value| !value.is_empty());
    let can_raise = root.get("CanRaise").and_then(owned_bool).unwrap_or(false);
    let can_play = player.get("CanPlay").and_then(owned_bool).unwrap_or(false);
    let can_pause = player.get("CanPause").and_then(owned_bool).unwrap_or(false);
    let can_go_next = player
        .get("CanGoNext")
        .and_then(owned_bool)
        .unwrap_or(false);
    let can_go_previous = player
        .get("CanGoPrevious")
        .and_then(owned_bool)
        .unwrap_or(false);
    let can_seek = player.get("CanSeek").and_then(owned_bool).unwrap_or(false);
    let can_control = player
        .get("CanControl")
        .and_then(owned_bool)
        .unwrap_or(can_play || can_pause || can_go_next || can_go_previous || can_seek);
    let volume = player
        .get("Volume")
        .and_then(owned_f64)
        .map(|v| v.clamp(0.0, 1.0));
    let shuffle = player.get("Shuffle").and_then(owned_bool);
    let loop_status = player
        .get("LoopStatus")
        .map(owned_value_string)
        .and_then(|value| parse_loop_status(&value));
    MediaControls {
        identity,
        can_control,
        can_play,
        can_pause,
        can_go_next,
        can_go_previous,
        can_seek,
        can_raise,
        volume,
        shuffle,
        loop_status,
        loaded: true,
    }
}

/// Maps an MPRIS playback status string to the two states the shell draws.
pub fn parse_playback_state(value: &str) -> Option<PlaybackState> {
    match value.trim() {
        value if value.eq_ignore_ascii_case("Playing") => Some(PlaybackState::Playing),
        value if value.eq_ignore_ascii_case("Paused") => Some(PlaybackState::Paused),
        _ => None,
    }
}

/// Parses playerctl media output: the legacy four-column record, the
/// tab-separated record from `PLAYERCTL_METADATA_FORMAT`, an unmarked
/// seven-column `status/player/title/artist/art/pos/len` record, or a
/// line-oriented `key=value` metadata dump.
pub fn parse_playerctl(output: &str) -> Option<MediaStatus> {
    if output.trim().is_empty() || output.trim().eq_ignore_ascii_case("No players found") {
        return None;
    }
    if !output.contains("\tart=") {
        if let Some(record) = parse_unmarked_extended_record(output) {
            return Some(record);
        }
    }
    if let Some(record) = parse_playerctl_record(output) {
        return Some(record);
    }
    parse_line_metadata(output)
}

/// Alias for [`parse_playerctl`] when parsing a whole metadata response.
pub fn parse_playerctl_metadata(output: &str) -> Option<MediaStatus> {
    parse_playerctl(output)
}

/// Parses one metadata line as a media snapshot.
pub fn parse_media_metadata_line(line: &str) -> Option<MediaStatus> {
    parse_playerctl(line)
}

pub fn parse_playerctl_record(output: &str) -> Option<MediaStatus> {
    let mut fields = output.splitn(4, '\t');
    let status = parse_playback_state(fields.next()?)?;
    let player = clean_field(fields.next()?);
    if player.is_empty() {
        return None;
    }
    let title = clean_field(fields.next()?);
    let rest = fields.next().unwrap_or("");
    let (artist_raw, extras) = match rest.split_once("\tart=") {
        Some((artist, after_art)) => (artist, Some(after_art)),
        None => (rest, None),
    };
    let artist = clean_field(artist_raw);
    let (art_url, position_ms, length_ms) = match extras {
        Some(extras) => parse_marked_extras(extras),
        None => (None, None, None),
    };
    Some(MediaStatus {
        player,
        status,
        title,
        artist,
        art_url,
        position_ms,
        length_ms,
    })
}

pub fn parse_marked_extras(extras: &str) -> (Option<String>, Option<u64>, Option<u64>) {
    let mut tokens = extras.split('\t');
    let art_url = clean_art_url(tokens.next().unwrap_or(""));
    let mut position_ms = None;
    let mut length_ms = None;
    for token in tokens {
        if let Some(value) = token
            .strip_prefix("pos=")
            .or_else(|| token.strip_prefix("position="))
        {
            position_ms = parse_us_to_ms(value);
        } else if let Some(value) = token
            .strip_prefix("len=")
            .or_else(|| token.strip_prefix("length="))
            .or_else(|| token.strip_prefix("mpris:length="))
        {
            length_ms = parse_us_to_ms(value);
        }
    }
    (art_url, position_ms, length_ms)
}

pub fn parse_unmarked_extended_record(output: &str) -> Option<MediaStatus> {
    let fields: Vec<&str> = output.split('\t').collect();
    if fields.len() != 7 {
        return None;
    }
    let status = parse_playback_state(fields[0])?;
    let pos_raw = fields[5].trim();
    let len_raw = fields[6].trim();
    if !(pos_raw.is_empty() || parse_us_raw(pos_raw).is_some()) {
        return None;
    }
    if !(len_raw.is_empty() || parse_us_raw(len_raw).is_some()) {
        return None;
    }
    let art_raw = fields[4].trim();
    if !art_raw.is_empty() && !(art_raw.contains(':') || art_raw.contains('/')) {
        return None;
    }
    let player = clean_field(fields[1]);
    if player.is_empty() {
        return None;
    }
    Some(MediaStatus {
        player,
        status,
        title: clean_field(fields[2]),
        artist: clean_field(fields[3]),
        art_url: clean_art_url(art_raw),
        position_ms: parse_us_to_ms(pos_raw),
        length_ms: parse_us_to_ms(len_raw),
    })
}

pub fn parse_line_metadata(output: &str) -> Option<MediaStatus> {
    let mut status: Option<PlaybackState> = None;
    let mut player: Option<String> = None;
    let mut title = String::new();
    let mut artist = String::new();
    let mut art_url: Option<String> = None;
    let mut position_ms: Option<u64> = None;
    let mut length_ms: Option<u64> = None;
    for raw_line in output.lines() {
        let line = raw_line.trim();
        if line.is_empty() || line.eq_ignore_ascii_case("No players found") {
            continue;
        }
        let (key_raw, value_raw) = if let Some(pair) = line.split_once('=') {
            pair
        } else if let Some(pair) = line.split_once('\t') {
            pair
        } else {
            let Some(index) = line.find(|ch: char| ch.is_whitespace()) else {
                continue;
            };
            (&line[..index], &line[index..])
        };
        let key: String = key_raw
            .trim()
            .to_ascii_lowercase()
            .chars()
            .filter(|ch| *ch != '_' && *ch != '-')
            .collect();
        let value = value_raw.trim();
        match key.as_str() {
            "status" | "playbackstatus" | "mpris:status" => {
                status = parse_playback_state(value);
            }
            "player" | "playername" => {
                let cleaned = clean_field(value);
                if !cleaned.is_empty() {
                    player = Some(cleaned);
                }
            }
            "title" | "xesam:title" => title = clean_field(value),
            "artist" | "xesam:artist" => artist = clean_field(value),
            "art" | "arturl" | "mpris:arturl" => art_url = clean_art_url(value),
            "pos" | "position" => position_ms = parse_us_to_ms(value),
            "len" | "length" | "mpris:length" => length_ms = parse_us_to_ms(value),
            _ => {}
        }
    }
    let status = status?;
    let player = player.filter(|value| !value.is_empty())?;
    Some(MediaStatus {
        player,
        status,
        title,
        artist,
        art_url,
        position_ms,
        length_ms,
    })
}

pub fn parse_us_raw(value: &str) -> Option<u64> {
    let cleaned = clean_field_bounded(value, 64);
    let value = cleaned.trim();
    if value.is_empty() {
        return None;
    }
    if let Ok(micros) = value.parse::<u64>() {
        return Some(micros);
    }
    let float = value.parse::<f64>().ok()?;
    if !float.is_finite() || float < 0.0 || float > u64::MAX as f64 {
        return None;
    }
    Some(float.trunc() as u64)
}

pub fn parse_us_to_ms(value: &str) -> Option<u64> {
    parse_us_raw(value).map(|micros| micros / 1000)
}

pub fn clean_art_url(field: &str) -> Option<String> {
    let cleaned = clean_field_bounded(field, MAX_ART_URL_FIELD);
    let trimmed = cleaned.trim();
    if trimmed.is_empty() {
        None
    } else {
        Some(trimmed.to_owned())
    }
}

pub fn clean_field(field: &str) -> String {
    clean_field_bounded(field, MAX_TEXT_FIELD)
}

pub fn clean_field_bounded(field: &str, limit: usize) -> String {
    field
        .chars()
        .filter(|ch| !ch.is_control())
        .take(limit)
        .collect()
}

/// Parses `playerctl -l` output, dropping the synthetic `playerctld` entry and
/// duplicate names while preserving order.
pub fn parse_playerctl_players(output: &str) -> Vec<String> {
    let mut out = Vec::new();
    for raw in output.lines() {
        let line = raw.trim();
        if line.is_empty() || line.eq_ignore_ascii_case("No players found") {
            continue;
        }
        if line.to_ascii_lowercase().contains("playerctld") {
            continue;
        }
        let clean: String = line
            .chars()
            .filter(|ch| !ch.is_control())
            .take(128)
            .collect();
        if clean.is_empty() || out.iter().any(|item| item == &clean) {
            continue;
        }
        out.push(clean);
        if out.len() >= MAX_PLAYER_LIST {
            break;
        }
    }
    out
}

/// Parses one record per line from `PLAYERCTL_SUMMARY_FORMAT` (5 fields) or the
/// shorter 4-field `instance/status/title/artist` form.
pub fn parse_player_summaries(output: &str) -> Vec<PlayerSummary> {
    let mut out: Vec<PlayerSummary> = Vec::new();
    for raw in output.lines() {
        let line = raw.trim_end_matches(['\r', '\n']);
        if line.trim().is_empty() || line.trim().eq_ignore_ascii_case("No players found") {
            continue;
        }
        let fields: Vec<&str> = line.split('\t').collect();
        let parsed = if fields.len() >= 5 {
            let instance = clean_field(fields[0]);
            if instance.is_empty() {
                continue;
            }
            let name = clean_field(fields[1]);
            let status = parse_playback_state(fields[2]);
            let title = clean_field(fields[3]);
            let artist = clean_field(fields[4]);
            PlayerSummary {
                name: if name.is_empty() {
                    instance.clone()
                } else {
                    name
                },
                instance,
                status,
                title,
                artist,
            }
        } else if fields.len() == 4 && parse_playback_state(fields[1]).is_some() {
            let instance = clean_field(fields[0]);
            if instance.is_empty() {
                continue;
            }
            PlayerSummary {
                name: instance.clone(),
                instance,
                status: parse_playback_state(fields[1]),
                title: clean_field(fields[2]),
                artist: clean_field(fields[3]),
            }
        } else {
            continue;
        };
        if let Some(existing) = out.iter_mut().find(|item| item.instance == parsed.instance) {
            *existing = parsed;
        } else {
            if out.len() >= MAX_PLAYER_LIST {
                break;
            }
            out.push(parsed);
        }
    }
    out
}

/// Parses line-oriented queue output: `title\tartist\tart=<url>\tlen=<ms>`.
pub fn parse_queue_output(output: &str) -> Vec<QueueEntry> {
    let mut out = Vec::new();
    for raw in output.lines() {
        let line = raw.trim();
        if line.is_empty() {
            continue;
        }
        let fields: Vec<&str> = line.split('\t').collect();
        let entry = if fields.len() >= 2 {
            let title = clean_field(fields[0]);
            if title.is_empty() {
                continue;
            }
            let artist = clean_field(fields[1]);
            let mut art_url = None;
            let mut length_ms = None;
            for token in fields.iter().skip(2) {
                if let Some(value) = token.strip_prefix("art=") {
                    art_url = clean_art_url(value);
                } else if let Some(value) = token.strip_prefix("len=") {
                    length_ms = value.trim().parse::<u64>().ok().map(|ms| ms / 1000);
                }
            }
            QueueEntry {
                title,
                artist,
                art_url,
                length_ms,
            }
        } else {
            QueueEntry {
                title: clean_field(line),
                ..QueueEntry::default()
            }
        };
        out.push(entry);
        if out.len() >= MAX_QUEUE_ENTRIES {
            break;
        }
    }
    out
}

/// Converts MPRIS TrackList metadata dictionaries (`aa{sv}`) into queue entries.
pub fn queue_from_mpris_metadata(metadata: &[HashMap<String, OwnedValue>]) -> Vec<QueueEntry> {
    let mut out = Vec::new();
    for map in metadata {
        let title = map
            .get("xesam:title")
            .map(owned_value_string)
            .unwrap_or_default()
            .trim()
            .chars()
            .filter(|ch| !ch.is_control())
            .take(MAX_TEXT_FIELD)
            .collect::<String>();
        if title.is_empty() && map.is_empty() {
            continue;
        }
        let artist = map
            .get("xesam:artist")
            .map(owned_value_artist)
            .unwrap_or_default();
        let art_url = map
            .get("mpris:artUrl")
            .map(owned_value_string)
            .and_then(|value| clean_art_url(&value));
        let length_ms = map.get("mpris:length").and_then(|value| {
            i64::try_from(value)
                .ok()
                .filter(|micros| *micros >= 0)
                .map(|micros| micros as u64 / 1000)
                .or_else(|| u64::try_from(value).ok().map(|micros| micros / 1000))
        });
        out.push(QueueEntry {
            title,
            artist,
            art_url,
            length_ms,
        });
        if out.len() >= MAX_QUEUE_ENTRIES {
            break;
        }
    }
    out
}

pub(crate) fn owned_value_string(value: &OwnedValue) -> String {
    value
        .try_clone()
        .ok()
        .and_then(|owned| String::try_from(owned).ok())
        .unwrap_or_default()
}

pub(crate) fn owned_value_artist(value: &OwnedValue) -> String {
    if let Ok(artists) = value.try_clone().and_then(Vec::<String>::try_from) {
        return artists
            .into_iter()
            .map(|artist| clean_field(&artist))
            .filter(|artist| !artist.is_empty())
            .collect::<Vec<_>>()
            .join(", ");
    }
    clean_field(&owned_value_string(value))
}
