//! Bound chart geometry by the number of columns, never by the age of the library.
use super::*;
use crate::search::HintStats;
use std::collections::HashMap;

#[derive(Debug)]
pub struct Interval {
    pub first: Date,
    pub last: Date,
    pub results: Record,
}

#[derive(Debug)]
struct Hit {
    day: Option<Date>,
    theirs: Option<u8>,
    opponent: Option<i64>,
    fighter: Option<u8>,
    outcome: Outcome,
    bucket: Option<u8>,
    timed: bool,
    current: bool,
    best: bool,
}

/// One account in the active period. A representative match ID is the
/// selection handle, so a selection never depends on a nickname or a displayed ID.
pub struct Opponent {
    pub id: SteamId,
    pub name: String,
    pub search: String,
    pub aliases: Vec<String>,
    pub same_name: bool,
    pub last_day: Option<Date>,
    pub results: Record,
    picks: HashMap<u8, Record>,
}

impl std::fmt::Debug for Opponent {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Opponent")
            .field("results", &self.results)
            .finish_non_exhaustive()
    }
}

impl Opponent {
    pub fn fighter(&self, index: usize, variation: usize) -> Record {
        self.picks
            .get(&Trend::fighter_key(index, variation))
            .copied()
            .unwrap_or_default()
    }
}

/// For each picker, keep the constraints on the other two fields. Replacing
/// a selection must not restrict suggestions to its current value.
#[derive(Debug, Default)]
pub struct MatchupChoices {
    pub score: Record,
    pub fighters: [HashMap<u8, HintStats>; 2],
    pub opponents: HashMap<i64, HintStats>,
}

#[derive(Debug)]
pub struct Trend {
    pub personal: std::sync::Arc<PersonalResults>,
    pub sets: Record,
    // Complete sets, in play order, including matches before the period.
    set_games: Vec<Vec<i64>>,
    pub opponents: HashMap<i64, Opponent>,
    /// Highest and lowest win rates across character pairs in this period.
    pub matrix: Matchups,
    pub highlights: [Option<([u8; 2], Record)>; 2],
    pub owner: SteamId,
    pub results: Record,
    pub current: usize,
    pub best: usize,
    pub frames: u64,
    pub missing_time: usize,
    pub intervals: Vec<Interval>,
    /// Total, variations 1–3, and an unknown variation for each fighter.
    pub fighters: Vec<[Record; 5]>,
    hits: HashMap<i64, Hit>,
}

impl Trend {
    pub fn featured_opponents(&self) -> [Option<(&i64, &Opponent)>; 2] {
        let frequent = self
            .opponents
            .iter()
            .min_by_key(|(_, o)| (std::cmp::Reverse(o.results.played()), o.id.get()));
        let toughest = self
            .opponents
            .iter()
            .filter(|(_, o)| o.results.decided() >= 10)
            .min_by(|(_, a), (_, b)| {
                a.results
                    .rank(&b.results, false)
                    .then_with(|| a.id.get().cmp(&b.id.get()))
            });
        [frequent, toughest]
    }
    /// Reuse the owner's boundaries even when the library contains imports.
    pub fn project_sets(&self, entries: &[crate::Entry]) -> Sets {
        Sets::from_groups(entries, &self.set_games)
    }

    pub fn period(preset: u8, from: &str, until: &str, today: Date) -> Option<Period> {
        match preset {
            0 => Some(Period::All),
            1..=4 => Period::recent_days(today, [1, 7, 30, 90][usize::from(preset - 1)]),
            5 => Some(Period::Last100),
            6 => {
                let first = search::calendar_day(from)?;
                let last = search::calendar_day(until)?;
                (first <= last).then_some(Period::Range { first, last })
            }
            _ => None,
        }
    }

