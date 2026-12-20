// SPDX-License-Identifier: MIT
//! Error type shared by local service calls.

/// Errors surfaced by service calls.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ServiceError {
    /// The underlying local command or sysfs source is unavailable.
    Unavailable(String),
    /// The source replied with data that could not be parsed.
    InvalidOutput(String),
    /// The caller supplied an invalid value.
    InvalidArgument(String),
}

impl std::fmt::Display for ServiceError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Unavailable(message)
            | Self::InvalidOutput(message)
            | Self::InvalidArgument(message) => f.write_str(message),
        }
    }
}

impl std::error::Error for ServiceError {}
