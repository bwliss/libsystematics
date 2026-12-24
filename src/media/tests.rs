// SPDX-License-Identifier: MIT
//! Unit tests for player discovery, metadata parsing and transport commands.

use super::*;
use std::collections::HashMap;
use zbus::zvariant::{OwnedValue, Value};

#[test]
fn playerctl_parses_extended_metadata_and_bounds_fields() {
    let record = format!(
        "Playing\tLucid\tSong\tArtist\tart=file:///tmp/a%20b.jpg\tpos=42567890\tlen=180000000\n"
    );
    let status = parse_playerctl_metadata(&record).unwrap();
    assert_eq!(status.player, "Lucid");
    assert_eq!(status.status, PlaybackState::Playing);
    assert_eq!(status.title, "Song");
    assert_eq!(status.artist, "Artist");
    assert_eq!(status.art_url.as_deref(), Some("file:///tmp/a%20b.jpg"));
    assert_eq!(status.position_ms, Some(42_567));
    assert_eq!(status.length_ms, Some(180_000));

    let lines = "status=Paused\nplayerName=Spotify\nxesam:title=Song\nmpris:length=9000\n";
    let status = parse_playerctl(lines).unwrap();
    assert_eq!(status.status, PlaybackState::Paused);
    assert_eq!(status.length_ms, Some(9));
    assert_eq!(parse_playerctl("No players found\n"), None);
    assert_eq!(parse_playerctl("Stopped\tPlayer\tTitle\tArtist"), None);

    let long_title = "x".repeat(300);
    let status = parse_playerctl(&format!("Paused\tPlay\ter\n{long_title}\tArtist\n")).unwrap();
    assert_eq!(status.title.len(), MAX_TEXT_FIELD);
    assert_eq!(status.artist, "Artist");
}

#[test]
fn player_discovery_deduplicates_and_selects_preferred_player() {
    let names = parse_playerctl_players("spotify\nfirefox.instance123\nplayerctld\nspotify\n");
    assert_eq!(names, vec!["spotify", "firefox.instance123"]);
    let summaries = parse_player_summaries(
        "spotify\tSpotify\tPlaying\tSong\tArtist\nfirefox.instance123\tFirefox\tPaused\tVideo\tChannel\n",
    );
    assert_eq!(summaries.len(), 2);
    assert_eq!(select_active_player(&summaries, None), Some(0));
    assert_eq!(select_active_player(&summaries, Some("firefox")), Some(1));

    let collected = collect_players(&|program: &str, args: &[&str]| {
        if program == "playerctl" && args.contains(&"-l") {
            Some("mpv\nvlc\nplayerctld\n".to_owned())
        } else {
            None
        }
    });
    assert_eq!(
        collected
            .iter()
            .map(|p| p.instance.as_str())
            .collect::<Vec<_>>(),
        vec!["mpv", "vlc"]
    );

    let mut switcher = PlayerSwitcher::new();
    switcher.update(summaries);
    assert_eq!(switcher.active_instance(), Some("spotify"));
    assert_eq!(switcher.cycle().as_deref(), Some("firefox.instance123"));
    assert!(switcher.select("Spotify"));
    assert!(!switcher.select("missing"));
}

#[test]
fn queue_parses_playerctl_and_mpris_metadata() {
    let entries =
        parse_queue_output("First\tArtist\tart=file:///tmp/a.jpg\tlen=180000000\nSecond\t\n");
    assert_eq!(entries.len(), 2);
    assert_eq!(entries[0].art_url.as_deref(), Some("file:///tmp/a.jpg"));
    assert_eq!(entries[0].length_ms, Some(180_000));

    let mut map = HashMap::new();
    map.insert(
        "xesam:title".to_owned(),
        OwnedValue::try_from(Value::from("Queued")).unwrap(),
    );
    let mpris = queue_from_mpris_metadata(&[map]);
    assert_eq!(mpris[0].title, "Queued");
}

#[test]
fn transport_commands_are_allowlisted() {
    assert_eq!(media_command_args("play-pause"), Some(&["play-pause"][..]));
    assert_eq!(media_command_args("play-pause; rm -rf /"), None);
    assert_eq!(send_media_command("play-pause; rm -rf /"), false);
    assert!(send_media_command_for("bad instance!", "play-pause"));
    assert!(raise_args("bad instance!").is_none());
    assert_eq!(
        raise_args("spotify").unwrap()[3],
        "org.mpris.MediaPlayer2.spotify"
    );
    let (program, args) = seek_args(12.5, Some("spotify")).unwrap();
    assert_eq!(program, "playerctl");
    assert_eq!(args, ["--player=spotify", "position", "12.500000"]);
    assert!(seek_args(f64::NAN, None).is_none());
}

