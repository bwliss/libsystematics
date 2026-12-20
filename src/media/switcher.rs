// SPDX-License-Identifier: MIT
//! MPRIS player discovery and active-player selection.

use super::{
    parse_player_summaries, parse_playerctl_players, MediaProcessRunner, MediaRunner,
    PlaybackState, PlayerSummary, PLAYERCTL_SUMMARY_FORMAT,
};

/// Validates an MPRIS instance name before it reaches a command line or bus name.
pub fn sanitize_player_instance(instance: &str) -> Option<String> {
    let trimmed = instance.trim();
    if trimmed.is_empty() || trimmed.len() > 128 {
        return None;
    }
    let valid = trimmed
        .bytes()
        .all(|byte| byte.is_ascii_alphanumeric() || b"._-".contains(&byte));
    valid.then(|| trimmed.to_owned())
}

/// Collects all MPRIS players known to playerctl using a command runner.
pub fn collect_players(runner: &dyn MediaRunner) -> Vec<PlayerSummary> {
    if let Some(output) = runner.run(
        "playerctl",
        &["-a", "metadata", "--format", PLAYERCTL_SUMMARY_FORMAT],
    ) {
        let summaries = parse_player_summaries(&output);
        if !summaries.is_empty() {
            return summaries;
        }
    }
    runner
        .run("playerctl", &["-l"])
        .map(|output| {
            parse_playerctl_players(&output)
                .into_iter()
                .map(|instance| PlayerSummary {
                    name: instance.clone(),
                    instance,
                    ..PlayerSummary::default()
                })
                .collect()
        })
        .unwrap_or_default()
}

/// One-shot player discovery with the real process runner.
pub fn list_players() -> Vec<PlayerSummary> {
    collect_players(&MediaProcessRunner)
}

/// Index of the preferred player: pinned name, then a playing player, then
/// Spotify, then the first entry.
pub fn select_active_player(players: &[PlayerSummary], pinned: Option<&str>) -> Option<usize> {
    if players.is_empty() {
        return None;
    }
    let pinned = pinned.map(str::trim).filter(|name| !name.is_empty());
    if let Some(pinned) = pinned {
        if let Some(index) = players.iter().position(|player| {
            player.instance.eq_ignore_ascii_case(pinned) || player.name.eq_ignore_ascii_case(pinned)
        }) {
            return Some(index);
        }
    }
    if let Some(index) = players
        .iter()
        .position(|player| player.status == Some(PlaybackState::Playing))
    {
        return Some(index);
    }
    if let Some(index) = players.iter().position(|player| {
        player.instance.to_ascii_lowercase().contains("spotify")
            || player.name.to_ascii_lowercase().contains("spotify")
    }) {
        return Some(index);
    }
    Some(0)
}

/// Pure multi-player switcher state.
#[derive(Clone, Debug, Default)]
pub struct PlayerSwitcher {
    pub players: Vec<PlayerSummary>,
    pub pinned: Option<String>,
    pub active: Option<usize>,
}

impl PlayerSwitcher {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn update(&mut self, players: Vec<PlayerSummary>) -> bool {
        let changed = players.len() != self.players.len()
            || players
                .iter()
                .zip(&self.players)
                .any(|(left, right)| left != right);
        self.players = players;
        self.recompute();
        changed
    }

    pub fn recompute(&mut self) {
        self.active = select_active_player(&self.players, self.pinned.as_deref());
    }

    pub fn active(&self) -> Option<&PlayerSummary> {
        self.active.and_then(|index| self.players.get(index))
    }

    pub fn active_instance(&self) -> Option<&str> {
        self.active().map(|player| player.instance.as_str())
    }

    /// Pins a specific player by instance/name. Returns false if unknown.
    pub fn select(&mut self, instance: &str) -> bool {
        let Some(index) = self.players.iter().position(|player| {
            player.instance.eq_ignore_ascii_case(instance)
                || player.name.eq_ignore_ascii_case(instance)
        }) else {
            return false;
        };
        self.active = Some(index);
        self.pinned = Some(self.players[index].instance.clone());
        true
    }

    /// Moves to the next player and returns its instance name.
    pub fn cycle(&mut self) -> Option<String> {
        if self.players.is_empty() {
            return None;
        }
        let current = self.active.unwrap_or(0);
        let next = (current + 1) % self.players.len();
        self.active = Some(next);
        self.pinned = Some(self.players[next].instance.clone());
        Some(self.players[next].instance.clone())
    }

    pub fn cycle_request(&mut self, direction: i32) -> Option<String> {
        if self.players.is_empty() || direction == 0 {
            return None;
        }
        let len = self.players.len() as i32;
        let current = self.active.unwrap_or(0) as i32;
        let next = ((current + direction.signum()) % len + len) % len;
        let index = next as usize;
        self.active = Some(index);
        self.pinned = Some(self.players[index].instance.clone());
        Some(self.players[index].instance.clone())
    }
}
