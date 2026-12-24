// SPDX-License-Identifier: MIT
//! Sysfs battery parsers.

use std::fs;
use std::path::{Path, PathBuf};

use crate::BatteryStatus;

/// Reads the first valid `BAT*` directory under `root`.
pub fn read_battery(root: &Path) -> Option<BatteryStatus> {
    let mut paths: Vec<PathBuf> = fs::read_dir(root)
        .ok()?
        .filter_map(|entry| {
            let entry = entry.ok()?;
            if !entry.file_name().to_string_lossy().starts_with("BAT") {
                return None;
            }
            let path = entry.path();
            fs::metadata(&path).ok()?.is_dir().then_some(path)
        })
        .collect();
    paths.sort();
    paths.into_iter().find_map(|path| parse_battery_dir(&path))
}

pub fn parse_battery_dir(dir: &Path) -> Option<BatteryStatus> {
    let capacity = fs::read_to_string(dir.join("capacity")).ok()?;
    let percent = capacity.trim().parse::<u32>().ok()?.min(100) as u8;
    let charging = match fs::read_to_string(dir.join("status")).ok() {
        Some(status) => match status.trim() {
            "Charging" => true,
            "Discharging" | "Full" | "Not charging" | "Unknown" | "Empty" => false,
            _ => return None,
        },
        None => false,
    };
    let present = match fs::read_to_string(dir.join("present")).ok() {
        Some(value) => match value.trim() {
            "1" => true,
            "0" => false,
            _ => return None,
        },
        None => true,
    };
    Some(BatteryStatus {
        percent,
        charging,
        present,
    })
}