#[test]
fn wheel_steps_accumulate_and_clamp() {
    let mut acc = MediaWheelAccumulator::new();
    assert_eq!(acc.push_volume(0.4), 0);
    assert_eq!(acc.push_volume(0.4), 0);
    assert_eq!(acc.push_volume(0.4), 1);
    assert_eq!(wheel_volume_target(98, 3), 100);
    assert_eq!(wheel_seek_target(118_000, Some(120_000), 3), 120_000);
    let mut acc = MediaWheelAccumulator::new();
    assert_eq!(wheel_volume_step(&mut acc, 0.5, 50), None);
    assert_eq!(
        wheel_volume_step(&mut acc, 0.5, 50),
        Some(WheelCommand::PlayerVolume(55))
    );
    assert_eq!(
        WheelCommand::PlayerSeekMs(12_345).args(),
        ["position", "12.345"]
    );
}

#[test]
fn loop_status_cycles_like_lucid_and_parses_strictly() {
    assert_eq!(LoopStatus::None.next(), LoopStatus::Playlist);
    assert_eq!(LoopStatus::Playlist.next(), LoopStatus::Track);
    assert_eq!(LoopStatus::Track.next(), LoopStatus::None);
    assert_eq!(parse_loop_status("none"), Some(LoopStatus::None));
    assert_eq!(parse_loop_status("Playlist"), Some(LoopStatus::Playlist));
    assert_eq!(parse_loop_status("TRACK"), Some(LoopStatus::Track));
    assert_eq!(parse_loop_status("bogus"), None);
    assert_eq!(parse_shuffle_state("On"), Some(true));
    assert_eq!(parse_shuffle_state("off"), Some(false));
    assert_eq!(parse_shuffle_state("maybe"), None);
    assert_eq!(
        shuffle_args(true, Some("spotify")).1,
        ["--player=spotify", "shuffle", "On"]
    );
    assert_eq!(shuffle_args(false, None).1, ["shuffle", "Off"]);
    assert_eq!(
        loop_args(LoopStatus::Track, Some("vlc")).1,
        ["--player=vlc", "loop", "Track"]
    );
}

#[test]
fn controls_from_mpris_props_honours_missing_and_readonly_capabilities() {
    let mut root = HashMap::new();
    root.insert(
        "Identity".to_owned(),
        OwnedValue::try_from(Value::from("Spotify")).unwrap(),
    );
    root.insert("CanRaise".to_owned(), OwnedValue::from(true));

    let mut player = HashMap::new();
    player.insert("CanControl".to_owned(), OwnedValue::from(true));
    player.insert("CanPlay".to_owned(), OwnedValue::from(true));
    player.insert("CanPause".to_owned(), OwnedValue::from(true));
    player.insert("CanGoNext".to_owned(), OwnedValue::from(true));
    player.insert("CanGoPrevious".to_owned(), OwnedValue::from(false));
    player.insert("CanSeek".to_owned(), OwnedValue::from(true));
    player.insert("Volume".to_owned(), OwnedValue::from(1.4_f64));
    player.insert("Shuffle".to_owned(), OwnedValue::from(true));
    player.insert(
        "LoopStatus".to_owned(),
        OwnedValue::try_from(Value::from("Playlist")).unwrap(),
    );

    let full = controls_from_mpris_props(&root, &player);
    assert!(full.loaded);
    assert_eq!(full.identity.as_deref(), Some("Spotify"));
    assert!(full.can_raise);
    assert!(full.can_toggle_playing());
    assert!(full.can_go_next_now());
    assert!(!full.can_go_previous_now());
    assert!(full.can_seek_now());
    assert_eq!(full.volume, Some(1.0));
    assert_eq!(full.shuffle, Some(true));
    assert_eq!(full.loop_status, Some(LoopStatus::Playlist));
    assert!(full.can_set_shuffle() && full.can_set_loop() && full.can_set_volume());

    let restricted = controls_from_mpris_props(&HashMap::new(), &HashMap::new());
    assert!(!restricted.can_control);
    assert!(!restricted.shuffle_supported());
    assert!(!restricted.loop_supported());
    assert!(!restricted.volume_supported());
    assert!(!restricted.can_set_shuffle());

    let mut readonly = player.clone();
    readonly.insert("CanControl".to_owned(), OwnedValue::from(false));
    let ro = controls_from_mpris_props(&root, &readonly);
    assert!(ro.shuffle_supported() && ro.loop_supported() && ro.volume_supported());
    assert!(!ro.can_set_shuffle() && !ro.can_set_loop() && !ro.can_set_volume());
    assert!(!ro.can_toggle_playing() && !ro.can_seek_now());
}
