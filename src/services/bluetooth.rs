// SPDX-License-Identifier: MIT
//! Bluetooth radio and device service backed by `bluetoothctl`.

use async_trait::async_trait;

use crate::{parse, BluetoothDevice, BluetoothStatus, ServiceError, SharedRunner};

/// Bluetooth radio/device provider backed by `bluetoothctl`.
#[derive(Clone)]
pub struct BluetoothctlService {
    runner: SharedRunner,
}

impl Default for BluetoothctlService {
    fn default() -> Self {
        Self {
            runner: SharedRunner::process(),
        }
    }
}

impl BluetoothctlService {
    pub fn new(runner: SharedRunner) -> Self {
        Self { runner }
    }
}

fn validate_mac(mac: &str) -> Result<(), ServiceError> {
    let parts: Vec<&str> = mac.split(':').collect();
    if parts.len() != 6
        || parts
            .iter()
            .any(|p| p.len() != 2 || !p.chars().all(|c| c.is_ascii_hexdigit()))
    {
        return Err(ServiceError::InvalidArgument(format!(
            "invalid Bluetooth address `{mac}`"
        )));
    }
    Ok(())
}

#[async_trait]
pub trait BluetoothService: Send + Sync {
    async fn status(&self) -> Result<BluetoothStatus, ServiceError>;
    async fn devices(&self, connected_only: bool) -> Result<Vec<BluetoothDevice>, ServiceError>;
    async fn set_power(&self, powered: bool) -> Result<(), ServiceError>;
    async fn pair(&self, mac: &str) -> Result<(), ServiceError>;
    async fn connect(&self, mac: &str) -> Result<(), ServiceError>;
    async fn disconnect(&self, mac: &str) -> Result<(), ServiceError>;
}

#[async_trait]
impl BluetoothService for BluetoothctlService {
    async fn status(&self) -> Result<BluetoothStatus, ServiceError> {
        let show = self.runner.run("bluetoothctl", &["show"])?;
        let powered = parse::parse_bluetooth_show(&show)
            .ok_or_else(|| ServiceError::InvalidOutput("bluetoothctl show".into()))?;
        let devices = if powered {
            self.runner
                .run("bluetoothctl", &["devices", "Connected"])
                .map(|out| parse::parse_bluetooth_devices(&out, true))
                .unwrap_or_default()
        } else {
            Vec::new()
        };
        let connected = devices.len();
        Ok(BluetoothStatus {
            powered,
            connected,
            devices,
        })
    }
    async fn devices(&self, connected_only: bool) -> Result<Vec<BluetoothDevice>, ServiceError> {
        let args: &[&str] = if connected_only {
            &["devices", "Connected"]
        } else {
            &["devices"]
        };
        let out = self.runner.run("bluetoothctl", args)?;
        let mut devices = parse::parse_bluetooth_devices(&out, connected_only);
        if !connected_only {
            let powered = self
                .runner
                .run("bluetoothctl", &["show"])
                .ok()
                .and_then(|show| parse::parse_bluetooth_show(&show))
                .unwrap_or(false);
            if powered {
                if let Ok(connected) = self.runner.run("bluetoothctl", &["devices", "Connected"]) {
                    let connected_macs: std::collections::HashSet<String> =
                        parse::parse_bluetooth_devices(&connected, true)
                            .into_iter()
                            .map(|d| d.mac)
                            .collect();
                    for device in &mut devices {
                        if connected_macs.contains(&device.mac) {
                            device.connected = true;
                        }
                    }
                }
            }
        }
        Ok(devices)
    }
    async fn set_power(&self, powered: bool) -> Result<(), ServiceError> {
        self.runner
            .run(
                "bluetoothctl",
                &["power", if powered { "on" } else { "off" }],
            )
            .map(|_| ())
    }
    async fn pair(&self, mac: &str) -> Result<(), ServiceError> {
        validate_mac(mac)?;
        self.runner.run("bluetoothctl", &["pair", mac]).map(|_| ())
    }
    async fn connect(&self, mac: &str) -> Result<(), ServiceError> {
        validate_mac(mac)?;
        self.runner
            .run("bluetoothctl", &["connect", mac])
            .map(|_| ())
    }
    async fn disconnect(&self, mac: &str) -> Result<(), ServiceError> {
        validate_mac(mac)?;
        self.runner
            .run("bluetoothctl", &["disconnect", mac])
            .map(|_| ())
    }
}
