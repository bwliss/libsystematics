// SPDX-License-Identifier: MIT
//! Parsers for `bluetoothctl` output.

use crate::{BluetoothDevice, BluetoothStatus};

/// Parses `bluetoothctl show` power state.
pub fn parse_bluetooth_show(output: &str) -> Option<bool> {
    for line in output.lines() {
        if let Some(value) = line.trim().strip_prefix("Powered:") {
            return match value.trim().to_ascii_lowercase().as_str() {
                "yes" => Some(true),
                "no" => Some(false),
                _ => None,
            };
        }
    }
    None
}

pub fn parse_connected_devices(output: &str) -> usize {
    output
        .lines()
        .filter(|line| line.trim_start().starts_with("Device "))
        .count()
}

/// Parses `bluetoothctl devices` or `bluetoothctl devices Connected` lines.
pub fn parse_bluetooth_devices(output: &str, connected: bool) -> Vec<BluetoothDevice> {
    output
        .lines()
        .filter_map(|line| {
            let rest = line.trim_start().strip_prefix("Device ")?;
            let (mac, name) = rest.split_once(' ').unwrap_or((rest, ""));
            if mac.is_empty() {
                return None;
            }
            Some(BluetoothDevice {
                mac: mac.to_owned(),
                name: name.trim().to_owned(),
                connected,
                paired: true,
            })
        })
        .collect()
}

/// Converts a Bluetooth device list into the compact shell snapshot.
pub fn bluetooth_status_from(
    show: Option<&str>,
    connected: Option<&str>,
) -> Option<BluetoothStatus> {
    let powered = parse_bluetooth_show(show?)?;
    let devices: Vec<BluetoothDevice> = if powered {
        connected.map_or_else(Vec::new, |c| parse_bluetooth_devices(c, true))
    } else {
        Vec::new()
    };
    let connected_count = devices.len();
    Some(BluetoothStatus {
        powered,
        connected: connected_count,
        devices,
    })
}
