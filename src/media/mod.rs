// SPDX-License-Identifier: MIT
//! MPRIS player discovery, metadata, queues and transport controls.

mod client;
mod commands;
mod parsers;
mod switcher;
mod types;

#[cfg(test)]
mod tests;

pub use client::*;
pub use commands::*;
pub use parsers::*;
pub use switcher::*;
pub use types::*;
