//! Per-mode results from the current user's Steam leaderboard rows.
//! Never sum these rows into the totals from the game's save.
use super::Totals;
use crate::history::SteamId;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub enum Board {
    Ranked1v1,
    Player1v1,
    KOTH,
    Survivor,
    PlayerTeam,
    RankedTeam,
    CompetitiveLadder,
}

impl Board {
    pub const ALL: [Self; 7] = [
        Self::Ranked1v1,
        Self::Player1v1,
        Self::KOTH,
        Self::Survivor,
        Self::PlayerTeam,
        Self::RankedTeam,
        Self::CompetitiveLadder,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Self::Ranked1v1 => "Ranked1v1",
            Self::Player1v1 => "Player1v1",
            Self::KOTH => "KOTH",
            Self::Survivor => "Survivor",
            Self::PlayerTeam => "PlayerTeam",
            Self::RankedTeam => "RankedTeam",
            Self::CompetitiveLadder => "CompetitiveLadder",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Standing {
    pub totals: Totals,
    pub best_streak: u32,
    pub global_rank: i32,
}

impl Standing {
    pub fn valid(self) -> bool {
        self.global_rank > 0
            && self.totals.played() <= i32::MAX as u64
            && self.best_streak <= self.totals.wins
    }
}

/// A missing board means there was no confirmed answer for that mode.
/// The owner travels on the local channel only, never in the cached payload.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Readings {
    owner: SteamId,
    rows: BTreeMap<Board, Standing>,
}

impl Readings {
    pub fn new(owner: SteamId) -> Self {
        Self {
            owner,
            rows: BTreeMap::new(),
        }
    }

    pub fn owner(&self) -> SteamId {
        self.owner
    }

    pub fn rows(&self) -> &BTreeMap<Board, Standing> {
        &self.rows
    }

    /// Keep only confirmed fields. Each board can answer once per refresh.
    pub fn accept(&mut self, board: Board, user: u64, global_rank: i32, details: &[i32]) -> bool {
        if user != self.owner.get() || details.len() != 14 || self.rows.contains_key(&board) {
            return false;
        }
        let [Ok(wins), Ok(losses), Ok(best_streak), Ok(played)] =
            [1, 2, 6, 8].map(|i| u32::try_from(details[i]))
        else {
            return false;
        };
        let Some(totals) = Totals::checked(played, wins, losses) else {
            return false;
        };
        let row = Standing {
            totals,
            best_streak,
            global_rank,
        };
        if !row.valid() {
            return false;
        }
        self.rows.insert(board, row);
        true
    }
}
