// SPDX-License-Identifier: MIT
//! Allowlisted MPRIS transport actions and smooth wheel accumulation.

use crate::runner::{spawn_detached, CommandRunner};

use super::{sanitize_player_instance, LoopStatus};

/// Runs one media helper command, returning stdout or `None` on failure.
///
/// Mirrors the shell's command runner so the same fake runner can be used
/// across both layers.
pub trait MediaRunner: Send + Sync {
    fn run(&self, program: &str, args: &[&str]) -> Option<String>;
}

impl<F> MediaRunner for F
where
    F: Fn(&str, &[&str]) -> Option<String> + Send + Sync,
{
    fn run(&self, program: &str, args: &[&str]) -> Option<String> {
        self(program, args)
    }
}

/// Real-process media runner: errors become `None`, like the shell's runner.
#[derive(Clone, Copy, Debug, Default)]
pub struct MediaProcessRunner;

impl MediaRunner for MediaProcessRunner {
    fn run(&self, program: &str, args: &[&str]) -> Option<String> {
        crate::runner::ProcessRunner::new().run(program, args).ok()
    }
}

/// Allowed `playerctl` transport actions. Commands are matched against this
/// closed list so no caller-provided text can reach the process arguments.
pub fn media_command_args(command: &str) -> Option<&'static [&'static str]> {
    match command {
        "play-pause" => Some(&["play-pause"]),
        "play" => Some(&["play"]),
        "pause" => Some(&["pause"]),
        "next" => Some(&["next"]),
        "previous" => Some(&["previous"]),
        _ => None,
    }
}

/// Spawns `playerctl <command>` detached, reaping it off the UI thread.
pub fn send_media_command(command: &str) -> bool {
    let Some(args) = media_command_args(command) else {
        return false;
    };
    spawn_detached("playerctl", args)
}

/// Like [`send_media_command`], but aimed at one player's instance.
pub fn send_media_command_for(player: &str, command: &str) -> bool {
    let Some(args) = media_command_args(command) else {
        return false;
    };
    let Some(instance) = sanitize_player_instance(player) else {
        return send_media_command(command);
    };
    let player_arg = format!("--player={instance}");
    let mut full: Vec<&str> = vec![&player_arg];
    full.extend_from_slice(args);
    spawn_detached("playerctl", &full)
}

/// Asks the active media player to toggle playback.
pub fn media_play_pause() -> bool {
    send_media_command("play-pause")
}

/// Asks one specific player to toggle playback.
pub fn media_play_pause_for(player: &str) -> bool {
    send_media_command_for(player, "play-pause")
}

/// Arguments for a one-shot `playerctl position <seconds>` seek.
pub fn seek_args(seconds: f64, instance: Option<&str>) -> Option<(String, Vec<String>)> {
    if !seconds.is_finite() || seconds < 0.0 {
        return None;
    }
    let mut args = Vec::new();
    let player_arg;
    if let Some(instance) = instance.and_then(sanitize_player_instance) {
        player_arg = format!("--player={instance}");
        args.push(player_arg.clone());
    }
    args.push("position".to_owned());
    args.push(format!("{seconds:.6}"));
    Some(("playerctl".to_owned(), args))
}

/// Allowlisted `playerctl shuffle On|Off` arguments.
pub fn shuffle_args(enabled: bool, instance: Option<&str>) -> (String, Vec<String>) {
    let mut args = Vec::new();
    if let Some(instance) = instance.and_then(sanitize_player_instance) {
        args.push(format!("--player={instance}"));
    }
    args.push("shuffle".to_owned());
    args.push(if enabled { "On" } else { "Off" }.to_owned());
    ("playerctl".to_owned(), args)
}

/// Allowlisted `playerctl loop None|Track|Playlist` arguments.
pub fn loop_args(status: LoopStatus, instance: Option<&str>) -> (String, Vec<String>) {
    let mut args = Vec::new();
    if let Some(instance) = instance.and_then(sanitize_player_instance) {
        args.push(format!("--player={instance}"));
    }
    args.push("loop".to_owned());
    args.push(status.as_mpris_str().to_owned());
    ("playerctl".to_owned(), args)
}

/// Arguments for the `org.mpris.MediaPlayer2.Raise` D-Bus call.
pub fn raise_args(instance: &str) -> Option<Vec<String>> {
    let instance = sanitize_player_instance(instance)?;
    Some(vec![
        "call".to_owned(),
        "--session".to_owned(),
        "--dest".to_owned(),
        format!("org.mpris.MediaPlayer2.{instance}"),
        "--object-path".to_owned(),
        "/org/mpris/MediaPlayer2".to_owned(),
        "--method".to_owned(),
        "org.mpris.MediaPlayer2.Raise".to_owned(),
    ])
}

/// Percentage points moved per whole wheel notch over the media dialog.
pub const WHEEL_VOLUME_STEP_PERCENT: u8 = 5;
/// Milliseconds skipped per whole wheel notch over the progress bar.
pub const WHEEL_SEEK_STEP_MS: u64 = 5_000;

/// Region of the media dialog that receives a wheel event.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MediaWheelRegion {
    Volume,
    Seek,
}

