// SPDX-License-Identifier: MIT
//! Audio service backed by `wpctl`.

use async_trait::async_trait;

use crate::{parse, AudioStatus, ServiceError, SharedRunner};

/// Audio output/microphone provider backed by `wpctl` (WirePlumber).
#[derive(Clone)]
pub struct WpctlAudio {
    runner: SharedRunner,
}

impl Default for WpctlAudio {
    fn default() -> Self {
        Self {
            runner: SharedRunner::process(),
        }
    }
}

impl WpctlAudio {
    pub fn new(runner: SharedRunner) -> Self {
        Self { runner }
    }
}

#[async_trait]
pub trait AudioService: Send + Sync {
    async fn output(&self) -> Result<AudioStatus, ServiceError>;
    async fn input(&self) -> Result<AudioStatus, ServiceError>;
    async fn set_output_volume(&self, percent: u8) -> Result<(), ServiceError>;
    async fn set_output_muted(&self, muted: bool) -> Result<(), ServiceError>;
    async fn set_input_muted(&self, muted: bool) -> Result<(), ServiceError>;
}

#[async_trait]
impl AudioService for WpctlAudio {
    async fn output(&self) -> Result<AudioStatus, ServiceError> {
        let out = self
            .runner
            .run("wpctl", &["get-volume", "@DEFAULT_AUDIO_SINK@"])?;
        parse::parse_wpctl(&out)
            .ok_or_else(|| ServiceError::InvalidOutput("wpctl sink volume".into()))
    }
    async fn input(&self) -> Result<AudioStatus, ServiceError> {
        let out = self
            .runner
            .run("wpctl", &["get-volume", "@DEFAULT_AUDIO_SOURCE@"])?;
        parse::parse_wpctl(&out)
            .ok_or_else(|| ServiceError::InvalidOutput("wpctl source volume".into()))
    }
    async fn set_output_volume(&self, percent: u8) -> Result<(), ServiceError> {
        if percent > 100 {
            return Err(ServiceError::InvalidArgument(format!(
                "volume {percent}% exceeds 100%"
            )));
        }
        let value = format!("{percent}%");
        self.runner
            .run("wpctl", &["set-volume", "@DEFAULT_AUDIO_SINK@", &value])
            .map(|_| ())
    }
    async fn set_output_muted(&self, muted: bool) -> Result<(), ServiceError> {
        self.runner
            .run(
                "wpctl",
                &[
                    "set-mute",
                    "@DEFAULT_AUDIO_SINK@",
                    if muted { "1" } else { "0" },
                ],
            )
            .map(|_| ())
    }
    async fn set_input_muted(&self, muted: bool) -> Result<(), ServiceError> {
        self.runner
            .run(
                "wpctl",
                &[
                    "set-mute",
                    "@DEFAULT_AUDIO_SOURCE@",
                    if muted { "1" } else { "0" },
                ],
            )
            .map(|_| ())
    }
}
