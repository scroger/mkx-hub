use super::{Pick, Record, SteamId, Summary};
use std::cmp::{Ordering, Reverse};
use std::collections::HashMap;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Confidence {
    Empty,
    Small,
    Normal,
    Established(Strength),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Strength {
    Poor,
    Negative,
    Even,
    Positive,
    Great,
}

impl Record {
    pub fn confidence(&self) -> Confidence {
        match self.decided() {
            0 => Confidence::Empty,
            1..=9 => Confidence::Small,
            10..=29 => Confidence::Normal,
            n => {
                let w = self.wins as u128 * 100;
                let n = n as u128;
                Confidence::Established(if w >= 70 * n {
                    Strength::Great
                } else if w >= 55 * n {
                    Strength::Positive
                } else if w <= 30 * n {
                    Strength::Poor
                } else if w <= 45 * n {
                    Strength::Negative
                } else {
                    Strength::Even
                })
            }
        }
    }

    pub(super) fn rank(&self, other: &Self, best: bool) -> Ordering {
        let order = (self.wins as u128 * other.decided() as u128)
            .cmp(&(other.wins as u128 * self.decided() as u128));
        (if best { order.reverse() } else { order })
            .then_with(|| other.decided().cmp(&self.decided()))
    }
}

type Pair = (&'static str, &'static str);

#[derive(Default, Debug)]
pub struct Breakdown {
    pub fighters: HashMap<&'static str, Record>,
    pub variations: HashMap<Pick, Record>,
    pub opponents: HashMap<SteamId, Record>,
    pub matrix: HashMap<Pair, Record>,
    pub pairs: HashMap<(Pick, Pick), Record>,
}

impl Summary<'_> {
    pub fn breakdown(&self) -> Breakdown {
        let mut out = Breakdown::default();
        for m in &self.matches {
            if let Some(id) = m.opponent {
                out.opponents.entry(id).or_default().add(m.result);
            }
            let Some(mine) = m.mine else { continue };
            out.fighters.entry(mine.fighter).or_default().add(m.result);
            if mine.variation.is_some() {
                out.variations.entry(mine).or_default().add(m.result);
            }
            let Some(theirs) = m.theirs else { continue };
            out.matrix
                .entry((mine.fighter, theirs.fighter))
                .or_default()
                .add(m.result);
            if mine.variation.is_some() && theirs.variation.is_some() {
                out.pairs.entry((mine, theirs)).or_default().add(m.result);
            }
        }
        out
    }
}

impl Breakdown {
    pub fn frequent(&self) -> Option<SteamId> {
        self.opponents
            .iter()
            .min_by_key(|(id, r)| (Reverse(r.played()), id.get()))
            .map(|(&id, _)| id)
    }
    pub fn toughest(&self) -> Option<SteamId> {
        self.opponents
            .iter()
            .filter(|(_, r)| r.decided() >= 10)
            .min_by(|(a, x), (b, y)| x.rank(y, false).then_with(|| a.get().cmp(&b.get())))
            .map(|(&id, _)| id)
    }
    pub fn matchup(&self, best: bool) -> Option<Pair> {
        self.matrix
            .iter()
            .filter(|(_, r)| r.decided() >= 10)
            .min_by(|(a, x), (b, y)| x.rank(y, best).then_with(|| a.cmp(b)))
            .map(|(&pair, _)| pair)
    }
}
