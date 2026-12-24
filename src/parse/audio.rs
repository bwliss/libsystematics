// SPDX-License-Identifier: MIT
//! Parsers for `wpctl` output.

use crate::AudioStatus;

/// Parses `wpctl get-volume @DEFAULT_AUDIO_SINK@` output.
pub fn parse_wpctl(output: &str) -> Option<AudioStatus> {
    let line = output.lines().find(|line| line.contains("Volume:"))?;
    let token = line.split_once("Volume:")?.1.split_whitespace().next()?;
    let value: f64 = token.replace(',', ".").parse().ok()?;
    if !value.is_finite() {
        return None;
    }
    let volume_percent = (value * 100.0).round().clamp(0.0, 100.0) as u8;
    Some(AudioStatus {
        volume_percent,
        muted: line.contains("[MUTED]"),
    })
}
