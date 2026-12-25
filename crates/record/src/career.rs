//! Read-only MK10PSET career statistics. No account or file path is part of a snapshot.
use crate::save;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

pub const MAX_BYTES: usize = 4 * 1024 * 1024;
const MAX_ENTRIES: usize = 128;

pub mod boards;
#[cfg(test)]
mod tests;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Totals {
    pub wins: u32,
    pub losses: u32,
}

impl Totals {
    pub fn played(self) -> u64 {
        u64::from(self.wins) + u64::from(self.losses)
    }
    fn checked(played: u32, wins: u32, losses: u32) -> Option<Self> {
        (wins.checked_add(losses)? == played).then_some(Self { wins, losses })
    }
    fn plus(self, other: Self) -> Option<Self> {
        let result = Self {
            wins: self.wins.checked_add(other.wins)?,
            losses: self.losses.checked_add(other.losses)?,
        };
        (result.played() <= u64::from(u32::MAX)).then_some(result)
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Split {
    pub online: Totals,
    pub offline: Totals,
}
impl Split {
    pub fn combined(self) -> Option<Totals> {
        self.online.plus(self.offline)
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Career {
    pub totals: Split,
    /// Preserve unknown two-letter codes without assigning them to a fighter.
    pub fighters: BTreeMap<String, Split>,
}

impl Career {
    pub fn valid(&self) -> bool {
        self.totals.combined().is_some()
            && self.fighters.len() <= MAX_ENTRIES
            && self
                .fighters
                .iter()
                .all(|(code, split)| valid_code(code.as_bytes()) && split.combined().is_some())
    }
    pub fn fighter(&self, script: &str) -> Option<Split> {
        let code = match script {
            "alien" => "AL",
            "aztec" => "AZ",
            "boraichodlc" => "BO",
            "cagejr" => "CJ",
            "ermac" => "ER",
            "goro" => "GO",
            "jason" => "JV",
            "jax" => "JX",
            "jaxjr" => "JJ",
            "johnnycage" => "JC",
            "kano" => "KA",
            "kenshi" => "KN",
            "kenshijr" => "KJ",
            "kitana" => "KT",
            "kunglao" => "KL",
            "kunglaojr" => "LJ",
            "ladybug" => "LB",
            "leatherface" => "LF",
            "liukang" => "LK",
            "mastermale" => "MB",
            "mileena" => "ML",
            "nomad" => "NO",
            "predator" => "PR",
            "quanchi" => "QC",
            "raiden" => "RA",
            "reptile" => "RP",
            "scorpion" => "SC",
            "shinnok" => "SH",
            "sonya" => "SO",
            "subzero" => "SZ",
            "tanyadlc" => "TA",
            "tremor" => "TR",
            "triborg" => "TB",
            _ => return None,
        };
        self.fighters.get(code).copied()
    }
    pub fn parse(raw: &[u8]) -> Option<Self> {
        if raw.len() > MAX_BYTES {
            return None;
        }
        let body = crate::decode_save_file(raw).ok()?;
        let mut header = Reader(&body);
        let checksum = header.word()?;
        let len = usize::try_from(header.word()?).ok()?;
        if len != header.0.len() || checksum != save::ue3_crc(header.0) {
            return None;
        }
        Self::from_payload(header.0)
    }
    fn from_payload(bytes: &[u8]) -> Option<Self> {
        // Categories have a variable offset. Match the supported schema and
        // reject ambiguous sections rather than guessing by character map order.
        let mp = anchor(bytes, &[1, 134, 49])?;
        let sp = anchor(bytes, &[2, 106, 3])?;
        let mut online = Reader(bytes.get(mp + 8..sp)?);
        online.field(49)?;
        let mut offline = Reader(bytes.get(sp + 8..)?);
        let mut fighters = BTreeMap::new();
        // Mode parents can differ from the aggregate stored at the start of
        // the online category. Offline mode subtotals can overlap as well.
        online.category(&mut fighters, |f| &mut f.online)?;
        let local = offline.category(&mut fighters, |f| &mut f.offline)?;
        let totals = Split {
            online: online.online_modes()?,
            offline: local,
        };
        let result = Self { totals, fighters };
        result.valid().then_some(result)
    }
}

fn valid_code(bytes: &[u8]) -> bool {
    bytes.len() == 2 && bytes.iter().all(u8::is_ascii_uppercase)
}

fn anchor(bytes: &[u8], words: &[u32]) -> Option<usize> {
    let tag: Vec<_> = words.iter().flat_map(|x| x.to_le_bytes()).collect();
    let mut found = bytes
        .windows(tag.len())
        .enumerate()
        .filter(|(_, w)| *w == tag);
    let pos = found.next()?.0;
    found.next().is_none().then_some(pos)
}

struct Reader<'a>(&'a [u8]);

impl<'a> Reader<'a> {
    fn word(&mut self) -> Option<u32> {
        let (v, rest) = self.0.split_first_chunk::<4>()?;
        self.0 = rest;
        Some(u32::from_le_bytes(*v))
    }
    fn field(&mut self, id: u32) -> Option<u32> {
        if self.word()? != id {
            return None;
        }
        self.word()
    }
    fn map(
        &mut self,
        id: u32,
        limit: usize,
        mut visit: impl FnMut(&'a [u8], u32) -> Option<()>,
    ) -> Option<()> {
        let n = usize::try_from(self.field(id)?).ok()?;
        if n > limit {
            return None;
        }
        for _ in 0..n {
            let len = usize::try_from(self.word()?).ok()?;
            if !(2..=64).contains(&len) {
                return None;
            }
            let (label, rest) = self.0.split_at_checked(len)?;
            self.0 = rest;
            visit(label.strip_suffix(&[0])?, self.word()?)?;
        }
        Some(())
    }
    fn characters(&mut self, id: u32) -> Option<BTreeMap<&'a str, u32>> {
        let mut out = BTreeMap::new();
        self.map(id, MAX_ENTRIES, |key, n| {
            if !valid_code(key) || out.insert(std::str::from_utf8(key).ok()?, n).is_some() {
                return None;
            }
            Some(())
        })?;
        Some(out)
    }
    fn category(
        &mut self,
        fighters: &mut BTreeMap<String, Split>,
        select: fn(&mut Split) -> &mut Totals,
    ) -> Option<Totals> {
        let scalar = Totals::checked(self.field(3)?, self.field(4)?, self.field(5)?)?;
        self.field(6)?;
        self.field(8)?;
        self.characters(7)?;
        self.field(9)?;
        self.field(11)?;
        self.characters(12)?;
        for id in [19, 15, 20, 344, 21, 22] {
            self.field(id)?;
        }
        let mut played = self.characters(23)?;
        for id in [24, 25] {
            self.map(id, MAX_ENTRIES * 4, |key, _| {
                (key.len() == 4
                    && valid_code(&key[..2])
                    && key[2] == b' '
                    && key[3].is_ascii_digit())
                .then_some(())
            })?;
        }
        for id in [13, 29, 37] {
            self.field(id)?;
        }
        let wins = self.characters(36)?;
        for &code in wins.keys() {
            played.entry(code).or_default();
        }
        for (code, count) in played {
            let wins = wins.get(code).copied().unwrap_or_default();
            *select(fighters.entry(code.to_owned()).or_default()) = Totals {
                wins,
                losses: count.checked_sub(wins)?,
            };
        }
        Some(scalar)
    }
    fn online_modes(&self) -> Option<Totals> {
        let mut totals = None;
        // Variable-sized game records separate the fighters from the modes.
        let mut candidates = 0;
        for (i, w) in self.0.windows(4).enumerate() {
            if w != 54u32.to_le_bytes() {
                continue;
            }
            candidates += 1;
            if candidates > 128 {
                return None;
            }
            if let Some(record) = Reader(&self.0[i..]).mode_group()
                && totals.replace(record).is_some()
            {
                return None;
            }
        }
        totals
    }
    fn mode_group(&mut self) -> Option<Totals> {
        let mut parents = [[None; 3]; 2];
        let mut has_children = [false; 2];
        for id in 54..=59 {
            self.map(id, MAX_ENTRIES, |key, n| {
                if !key.starts_with(b"GM_")
                    || !key
                        .iter()
                        .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit() || *b == b'_')
                {
                    return None;
                }
                if id >= 57 {
                    let row = match key {
                        b"GM_PLAYER_MATCH_ON" => 0,
                        b"GM_RANKED_ON" => 1,
                        _ => {
                            if n > 0 {
                                has_children[0] |= key.starts_with(b"GM_PLAYER_MATCH_ON_");
                                has_children[1] |= key.starts_with(b"GM_RANKED_ON_");
                            }
                            return Some(());
                        }
                    };
                    if parents[row][(id - 57) as usize].replace(n).is_some() {
                        return None;
                    }
                }
                Some(())
            })?;
        }
        self.field(60)?;
        if parents
            .iter()
            .zip(has_children)
            .any(|(r, child)| r[0].is_none() && (child || r[1..].iter().any(Option::is_some)))
        {
            return None;
        }
        let mut total = Totals::default();
        for [played, wins, losses] in parents {
            total = total.plus(Totals::checked(
                played.unwrap_or_default(),
                wins.unwrap_or_default(),
                losses.unwrap_or_default(),
            )?)?;
        }
        Some(total)
    }
}
