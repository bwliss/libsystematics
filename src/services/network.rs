// SPDX-License-Identifier: MIT
//! Network connectivity service backed by `nmcli`.

use async_trait::async_trait;

use crate::{parse, NetworkKind, NetworkStatus, ServiceError, SharedRunner};

/// Network connectivity provider backed by NetworkManager (`nmcli`).
#[derive(Clone)]
pub struct NetworkManagerService {
    runner: SharedRunner,
}

impl Default for NetworkManagerService {
    fn default() -> Self {
        Self {
            runner: SharedRunner::process(),
        }
    }
}

impl NetworkManagerService {
    pub fn new(runner: SharedRunner) -> Self {
        Self { runner }
    }
}

#[async_trait]
pub trait NetworkService: Send + Sync {
    async fn status(&self) -> Result<Option<NetworkStatus>, ServiceError>;
}

#[async_trait]
impl NetworkService for NetworkManagerService {
    async fn status(&self) -> Result<Option<NetworkStatus>, ServiceError> {
        let devices = match self.runner.run(
            "nmcli",
            &["-t", "-f", "DEVICE,TYPE,STATE,CONNECTION", "device"],
        ) {
            Ok(output) => output,
            Err(ServiceError::Unavailable(_)) => return Ok(None),
            Err(err) => return Err(err),
        };
        let mut status = parse::parse_nmcli_devices(&devices, None)
            .ok_or_else(|| ServiceError::InvalidOutput("nmcli devices".into()))?;
        if status.connected && status.kind == NetworkKind::Wifi {
            if let Ok(signal) = self.runner.run(
                "nmcli",
                &[
                    "-t",
                    "-f",
                    "IN-USE,SIGNAL",
                    "device",
                    "wifi",
                    "list",
                    "--rescan",
                    "no",
                ],
            ) {
                if let Some(signal) = parse::parse_wifi_signal(&signal) {
                    status.signal = signal;
                }
            }
        }
        Ok(Some(status))
    }
}
