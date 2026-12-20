// SPDX-License-Identifier: MIT
//! Pure parsers for local command and sysfs output.

mod audio;
mod battery;
mod bluetooth;
mod brightness;
mod network;
mod power;

pub use audio::*;
pub use battery::*;
pub use bluetooth::*;
pub use brightness::*;
pub use network::*;
pub use power::*;
