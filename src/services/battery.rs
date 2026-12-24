// SPDX-License-Identifier: MIT
//! Battery status service.

use std::path::{Path, PathBuf};

use async_trait::async_trait;

use crate::{parse, BatteryStatus, ServiceError};

/// Battery status source.
#[async_trait]
pub trait BatteryService: Send + Sync {
    /// Reads the current battery snapshot, or `None` when no battery exists.
    async fn status(&self) -> Result<Option<BatteryStatus>, ServiceError>;
}

/// Sysfs battery provider (`/sys/class/power_supply` by default).
#[derive(Clone, Debug)]
pub struct SysfsBattery {
    root: PathBuf,
}

impl Default for SysfsBattery {
    fn default() -> Self {
        Self {
            root: PathBuf::from("/sys/class/power_supply"),
        }
    }
}

impl SysfsBattery {
    pub fn new(root: impl Into<PathBuf>) -> Self {
        Self { root: root.into() }
    }
    pub fn root(&self) -> &Path {
        &self.root
    }
}

#[async_trait]
impl BatteryService for SysfsBattery {
    async fn status(&self) -> Result<Option<BatteryStatus>, ServiceError> {
        Ok(parse::read_battery(&self.root))
    }
}