    pub fn new(history: &History, period: Period) -> Self {
        let filter = Filter {
            period,
            ..Default::default()
        };
        let s = history.summary(filter);
        let (sets, groups) = history.sets(filter);
        let set_games = groups
            .into_iter()
            .map(|g| g.matches.iter().rev().map(|m| m.id).collect())
            .collect();
        let mut intervals = Vec::new();
        if let (Some(&a), Some(&b)) = (s.by_day.keys().next(), s.by_day.keys().next_back()) {
            let (first, last) = match period {
                Period::Range { first, last } => (first, last),
                _ => (a, b),
            };
            let days = (last - first).get_days() + 1;
            let count = days.min(10);
            let at = |n: i32| first + Span::new().days(n);
            for i in 0..count {
                intervals.push(Interval {
                    first: at(i * days / count),
                    last: at((i + 1) * days / count - 1),
                    results: Record::default(),
                });
            }
        }
        let mut fighters = vec![[Record::default(); 5]; names::ROSTER.len()];
        // Use the first meeting in the whole history, even if it is outside
        // the selected period. New matches must not invalidate an open picker.
        let accounts = history.opponent_handles.get_or_init(|| {
            let mut accounts = HashMap::new();
            for m in history.matches.iter().rev() {
                if let Some(id) = m.opponent {
                    accounts.entry(id).or_insert(m.id);
                }
            }
            accounts
        });
        let mut opponents = HashMap::new();
        let mut pairs = Breakdown::default();
        let mut hits = HashMap::with_capacity(s.matches.len());
        for m in s.matches {
            let bucket = m.day.and_then(|day| {
                intervals
                    .iter()
                    .position(|v| v.first <= day && day <= v.last)
            });
            if let Some(i) = bucket {
                intervals[i].results.add(m.result);
            }
            let fighter = m.mine.and_then(|pick| {
                let index = names::ROSTER
                    .iter()
                    .position(|f| f.script == pick.fighter)?;
                let v = pick.variation.filter(|n| (1..=3).contains(n)).unwrap_or(4);
                fighters[index][0].add(m.result);
                fighters[index][v].add(m.result);
                Some(Self::fighter_key(index, v))
            });
            let theirs = m.theirs.and_then(|pick| {
                if let Some(mine) = m.mine {
                    pairs
                        .matrix
                        .entry((mine.fighter, pick.fighter))
                        .or_default()
                        .add(m.result);
                }
                let index = names::ROSTER
                    .iter()
                    .position(|f| f.script == pick.fighter)?;
                Some(Self::fighter_key(
                    index,
                    pick.variation.filter(|n| (1..=3).contains(n)).unwrap_or(4),
                ))
            });
            let opponent = m.opponent.filter(|&id| id != history.owner()).map(|id| {
                let token = accounts[&id];
                let row = opponents.entry(token).or_insert_with(|| Opponent {
                    id,
                    name: String::new(),
                    aliases: Vec::new(),
                    same_name: false,
                    last_day: None,
                    search: id.get().to_string(),
                    results: Record::default(),
                    picks: HashMap::new(),
                });
                if row.name.is_empty()
                    && let Some(n) = m.name.as_deref().map(str::trim).filter(|n| !n.is_empty())
                {
                    row.name = n.chars().take(64).collect();
                    row.search.push(' ');
                    row.search.push_str(&search::player_query(&row.name));
                }
                row.results.add(m.result);
                row.last_day = row.last_day.max(m.day);
                if let Some(key) = fighter {
                    row.picks.entry(key).or_default().add(m.result);
                    row.picks.entry(key - key % 5).or_default().add(m.result);
                }
                token
            });
            hits.insert(
                m.id,
                Hit {
                    day: m.day,
                    theirs,
                    opponent,
                    fighter,
                    outcome: m.result,
                    bucket: bucket.map(|v| v as u8),
                    timed: m.frames.is_some(),
                    current: false,
                    best: false,
                },
            );
        }
        for id in &s.current {
            if let Some(h) = hits.get_mut(id) {
                h.current = true;
            }
        }
        for id in &s.best {
            if let Some(h) = hits.get_mut(id) {
                h.best = true;
            }
        }
        let mut highlights = [true, false].map(|best| {
            let pair = pairs.matchup(best)?;
            let key = |s| {
                names::ROSTER
                    .iter()
                    .position(|f| f.script == s)
                    .map(|i| Self::fighter_key(i, 0))
            };
            Some(([key(pair.0)?, key(pair.1)?], pairs.matrix[&pair]))
        });
        if highlights[0] == highlights[1] {
            highlights[1] = None;
        }
        Self {
            sets,
            set_games,
            matrix: Matchups::new(pairs),
            highlights,
            opponents,
            fighters,
            personal: history.personal(),
            owner: history.owner(),
            results: s.results,
            current: s.current.len(),
            best: s.best.len(),
            frames: s.frames,
            missing_time: s.missing_time,
            intervals,
            hits,
        }
    }

    // Keys 0..30 belong to the totals and chart. The remaining small keys
    // identify a catalogue entry, independent of sorting, paging and locale.
    pub fn fighter_key(index: usize, variation: usize) -> u8 {
        (30 + index * 5 + variation) as u8
    }

    pub fn fighter_row(&self, key: u8) -> Option<(usize, usize, Record)> {
        let n = usize::from(key.checked_sub(30)?);
        let row = self.fighters.get(n / 5)?[n % 5];
        (row.played() > 0).then_some((n / 5, n % 5, row))
    }

    pub fn record(&self, ids: impl Iterator<Item = i64>) -> Record {
        let mut r = Record::default();
        for id in ids {
            if let Some(h) = self.hits.get(&id) {
                r.add(h.outcome)
            }
        }
        r
    }

