// SPDX-License-Identifier: MIT
//! Network snapshots.

/// Active network transport.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum NetworkKind {
    Wifi,
    Ethernet,
    #[default]
    Other,
}

/// Network connectivity snapshot.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct NetworkStatus {
    pub connected: bool,
    pub label: String,
    pub kind: NetworkKind,
    pub signal: u8,
}

/// One Wi-Fi access point from `nmcli device wifi list`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WifiNetwork {
    pub ssid: String,
    pub bssid: Option<String>,
    pub signal: u8,
    pub security: String,
    pub in_use: bool,
}
