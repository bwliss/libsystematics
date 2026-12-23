// SPDX-License-Identifier: MIT
//! Bluetooth snapshots.

/// Bluetooth radio snapshot.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct BluetoothStatus {
    pub powered: bool,
    pub connected: usize,
    /// Currently connected devices (name/address), populated when powered.
    pub devices: Vec<BluetoothDevice>,
}

/// One Bluetooth device from `bluetoothctl devices`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BluetoothDevice {
    pub mac: String,
    pub name: String,
    pub connected: bool,
    pub paired: bool,
}
