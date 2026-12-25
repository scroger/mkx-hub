use super::{History, Pick, names};
use std::cmp::Reverse;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Frequency {
    pub pick: Pick,
    pub mkx: Option<u64>,
    pub registered: u64,
}

impl Frequency {
    pub fn frequency(self) -> u64 {
        self.registered.max(self.mkx.unwrap_or(0))
    }
}

#[derive(Debug)]
pub struct Roster {
    /// Descending frequency, then local use, then stable catalogue order.
    pub fighters: Vec<Frequency>,
    pub current: Option<&'static str>,
    pub learning: Option<&'static str>,
}

impl Roster {
    pub fn top(&self) -> &[Frequency] {
        &self.fighters[..self.fighters.len().min(3)]
    }
    pub fn avatar(&self) -> Option<Pick> {
        self.fighters.first().map(|f| f.pick)
    }
}

#[derive(Default, Clone, Copy)]
struct Usage {
    total: u64,
    halves: [usize; 2],
    variations: [usize; 3],
}

impl History {
    /// Takes lifetime online totals by script for this account, never filtered counts.
    pub fn roster(&self, online: impl Fn(&str) -> Option<u64>) -> Roster {
        let mut usage = [Usage::default(); names::ROSTER.len()];
        for (i, m) in self.matches.iter().enumerate() {
            let Some(pick) = m.mine else { continue };
            let Some(j) = names::ROSTER.iter().position(|f| f.script == pick.fighter) else {
                continue;
            };
            let u = &mut usage[j];
            u.total += 1;
            if i < 100 {
                u.halves[i / 50] += 1;
            }
            if let Some(n @ 1..=3) = pick.variation {
                u.variations[n - 1] += 1;
            }
        }
        let mut fighters = Vec::new();
        let mut current = None;
        let mut learning = None;
        for (f, u) in names::ROSTER.iter().zip(usage) {
            let script = f.script;
            let variation = (1..=3)
                .filter(|&n| u.variations[n - 1] > 0)
                .min_by_key(|&n| Reverse(u.variations[n - 1]));
            let frequency = Frequency {
                pick: Pick {
                    fighter: script,
                    variation,
                },
                mkx: online(script),
                registered: u.total,
            };
            if frequency.frequency() > 0 {
                fighters.push(frequency);
            }
            let [recent, prior] = u.halves;
            let consider = |role: &mut Option<((usize, u64), &'static str)>, score| {
                let key = (score, u.total);
                if role.is_none_or(|(prev, _)| key > prev) {
                    *role = Some((key, script));
                }
            };
            if self.matches.len() >= 20 && recent + prior > 0 {
                consider(&mut current, recent + prior);
            }
            // In a 50-match window five additional appearances equal ten percentage points.
            if self.matches.len() >= 100 && recent >= 10 && recent >= prior + 5 {
                consider(&mut learning, recent - prior);
            }
        }
        fighters.sort_by_key(|f| Reverse((f.frequency(), f.registered)));
        Roster {
            fighters,
            current: current.map(|(_, f)| f),
            learning: learning.map(|(_, f)| f),
        }
    }
}
