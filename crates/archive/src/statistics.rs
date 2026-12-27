//! Personal analytics are a projection of immutable, owned live matches.
//! Only the launcher queries the database. All drill-downs return stable match IDs.
use crate::{index, search, sets::Sets};
use jiff::{Span, civil::Date, tz::TimeZone};
use mkx_record::{history::SteamId, names};
use std::path::Path;

mod trend;
pub use trend::{MatchupChoices, Matchups, Opponent, Trend};
mod cache;
pub use cache::{Cache, Overview};
mod rankings;
pub use rankings::{Breakdown, Confidence, Strength};
mod roster;
pub use roster::{Frequency, Roster};
#[cfg(test)]
mod tests;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Outcome {
    Win,
    Loss,
    Draw,
    Interrupted,
    Unknown,
}

impl Outcome {
    fn relative(code: u8, side: usize) -> Self {
        match code {
            1 | 2 if usize::from(code) == side + 1 => Self::Win,
            1 | 2 => Self::Loss,
            3 => Self::Draw,
            4 => Self::Interrupted,
            _ => Self::Unknown,
        }
    }

    pub fn decided(self) -> bool {
        matches!(self, Self::Win | Self::Loss)
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Record {
    pub wins: usize,
    pub losses: usize,
    pub draws: usize,
    pub interrupted: usize,
    pub unknown: usize,
}

impl Record {
    pub fn played(&self) -> usize {
        self.decided() + self.draws + self.interrupted + self.unknown
    }
    pub fn decided(&self) -> usize {
        self.wins + self.losses
    }
    /// Tenths of a percent, rounded once. Zero wins and no known results differ.
    pub fn win_rate(&self) -> Option<u16> {
        let n = self.decided() as u128;
        (n > 0).then(|| ((self.wins as u128 * 1000 + n / 2) / n) as u16)
    }
    fn add(&mut self, result: Outcome) {
        match result {
            Outcome::Win => self.wins += 1,
            Outcome::Loss => self.losses += 1,
            Outcome::Draw => self.draws += 1,
            Outcome::Interrupted => self.interrupted += 1,
            Outcome::Unknown => self.unknown += 1,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Pick {
    pub fighter: &'static str,
    /// 1..=3. None never matches a specific variation.
    pub variation: Option<usize>,
}

impl Pick {
    fn from_meta(e: &mkx_record::Meta, side: usize) -> Option<Self> {
        let (fighter, n) = names::side(&e.info, side)?;
        Some(Self {
            fighter: fighter.script,
            variation: (1..=3).contains(&n).then_some(n),
        })
    }
    fn matches(self, actual: Option<Self>) -> bool {
        actual.is_some_and(|p| {
            p.fighter == self.fighter && (self.variation.is_none() || self.variation == p.variation)
        })
    }
}

#[derive(Clone)]
pub struct Match {
    pub id: i64,
    pub saved: i64,
    pub day: Option<Date>,
    pub frames: Option<u32>,
    pub mode: Option<String>,
    pub opponent: Option<SteamId>,
    pub name: Option<String>,
    pub mine: Option<Pick>,
    pub theirs: Option<Pick>,
    pub result: Outcome,
    pub quitality: bool,
    /// My rounds first, even when I was player two.
    pub score: Option<[u8; 2]>,
}

impl std::fmt::Debug for Match {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Match")
            .field("id", &self.id)
            .field("result", &self.result)
            .finish_non_exhaustive()
    }
}

/// Only locally observed online matches owned by this profile. Shared with
/// open drill-downs even if the current account or date range changes.
#[derive(Debug)]
pub struct PersonalResults {
    pub owner: SteamId,
    /// Both sides, all variations and all dates, including matches without a recording.
    pub alien_predator: usize,
    outcomes: std::collections::HashMap<i64, Outcome>,
}

impl PersonalResults {
    /// The archive supplies each matching row once, before set grouping.
    pub fn record(&self, ids: impl Iterator<Item = i64>) -> Record {
        let mut r = Record::default();
        for outcome in ids.filter_map(|id| self.outcomes.get(&id)) {
            r.add(*outcome);
        }
        r
    }
}

#[derive(Debug)]
pub struct History {
    personal: std::sync::OnceLock<std::sync::Arc<PersonalResults>>,
    owner: SteamId,
    matches: Vec<Match>,
    groups: Vec<std::ops::Range<usize>>,
    opponent_handles: std::sync::OnceLock<std::collections::HashMap<SteamId, i64>>,
}

impl History {
    pub fn personal(&self) -> std::sync::Arc<PersonalResults> {
        self.personal
            .get_or_init(|| {
                let mut alien_predator = 0;
                let outcomes = self
                    .matches
                    .iter()
                    .map(|m| {
                        if let (Some(a), Some(b)) = (m.mine, m.theirs)
                            && matches!(
                                (a.fighter, b.fighter),
                                ("alien", "predator") | ("predator", "alien")
                            )
                        {
                            alien_predator += 1;
                        }
                        (m.id, m.result)
                    })
                    .collect();
                std::sync::Arc::new(PersonalResults {
                    owner: self.owner,
                    outcomes,
                    alien_predator,
                })
            })
            .clone()
    }

    pub fn owner(&self) -> SteamId {
        self.owner
    }

    /// Build on a worker once per library revision. Never scan recordings or
    /// derive ownership from the players in a user-supplied file.
    pub fn load(home: &Path, owner: SteamId, zone: &TimeZone) -> index::Result<Self> {
        Self::load_if(home, owner, zone, &|| true)?.ok_or_else(|| "cancelled".into())
    }

    fn load_if(
        home: &Path,
        owner: SteamId,
        zone: &TimeZone,
        active: &impl Fn() -> bool,
    ) -> index::Result<Option<Self>> {
        let Some(matches) = index::read(home, |db| {
            let mut query = db.prepare(
                "SELECT m.id,m.meta,m.mtch,m.saved FROM matches m
                 WHERE m.origin='live' AND m.id IN (
                    SELECT o.match_id FROM observations o JOIN profiles p ON p.id=o.profile_id
                    WHERE p.steam_id=?1
                 ) ORDER BY m.saved DESC,m.id DESC",
            )?;
            let mut rows = query.query([i64::try_from(owner.get())?])?;
            let mut matches = Vec::new();
            let mut scanned = 0usize;
            while let Some(row) = rows.next()? {
                if scanned.is_multiple_of(128) && !active() {
                    return Ok(None);
                }
                scanned += 1;
                let raw = row.get_ref(1)?.as_blob()?;
                if raw.len() > 16384 {
                    return Err("invalid observation metadata".into());
                }
                let mut meta: mkx_record::Meta = serde_json::from_slice(raw)?;
                if meta.saved_unix != row.get::<_, i64>(3)? {
                    return Err("inconsistent observation date".into());
                }
                let bytes = row.get_ref(2)?.as_blob()?;
                if bytes.len() > mkx_record::match_data::MAX_V1_LEN {
                    return Err("invalid observation result".into());
                }
                let data = mkx_record::match_data::MatchData::parse(bytes)?;
                if !data.supported_match() || data.online() != Some(true) {
                    continue;
                }
                let Some(side) = owner.side(&meta.players) else {
                    continue;
                };
                let other = 1 - side;
                let info = &meta.info;
                let saved = meta.saved_unix;
                matches.push(Match {
                    id: row.get(0)?,
                    saved,
                    day: search::local_time(zone, saved).map(|d| d.date()),
                    frames: (info.frames > 0).then_some(info.frames),
                    mode: data.mode().map(str::to_owned),
                    mine: Pick::from_meta(&meta, side),
                    theirs: Pick::from_meta(&meta, other),
                    opponent: meta.players[other]
                        .steam_id
                        .as_deref()
                        .and_then(|s| SteamId::try_from(s.parse::<u64>().ok()?).ok()),
                    name: meta.players[other].name.take(),
                    result: Outcome::relative(data.outcome(), side),
                    quitality: data.quitality_winner().is_some(),
                    score: data.result().map(|(_, s)| [s[side], s[other]]),
                });
            }
            Ok(Some(matches))
        })?
        else {
            return Ok(None);
        };
        if !active() {
            return Ok(None);
        }
        let ids: Vec<_> = (0..matches.len()).rev().collect();
        let mut groups = Vec::new();
        Sets::partitions(
            &ids,
            |i| matches[i].saved,
            |i| {
                let m = &matches[i];
                let pair = m
                    .opponent
                    .filter(|&o| o != owner && !mkx_record::match_data::is_room(m.mode.as_deref()))
                    .map(|o| [owner.get(), o.get()]);
                (pair, m.frames.unwrap_or(0), m.mode.as_deref())
            },
            |games| {
                if games.len() >= 2 {
                    groups.push(games[games.len() - 1]..games[0] + 1);
                }
            },
        );
        groups.reverse();
        Ok(Some(Self {
            owner,
            matches,
            groups,
            personal: Default::default(),
            opponent_handles: Default::default(),
        }))
    }
}

#[derive(Default, Debug, Clone, Copy, PartialEq, Eq)]
pub enum Period {
    #[default]
    All,
    Last100,
    Range {
        first: Date,
        last: Date,
    },
}
impl Period {
    pub fn recent_days(today: Date, days: i32) -> Option<Self> {
        if !matches!(days, 1 | 7 | 30 | 90) {
            return None;
        }
        let first = today
            .checked_add(Span::new().try_days(1 - days).ok()?)
            .ok()?;
        Some(Self::Range { first, last: today })
    }
    fn contains(self, i: usize, day: Option<Date>) -> bool {
        match self {
            Self::All => true,
            Self::Last100 => i < 100,
            Self::Range { first, last } => day.is_some_and(|d| first <= d && d <= last),
        }
    }
}

#[derive(Default, Debug, Clone, Copy, PartialEq, Eq)]
pub struct Filter {
    pub period: Period,
    pub mine: Option<Pick>,
    pub theirs: Option<Pick>,
    pub opponent: Option<SteamId>,
    pub outcome: Option<Outcome>,
}

impl Filter {
    fn participants(self, m: &Match) -> bool {
        self.mine.is_none_or(|p| p.matches(m.mine))
            && self.theirs.is_none_or(|p| p.matches(m.theirs))
            && self.opponent.is_none_or(|id| m.opponent == Some(id))
    }
}

#[derive(Debug, Default)]
pub struct Summary<'a> {
    pub results: Record,
    pub matches: Vec<&'a Match>,
    pub recent: Vec<&'a Match>,
    pub current: Vec<i64>,
    pub best: Vec<i64>,
    pub frames: u64,
    pub missing_time: usize,
    pub by_day: std::collections::BTreeMap<Date, Record>,
    pub by_mode: std::collections::BTreeMap<Option<&'a str>, Record>,
}

#[derive(Debug)]
pub enum Drill {
    All,
    Outcome(Outcome),
    WinRate,
    Current,
    Best,
    Time,
    Day(Date),
    Mode(Option<String>),
}
impl Summary<'_> {
    pub fn ids(&self, which: Drill) -> Vec<i64> {
        match which {
            Drill::Current => return self.current.clone(),
            Drill::Best => return self.best.clone(),
            _ => {}
        }
        self.matches
            .iter()
            .filter(|m| match &which {
                Drill::All => true,
                Drill::WinRate => m.result.decided(),
                Drill::Outcome(outcome) => m.result == *outcome,
                Drill::Day(day) => m.day == Some(*day),
                Drill::Mode(mode) => m.mode == *mode,
                Drill::Time => m.frames.is_some(),
                Drill::Current | Drill::Best => unreachable!(),
            })
            .map(|m| m.id)
            .collect()
    }
}

#[derive(Debug)]
pub struct SetResult<'a> {
    /// Full set, newest member first, including games outside the filter.
    pub matches: &'a [Match],
    pub outcome: Outcome,
    pub score: Option<[usize; 2]>,
}

impl History {
    pub fn summary(&self, filter: Filter) -> Summary<'_> {
        let mut out = Summary::default();
        let mut run = Vec::new();
        let mut leading = true;
        for (i, m) in self.matches.iter().enumerate() {
            if !filter.period.contains(i, m.day) || !filter.participants(m) {
                continue;
            }
            if out.recent.len() < 10 {
                out.recent.push(m);
            }
            if m.result == Outcome::Win {
                if leading {
                    out.current.push(m.id);
                }
                run.push(m.id);
            } else {
                leading = false;
                if run.len() > out.best.len() {
                    std::mem::swap(&mut run, &mut out.best);
                }
                run.clear();
            }
            if filter.outcome.is_some_and(|o| m.result != o) {
                continue;
            }
            out.matches.push(m);
            out.results.add(m.result);
            if let Some(n) = m.frames {
                out.frames += u64::from(n);
            } else {
                out.missing_time += 1;
            }
            if let Some(day) = m.day {
                out.by_day.entry(day).or_default().add(m.result);
            }
            out.by_mode
                .entry(m.mode.as_deref())
                .or_default()
                .add(m.result);
        }
        if run.len() > out.best.len() {
            out.best = run;
        }
        out
    }

    pub fn sets(&self, filter: Filter) -> (Record, Vec<SetResult<'_>>) {
        let mut totals = Record::default();
        let mut sets = Vec::new();
        for group in &self.groups {
            let games = &self.matches[group.clone()];
            if !filter.period.contains(group.start, games[0].day)
                || !games.iter().any(|m| filter.participants(m))
            {
                continue;
            }
            let mut r = Record::default();
            for m in games {
                r.add(m.result);
            }
            let outcome = if r.unknown + r.interrupted > 0 {
                Outcome::Unknown
            } else if r.wins > r.losses {
                Outcome::Win
            } else if r.losses > r.wins {
                Outcome::Loss
            } else {
                Outcome::Draw
            };
            if filter.outcome.is_some_and(|o| o != outcome) {
                continue;
            }
            totals.add(outcome);
            sets.push(SetResult {
                matches: games,
                outcome,
                score: (outcome != Outcome::Unknown).then_some([r.wins, r.losses]),
            });
        }
        (totals, sets)
    }
}
