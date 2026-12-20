// SPDX-License-Identifier: MIT
//! Audio endpoint snapshots.

/// Audio endpoint snapshot.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct AudioStatus {
    pub volume_percent: u8,
    pub muted: bool,
}
