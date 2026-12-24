// SPDX-License-Identifier: MIT
//! Sysfs and `brightnessctl` backlight parsers.

use std::fs;
use std::io::Read;
use std::path::Path;

/// Reads the first valid backlight device under `root` as a percentage.
pub fn read_brightness(root: &Path) -> Option<u8> {
    let mut paths: Vec<_> = fs::read_dir(root)
        .ok()?
        .filter_map(|entry| {
            let entry = entry.ok()?;
            let path = entry.path();
            fs::metadata(&path).ok()?.is_dir().then_some(path)
        })
        .collect();
    paths.sort();
    paths
        .into_iter()
        .find_map(|path| parse_backlight_dir(&path))
}

pub fn parse_backlight_dir(dir: &Path) -> Option<u8> {
    let raw = read_sysfs_u64(&dir.join("brightness"))?;
    let max = read_sysfs_u64(&dir.join("max_brightness"))?;
    if max == 0 {
        return None;
    }
    let raw = raw.min(max) as u128;
    let max = max as u128;
    Some(((raw * 100 + max / 2) / max).min(100) as u8)
}

pub fn read_sysfs_u64(path: &Path) -> Option<u64> {
    let file = fs::File::open(path).ok()?;
    let bytes = read_bounded(file, 64)?;
    let text = std::str::from_utf8(&bytes).ok()?;
    text.trim().parse::<u64>().ok()
}

fn read_bounded(mut file: fs::File, limit: usize) -> Option<Vec<u8>> {
    let mut bytes = Vec::new();
    file.by_ref()
        .take(limit as u64)
        .read_to_end(&mut bytes)
        .ok()?;
    Some(bytes)
}

/// Parses `brightnessctl -m` (device,class,current,max,percent) output.
pub fn parse_brightnessctl(output: &str) -> Option<u8> {
    let line = output.lines().find(|line| line.contains(','))?;
    let fields: Vec<&str> = line.split(',').collect();
    if fields.len() >= 5 {
        if let Some(percent) = fields[4].trim().trim_end_matches('%').parse::<u32>().ok() {
            return Some(percent.min(100) as u8);
        }
    }
    let current = fields.get(2)?.trim().parse::<u64>().ok()?;
    let max = fields.get(3)?.trim().parse::<u64>().ok()?;
    if max == 0 {
        return None;
    }
    Some(((current.min(max) * 100 + max / 2) / max).min(100) as u8)
}
