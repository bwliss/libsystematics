// SPDX-License-Identifier: MIT
//! Battery, backlight and power-profile snapshots.

/// Battery/power-supply snapshot.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct BatteryStatus {
    pub percent: u8,
    pub charging: bool,
    pub present: bool,
}

/// Display/keyboard backlight snapshot.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct BrightnessStatus {
    pub display_percent: u8,
    pub keyboard_percent: Option<u8>,
}

/// Power profile exposed by power-profilesdk / powerprofilesctl.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PowerProfile {
    PowerSaver,
    Balanced,
    Performance,
}

impl PowerProfile {
    pub const ALL: [Self; 3] = [Self::PowerSaver, Self::Balanced, Self::Performance];

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::PowerSaver => "power-saver",
            Self::Balanced => "balanced",
            Self::Performance => "performance",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        match value.trim().to_ascii_lowercase().replace('_', "-").as_str() {
            "power-saver" | "powersaver" | "saver" => Some(Self::PowerSaver),
            "balanced" => Some(Self::Balanced),
            "performance" => Some(Self::Performance),
            _ => None,
        }
    }
}
