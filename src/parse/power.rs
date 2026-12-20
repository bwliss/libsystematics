// SPDX-License-Identifier: MIT
//! Parser for `powerprofilesctl` output.

use crate::PowerProfile;

/// Parses `powerprofilesctl get` / `list` output.
pub fn parse_power_profile(output: &str) -> Option<PowerProfile> {
    for line in output.lines() {
        let line = line.trim().trim_start_matches('*').trim();
        if let Some(profile) = line
            .strip_suffix(':')
            .or_else(|| line.split_once(" [").map(|(name, _)| name))
            .and_then(PowerProfile::parse)
        {
            return Some(profile);
        }
        if let Some(profile) = PowerProfile::parse(line) {
            return Some(profile);
        }
    }
    None
}