/// Accumulates smooth scroll deltas (in notches, positive = up) until one
/// whole step is reached. Feed `value120 / 120.0` into [`Self::push`].
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct MediaWheelAccumulator {
    volume_remainder: f32,
    seek_remainder: f32,
}

impl MediaWheelAccumulator {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn clear(&mut self) {
        self.volume_remainder = 0.0;
        self.seek_remainder = 0.0;
    }

    pub fn push(&mut self, region: MediaWheelRegion, delta_notches: f32) -> i8 {
        let remainder = match region {
            MediaWheelRegion::Volume => &mut self.volume_remainder,
            MediaWheelRegion::Seek => &mut self.seek_remainder,
        };
        if !delta_notches.is_finite() {
            return 0;
        }
        let delta = delta_notches.clamp(-32.0, 32.0);
        *remainder = (*remainder + delta).clamp(-32.0, 32.0);
        let steps = remainder.trunc();
        *remainder -= steps;
        steps.clamp(f32::from(i8::MIN), f32::from(i8::MAX)) as i8
    }

    pub fn push_volume(&mut self, delta_notches: f32) -> i8 {
        self.push(MediaWheelRegion::Volume, delta_notches)
    }

    pub fn push_seek(&mut self, delta_notches: f32) -> i8 {
        self.push(MediaWheelRegion::Seek, delta_notches)
    }

    pub fn remainder(&self, region: MediaWheelRegion) -> f32 {
        match region {
            MediaWheelRegion::Volume => self.volume_remainder,
            MediaWheelRegion::Seek => self.seek_remainder,
        }
    }
}

/// Applies whole volume steps to a 0..=100 percentage.
pub fn wheel_volume_target(current_percent: u8, steps: i8) -> u8 {
    let current = i32::from(current_percent.min(100));
    let delta = i32::from(steps) * i32::from(WHEEL_VOLUME_STEP_PERCENT);
    (current + delta).clamp(0, 100) as u8
}

/// Applies whole seek steps to a millisecond position, clamped to the track.
pub fn wheel_seek_target(position_ms: u64, length_ms: Option<u64>, steps: i8) -> u64 {
    let delta = i128::from(steps) * i128::from(WHEEL_SEEK_STEP_MS);
    let raw = i128::from(position_ms) + delta;
    let upper = match length_ms {
        Some(length) if length > 0 => i128::from(length),
        _ => i128::from(u64::MAX),
    };
    raw.clamp(0, upper) as u64
}

/// Allowlisted wheel-driven media actions. No caller text reaches argv.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WheelCommand {
    /// Sets the active player's MPRIS volume (`playerctl volume 0.00..1.00`).
    PlayerVolume(u8),
    /// Seeks the active player to an absolute position in milliseconds.
    PlayerSeekMs(u64),
    /// Adjusts the default PipeWire/Pulse sink via `wpctl` as a fallback.
    SinkVolume(u8),
}

impl WheelCommand {
    pub const fn program(self) -> &'static str {
        match self {
            Self::PlayerVolume(_) | Self::PlayerSeekMs(_) => "playerctl",
            Self::SinkVolume(_) => "wpctl",
        }
    }

    pub fn args(self) -> Vec<String> {
        match self {
            Self::PlayerVolume(percent) => vec![
                "volume".to_owned(),
                format!("{:.2}", f32::from(percent.min(100)) / 100.0),
            ],
            Self::PlayerSeekMs(ms) => {
                vec!["position".to_owned(), format!("{:.3}", ms as f64 / 1000.0)]
            }
            Self::SinkVolume(percent) => vec![
                "set-volume".to_owned(),
                "@DEFAULT_AUDIO_SINK@".to_owned(),
                format!("{:.2}", f32::from(percent.min(100)) / 100.0),
            ],
        }
    }
}

/// Executes an allowlisted wheel command without blocking the UI.
pub fn send_wheel_command(command: WheelCommand) -> bool {
    let args = command.args();
    let refs: Vec<&str> = args.iter().map(String::as_str).collect();
    spawn_detached(command.program(), &refs)
}

/// Accumulates scroll notches and returns a player volume command once a
/// whole 5% step is crossed.
pub fn wheel_volume_step(
    accumulator: &mut MediaWheelAccumulator,
    delta_notches: f32,
    current_percent: u8,
) -> Option<WheelCommand> {
    let steps = accumulator.push_volume(delta_notches);
    (steps != 0).then(|| WheelCommand::PlayerVolume(wheel_volume_target(current_percent, steps)))
}

/// Accumulates scroll notches and returns the clamped target position plus a
/// playable seek command.
pub fn wheel_seek_step(
    accumulator: &mut MediaWheelAccumulator,
    delta_notches: f32,
    position_ms: u64,
    length_ms: Option<u64>,
) -> Option<(u64, WheelCommand)> {
    let steps = accumulator.push_seek(delta_notches);
    if steps == 0 {
        return None;
    }
    let target = wheel_seek_target(position_ms, length_ms, steps);
    Some((target, WheelCommand::PlayerSeekMs(target)))
}