    /// The two chart series occupy alternating columns after the ten totals.
    pub fn includes(&self, id: i64, metric: u8) -> bool {
        self.includes_against(id, metric, None)
    }

    pub fn includes_against(&self, id: i64, metric: u8, opponent: Option<i64>) -> bool {
        self.includes_pair(id, metric, opponent, [0; 2])
    }
    pub fn matchup_choices(
        &self,
        picks: [u8; 2],
        opponent: Option<i64>,
        outcome: u8,
    ) -> MatchupChoices {
        let mut choices = MatchupChoices::default();
        for hit in self.hits.values() {
            if !hit.accepts(outcome) {
                continue;
            }
            let us = Hit::fits(hit.fighter, picks[0]);
            let them = Hit::fits(hit.theirs, picks[1]);
            let player = opponent.is_none() || opponent == hit.opponent;
            if us && them {
                if player {
                    choices.score.add(hit.outcome);
                }
                if let Some(id) = hit.opponent {
                    choices.opponents.entry(id).or_default().add(hit.day);
                }
            }
            if player {
                for (i, key) in [hit.fighter.filter(|_| them), hit.theirs.filter(|_| us)]
                    .into_iter()
                    .enumerate()
                {
                    if let Some(k) = key {
                        let group = &mut choices.fighters[i];
                        group.entry(k - k % 5).or_default().add(hit.day);
                        if matches!(k % 5, 1..=3) {
                            group.entry(k).or_default().add(hit.day);
                        }
                    }
                }
            }
        }
        choices
    }

    pub fn pair_result(&self, picks: [u8; 2], opponent: Option<i64>, outcome: u8) -> Record {
        let mut result = Record::default();
        for hit in self.hits.values() {
            if hit.matches(picks, opponent) && hit.accepts(outcome) {
                result.add(hit.outcome)
            }
        }
        result
    }
    pub fn includes_pair(
        &self,
        id: i64,
        metric: u8,
        opponent: Option<i64>,
        picks: [u8; 2],
    ) -> bool {
        let Some(h) = self.hits.get(&id) else {
            return false;
        };
        if !h.matches(picks, opponent) {
            return false;
        }
        match metric {
            0 => true,
            1 => h.outcome == Outcome::Win,
            2 => h.outcome == Outcome::Loss,
            3 => h.outcome.decided(),
            4 => h.current,
            5 => h.best,
            6 => h.timed,
            7 => h.outcome == Outcome::Draw,
            8 => h.outcome == Outcome::Interrupted,
            9 => h.outcome == Outcome::Unknown,
            10..=29 => {
                h.bucket == Some((metric - 10) / 2)
                    && (metric.is_multiple_of(2) || h.outcome.decided())
            }
            k => h
                .fighter
                .is_some_and(|actual| actual == k || (k.is_multiple_of(5) && actual / 5 == k / 5)),
        }
    }
}

impl Hit {
    fn accepts(&self, outcome: u8) -> bool {
        outcome == 0
            || outcome == 1 && self.outcome == Outcome::Win
            || outcome == 2 && self.outcome == Outcome::Loss
    }
    fn fits(actual: Option<u8>, key: u8) -> bool {
        key == 0 || actual.is_some_and(|a| key == a || key.is_multiple_of(5) && a / 5 == key / 5)
    }
    fn matches(&self, picks: [u8; 2], opponent: Option<i64>) -> bool {
        (opponent.is_none() || opponent == self.opponent)
            && Self::fits(self.fighter, picks[0])
            && Self::fits(self.theirs, picks[1])
    }
}

/// Rank each axis independently, putting the most played fighters first.
/// Only the worker builds the axes. Scrolling never scans the match history.
#[derive(Debug)]
pub struct Matchups {
    pub rows: Vec<usize>,
    pub columns: Vec<usize>,
    results: HashMap<(&'static str, &'static str), Record>,
}
impl Matchups {
    fn new(pairs: Breakdown) -> Self {
        let mut counts = [[0usize; names::ROSTER.len()]; 2];
        for (&(a, b), r) in &pairs.matrix {
            for (side, name) in [a, b].into_iter().enumerate() {
                if let Some(i) = names::ROSTER.iter().position(|f| f.script == name) {
                    counts[side][i] += r.played();
                }
            }
        }
        let [rows, columns] = counts.map(|usage| {
            let mut ids: Vec<_> = (0..usage.len()).filter(|&i| usage[i] > 0).collect();
            ids.sort_unstable_by_key(|&i| (std::cmp::Reverse(usage[i]), i));
            ids
        });
        Self {
            rows,
            columns,
            results: pairs.matrix,
        }
    }
    pub fn record(&self, row: usize, column: usize) -> Record {
        self.results
            .get(&(names::ROSTER[row].script, names::ROSTER[column].script))
            .copied()
            .unwrap_or_default()
    }
}
