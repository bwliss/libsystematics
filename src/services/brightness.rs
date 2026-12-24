// SPDX-License-Identifier: MIT
//! Backlight service using sysfs for reads and `brightnessctl` for writes.

use std::path::PathBuf;

use async_trait::async_trait;

use crate::{parse, BrightnessStatus, ServiceError, SharedRunner};

/// Brightness provider using sysfs for reads and `brightnessctl` for writes.
#[derive(Clone)]
pub struct SysfsBrightness {
    root: PathBuf,
    runner: SharedRunner,
}

impl Default for SysfsBrightness {
    fn default() -> Self {
        Self {
            root: PathBuf::from("/sys/class/backlight"),
            runner: SharedRunner::process(),
        }
    }
}

impl SysfsBrightness {
    pub fn new(root: impl Into<PathBuf>, runner: SharedRunner) -> Self {
        Self {
            root: root.into(),
            runner,
        }
    }
}

#[async_trait]
pub trait BrightnessService: Send + Sync {
    async fn status(&self) -> Result<BrightnessStatus, ServiceError>;
    async fn set_display(&self, percent: u8) -> Result<(), ServiceError>;
    async fn set_keyboard(&self, percent: u8) -> Result<(), ServiceError>;
}

#[async_trait]
impl BrightnessService for SysfsBrightness {
    async fn status(&self) -> Result<BrightnessStatus, ServiceError> {
        let display_percent = if let Some(percent) = parse::read_brightness(&self.root) {
            percent
        } else {
            let out = self.runner.run("brightnessctl", &["-m"])?;
            parse::parse_brightnessctl(&out)
                .ok_or_else(|| ServiceError::InvalidOutput("brightnessctl -m".into()))?
        };
        let keyboard_percent = self
            .runner
            .run("brightnessctl", &["-m", "-d", "*kbd_backlight"])
            .ok()
            .and_then(|out| parse::parse_brightnessctl(&out));
        Ok(BrightnessStatus {
            display_percent,
            keyboard_percent,
        })
    }
    async fn set_display(&self, percent: u8) -> Result<(), ServiceError> {
        if percent > 100 {
            return Err(ServiceError::InvalidArgument(format!(
                "brightness {percent}% exceeds 100%"
            )));
        }
        let value = format!("{percent}%");
        self.runner
            .run("brightnessctl", &["set", &value])
            .map(|_| ())
    }
    async fn set_keyboard(&self, percent: u8) -> Result<(), ServiceError> {
        if percent > 100 {
            return Err(ServiceError::InvalidArgument(format!(
                "brightness {percent}% exceeds 100%"
            )));
        }
        let value = format!("{percent}%");
        self.runner
            .run("brightnessctl", &["-d", "*kbd_backlight", "set", &value])
            .map(|_| ())
    }
}
