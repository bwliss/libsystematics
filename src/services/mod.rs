// SPDX-License-Identifier: MIT
//! Replaceable asynchronous local system services.
//!
//! Each service wraps a small backend (sysfs paths and/or a
//! [`CommandRunner`](crate::runner::CommandRunner)) and exposes an
//! `async_trait` interface. Tests and applications can substitute a fake
//! runner or alternate paths without starting a bus, daemon or process.

mod audio;
mod battery;
mod bluetooth;
mod brightness;
mod bundle;
mod network;
mod power;
mod wifi;

pub use audio::*;
pub use battery::*;
pub use bluetooth::*;
pub use brightness::*;
pub use bundle::*;
pub use network::*;
pub use power::*;
pub use wifi::*;

pub use crate::runner::closure_runner;
