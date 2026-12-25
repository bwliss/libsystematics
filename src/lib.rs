// SPDX-License-Identifier: MIT
//! Local Linux system services, parsers and media controls.

pub mod error;
pub mod ffi;
pub mod media;
pub mod pam;
pub mod parse;
pub mod runner;
pub mod services;
pub mod tray;
pub mod types;

pub use error::ServiceError;
pub use runner::{closure_runner, CommandRunner, ProcessRunner, SharedRunner};
pub use services::{
    AudioService, BatteryService, BluetoothService, BluetoothctlService, BrightnessService,
    NetworkManagerService, NetworkService, NmcliWifi, PowerProfileService, PowerProfilesService,
    SysfsBattery, SysfsBrightness, SystemServices, WifiService, WpctlAudio,
};
pub use tray::*;
pub use types::*;

#[cfg(test)]
mod tests;
