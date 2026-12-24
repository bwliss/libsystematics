// SPDX-License-Identifier: MIT
//! Wi-Fi radio and connection service backed by `nmcli`.

use async_trait::async_trait;

use crate::{parse, ServiceError, SharedRunner, WifiNetwork};

/// Wi-Fi radio and connection provider backed by NetworkManager.
#[derive(Clone)]
pub struct NmcliWifi {
    runner: SharedRunner,
}

impl Default for NmcliWifi {
    fn default() -> Self {
        Self {
            runner: SharedRunner::process(),
        }
    }
}

impl NmcliWifi {
    pub fn new(runner: SharedRunner) -> Self {
        Self { runner }
    }
    fn active_wifi_device(&self) -> Result<Option<String>, ServiceError> {
        let out = self
            .runner
            .run("nmcli", &["-t", "-f", "DEVICE,TYPE,STATE", "device"])?;
        for line in out.lines() {
            let mut fields = parse::split_nmcli_fields(line).unwrap_or_default();
            if fields.len() >= 3 && fields[1] == "wifi" && fields[2].starts_with("connected") {
                return Ok(Some(fields.remove(0)));
            }
        }
        Ok(None)
    }
}

#[async_trait]
pub trait WifiService: Send + Sync {
    async fn radio_enabled(&self) -> Result<bool, ServiceError>;
    async fn set_radio(&self, enabled: bool) -> Result<(), ServiceError>;
    async fn scan(&self) -> Result<Vec<WifiNetwork>, ServiceError>;
    async fn connect(&self, ssid: &str, password: Option<&str>) -> Result<(), ServiceError>;
    async fn disconnect(&self) -> Result<(), ServiceError>;
}

fn validate_nonempty(value: &str, what: &str) -> Result<(), ServiceError> {
    if value.trim().is_empty() || value.chars().any(char::is_control) {
        return Err(ServiceError::InvalidArgument(format!("invalid {what}")));
    }
    if value.starts_with('-') {
        return Err(ServiceError::InvalidArgument(format!(
            "{what} must not start with '-'"
        )));
    }
    Ok(())
}

#[async_trait]
impl WifiService for NmcliWifi {
    async fn radio_enabled(&self) -> Result<bool, ServiceError> {
        let out = self.runner.run("nmcli", &["radio", "wifi"])?;
        parse::parse_nmcli_radio(&out)
            .ok_or_else(|| ServiceError::InvalidOutput("nmcli radio wifi".into()))
    }
    async fn set_radio(&self, enabled: bool) -> Result<(), ServiceError> {
        self.runner
            .run(
                "nmcli",
                &["radio", "wifi", if enabled { "on" } else { "off" }],
            )
            .map(|_| ())
    }
    async fn scan(&self) -> Result<Vec<WifiNetwork>, ServiceError> {
        let out = self.runner.run(
            "nmcli",
            &[
                "-t",
                "-f",
                "IN-USE,SSID,SIGNAL,SECURITY",
                "device",
                "wifi",
                "list",
                "--rescan",
                "yes",
            ],
        )?;
        Ok(parse::parse_wifi_list(&out))
    }
    async fn connect(&self, ssid: &str, password: Option<&str>) -> Result<(), ServiceError> {
        validate_nonempty(ssid, "SSID")?;
        if let Some(password) = password {
            if password.chars().any(char::is_control) {
                return Err(ServiceError::InvalidArgument(
                    "invalid Wi-Fi password".into(),
                ));
            }
            self.runner
                .run(
                    "nmcli",
                    &["device", "wifi", "connect", ssid, "password", password],
                )
                .map(|_| ())
        } else {
            self.runner
                .run("nmcli", &["device", "wifi", "connect", ssid])
                .map(|_| ())
        }
    }
    async fn disconnect(&self) -> Result<(), ServiceError> {
        let Some(device) = self.active_wifi_device()? else {
            return Err(ServiceError::Unavailable("no active Wi-Fi device".into()));
        };
        self.runner
            .run("nmcli", &["device", "disconnect", &device])
            .map(|_| ())
    }
}
