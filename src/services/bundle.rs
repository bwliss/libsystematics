// SPDX-License-Identifier: MIT
//! Convenience bundle of the default local services.

use crate::{
    BluetoothctlService, NetworkManagerService, NmcliWifi, PowerProfilesService, SharedRunner,
    SysfsBattery, SysfsBrightness, WpctlAudio,
};

/// Convenience bundle of the default local services. Construct with
/// `SystemServices::default()` (real processes/sysfs) or `with_runner` for
/// tests and alternate backends.
#[derive(Clone)]
pub struct SystemServices {
    pub battery: SysfsBattery,
    pub network: NetworkManagerService,
    pub wifi: NmcliWifi,
    pub power_profiles: PowerProfilesService,
    pub bluetooth: BluetoothctlService,
    pub audio: WpctlAudio,
    pub brightness: SysfsBrightness,
}

impl Default for SystemServices {
    fn default() -> Self {
        let runner = SharedRunner::process();
        Self {
            battery: SysfsBattery::default(),
            network: NetworkManagerService::new(runner.clone()),
            wifi: NmcliWifi::new(runner.clone()),
            power_profiles: PowerProfilesService::new(runner.clone()),
            bluetooth: BluetoothctlService::new(runner.clone()),
            audio: WpctlAudio::new(runner.clone()),
            brightness: SysfsBrightness::new("/sys/class/backlight", runner),
        }
    }
}

impl SystemServices {
    /// Creates services sharing one replaceable runner.
    pub fn with_runner(runner: SharedRunner) -> Self {
        Self {
            battery: SysfsBattery::default(),
            network: NetworkManagerService::new(runner.clone()),
            wifi: NmcliWifi::new(runner.clone()),
            power_profiles: PowerProfilesService::new(runner.clone()),
            bluetooth: BluetoothctlService::new(runner.clone()),
            audio: WpctlAudio::new(runner.clone()),
            brightness: SysfsBrightness::new("/sys/class/backlight", runner),
        }
    }
}
