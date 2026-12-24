// SPDX-License-Identifier: MIT
//! Parsers for `nmcli` output.

use crate::{NetworkKind, NetworkStatus, WifiNetwork};

/// Parses `nmcli -t -f DEVICE,TYPE,STATE,CONNECTION device` output.
pub fn parse_nmcli_devices(devices: &str, wifi: Option<&str>) -> Option<NetworkStatus> {
    let mut best: Option<(NetworkKind, String)> = None;
    for line in devices.lines() {
        let fields = match split_nmcli_fields(line) {
            Some(fields) if fields.len() >= 3 => fields,
            _ => continue,
        };
        if !fields[2].starts_with("connected") {
            continue;
        }
        let kind = match fields[1].as_str() {
            "wifi" => NetworkKind::Wifi,
            "ethernet" => NetworkKind::Ethernet,
            _ => NetworkKind::Other,
        };
        let label = if fields.len() > 3 {
            clean_field(&fields[3..].join(":"))
        } else {
            clean_field(&fields[0])
        };
        let label = if label.is_empty() || label == "--" {
            clean_field(&fields[0])
        } else {
            label
        };
        let rank = rank_of(kind);
        let better = best
            .as_ref()
            .map_or(true, |(current, _)| rank > rank_of(*current));
        if better {
            best = Some((kind, label));
        }
    }
    let connected = best.is_some();
    let (kind, label) = best.unwrap_or((NetworkKind::Other, String::new()));
    let signal = if connected && kind == NetworkKind::Wifi {
        wifi.and_then(parse_wifi_signal).unwrap_or(0)
    } else {
        0
    };
    Some(NetworkStatus {
        connected,
        label,
        kind,
        signal,
    })
}

pub fn rank_of(kind: NetworkKind) -> u8 {
    match kind {
        NetworkKind::Wifi => 2,
        NetworkKind::Ethernet => 1,
        NetworkKind::Other => 0,
    }
}

fn clean_field(value: &str) -> String {
    value.trim().trim_matches('"').replace('\t', " ")
}

pub fn parse_wifi_signal(output: &str) -> Option<u8> {
    for line in output.lines() {
        let fields = split_nmcli_fields(line)?;
        if fields.first().map(String::as_str) != Some("*") {
            continue;
        }
        return fields
            .get(1)?
            .trim()
            .parse::<u32>()
            .ok()
            .map(|value| value.min(100) as u8);
    }
    None
}

pub fn split_nmcli_fields(line: &str) -> Option<Vec<String>> {
    let mut fields = Vec::new();
    let mut current = String::new();
    let mut chars = line.chars();
    while let Some(ch) = chars.next() {
        match ch {
            '\\' => current.push(chars.next()?),
            ':' => fields.push(std::mem::take(&mut current)),
            _ => current.push(ch),
        }
    }
    fields.push(current);
    Some(fields)
}

/// Parses `nmcli radio wifi` output (`enabled` or `disabled`).
pub fn parse_nmcli_radio(output: &str) -> Option<bool> {
    match output.trim().to_ascii_lowercase().as_str() {
        "enabled" => Some(true),
        "disabled" => Some(false),
        _ => None,
    }
}

/// Parses `nmcli -t -f IN-USE,SSID,SIGNAL,SECURITY device wifi list`.
pub fn parse_wifi_list(output: &str) -> Vec<WifiNetwork> {
    let mut seen = std::collections::HashSet::new();
    let mut networks = Vec::new();
    for line in output.lines() {
        let Some(fields) = split_nmcli_fields(line) else {
            continue;
        };
        if fields.len() < 4 {
            continue;
        }
        let in_use = fields[0].trim() == "*";
        let ssid = clean_field(&fields[1]);
        if ssid.is_empty() || !seen.insert(ssid.clone()) {
            continue;
        }
        let signal = fields[2].trim().parse::<u32>().ok().unwrap_or(0).min(100) as u8;
        let security = clean_field(&fields[3]);
        networks.push(WifiNetwork {
            ssid,
            bssid: None,
            signal,
            security: if security == "--" {
                String::new()
            } else {
                security
            },
            in_use,
        });
    }
    networks.sort_by(|a, b| b.in_use.cmp(&a.in_use).then(b.signal.cmp(&a.signal)));
    networks
}
