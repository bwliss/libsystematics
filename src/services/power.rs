// SPDX-License-Identifier: MIT
//! Power-profile service backed by `powerprofilesctl`.

use async_trait::async_trait;

use crate::{parse, PowerProfile, ServiceError, SharedRunner};

/// Power-profile provider backed by `powerprofilesctl`.
#[derive(Clone)]
pub struct PowerProfilesService {
    runner: SharedRunner,
}

impl Default for PowerProfilesService {
    fn default() -> Self {
        Self {
            runner: SharedRunner::process(),
        }
    }
}

impl PowerProfilesService {
    pub fn new(runner: SharedRunner) -> Self {
        Self { runner }
    }
}

#[async_trait]
pub trait PowerProfileService: Send + Sync {
    async fn active(&self) -> Result<PowerProfile, ServiceError>;
    async fn set(&self, profile: PowerProfile) -> Result<(), ServiceError>;
}

#[async_trait]
impl PowerProfileService for PowerProfilesService {
    async fn active(&self) -> Result<PowerProfile, ServiceError> {
        let out = self.runner.run("powerprofilesctl", &["get"])?;
        parse::parse_power_profile(&out)
            .ok_or_else(|| ServiceError::InvalidOutput("powerprofilesctl get".into()))
    }
    async fn set(&self, profile: PowerProfile) -> Result<(), ServiceError> {
        self.runner
            .run("powerprofilesctl", &["set", profile.as_str()])
            .map(|_| ())
    }
}
