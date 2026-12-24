// SPDX-License-Identifier: MIT
//! Media snapshots and player/queue models.

/// Maximum players kept in a discovered list.
pub const MAX_PLAYER_LIST: usize = 32;
/// Maximum queue entries parsed from a player.
pub const MAX_QUEUE_ENTRIES: usize = 256;
/// Maximum characters kept in a text field.
pub const MAX_TEXT_FIELD: usize = 256;
/// Maximum characters kept in an artwork URL.
pub const MAX_ART_URL_FIELD: usize = 2048;
/// `playerctl --format` template for a summary of all players.
pub const PLAYERCTL_SUMMARY_FORMAT: &str =
    "{{playerInstance}}\t{{playerName}}\t{{status}}\t{{title}}\t{{artist}}";
/// `playerctl --format` template for one player's metadata record.
///
/// The literal `art=` marker separates optional metadata from an artist field
/// that may itself contain tabs in legacy fixtures.
pub const PLAYERCTL_METADATA_FORMAT: &str =
    "{{status}}\t{{playerName}}\t{{title}}\t{{artist}}\tart={{mpris:artUrl}}\tpos={{position}}\tlen={{mpris:length}}";

/// Playback states reported by MPRIS players.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PlaybackState {
    Playing,
    Paused,
}

/// Repeat mode reported by `org.mpris.MediaPlayer2.Player.LoopStatus`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum LoopStatus {
    #[default]
    None,
    Track,
    Playlist,
}

impl LoopStatus {
    pub fn parse(value: &str) -> Option<Self> {
        let trimmed = value.trim();
        if trimmed.eq_ignore_ascii_case("None") {
            Some(Self::None)
        } else if trimmed.eq_ignore_ascii_case("Track") {
            Some(Self::Track)
        } else if trimmed.eq_ignore_ascii_case("Playlist") {
            Some(Self::Playlist)
        } else {
            None
        }
    }

    pub const fn as_mpris_str(self) -> &'static str {
        match self {
            Self::None => "None",
            Self::Track => "Track",
            Self::Playlist => "Playlist",
        }
    }

    /// Lucid cycle order (`Mpris.qml`): None -> Playlist -> Track -> None.
    pub const fn next(self) -> Self {
        match self {
            Self::None => Self::Playlist,
            Self::Playlist => Self::Track,
            Self::Track => Self::None,
        }
    }
}

/// Live MPRIS capability flags, identity and mutable control state.
/// Optional fields are `None` when the player does not expose that property.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct MediaControls {
    pub identity: Option<String>,
    pub can_control: bool,
    pub can_play: bool,
    pub can_pause: bool,
    pub can_go_next: bool,
    pub can_go_previous: bool,
    pub can_seek: bool,
    pub can_raise: bool,
    pub volume: Option<f64>,
    pub shuffle: Option<bool>,
    pub loop_status: Option<LoopStatus>,
    /// True once a real MPRIS `GetAll` response populated these fields.
    pub loaded: bool,
}

impl MediaControls {
    /// Optimistic transport before the first D-Bus query resolves; optional
    /// controls stay `None` so unsupported buttons never flash in.
    pub fn pending() -> Self {
        Self {
            identity: None,
            can_control: true,
            can_play: true,
            can_pause: true,
            can_go_next: true,
            can_go_previous: true,
            can_seek: true,
            can_raise: false,
            volume: None,
            shuffle: None,
            loop_status: None,
            loaded: false,
        }
    }

    pub fn can_toggle_playing(&self) -> bool {
        self.can_control && (self.can_play || self.can_pause)
    }

    pub fn can_go_previous_now(&self) -> bool {
        self.can_control && self.can_go_previous
    }

    pub fn can_go_next_now(&self) -> bool {
        self.can_control && self.can_go_next
    }

    pub fn can_seek_now(&self) -> bool {
        self.can_control && self.can_seek
    }

    pub fn shuffle_supported(&self) -> bool {
        self.shuffle.is_some()
    }

    pub fn loop_supported(&self) -> bool {
        self.loop_status.is_some()
    }

    pub fn volume_supported(&self) -> bool {
        self.volume.is_some()
    }

    pub fn can_set_shuffle(&self) -> bool {
        self.can_control && self.shuffle.is_some()
    }

    pub fn can_set_loop(&self) -> bool {
        self.can_control && self.loop_status.is_some()
    }

    pub fn can_set_volume(&self) -> bool {
        self.can_control && self.volume.is_some()
    }
}

/// One player's media snapshot.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MediaStatus {
    pub player: String,
    pub status: PlaybackState,
    pub title: String,
    pub artist: String,
    /// Local or remote MPRIS art URL, sanitized and capped at 2048 chars.
    pub art_url: Option<String>,
    /// Playback position in milliseconds (playerctl microseconds / 1000).
    pub position_ms: Option<u64>,
    /// Track length in milliseconds (`mpris:length` microseconds / 1000).
    pub length_ms: Option<u64>,
}

/// One discovered MPRIS player.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PlayerSummary {
    pub instance: String,
    pub name: String,
    pub status: Option<PlaybackState>,
    pub title: String,
    pub artist: String,
}

/// One entry of an MPRIS track list.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct QueueEntry {
    pub title: String,
    pub artist: String,
    pub art_url: Option<String>,
    pub length_ms: Option<u64>,
}

/// A track list with the entry matching the current track.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct QueueModel {
    pub entries: Vec<QueueEntry>,
    pub current: Option<usize>,
}

impl QueueModel {
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn current_entry(&self) -> Option<&QueueEntry> {
        self.current.and_then(|index| self.entries.get(index))
    }

    pub fn set_entries(&mut self, entries: Vec<QueueEntry>) {
        self.entries = entries;
        if self
            .current
            .is_some_and(|index| index >= self.entries.len())
        {
            self.current = None;
        }
    }

    pub fn sync_current(&mut self, title: &str, artist: &str) {
        let title = title.trim();
        let artist = artist.trim();
        if title.is_empty() {
            self.current = None;
            return;
        }
        self.current = self.entries.iter().position(|entry| {
            entry.title.trim().eq_ignore_ascii_case(title)
                && (artist.is_empty()
                    || entry.artist.trim().is_empty()
                    || entry.artist.trim().eq_ignore_ascii_case(artist))
        });
    }
}
