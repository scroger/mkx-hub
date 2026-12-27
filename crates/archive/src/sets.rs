//! A projection of one deduplicated history snapshot. Never group a filtered list.
use crate::{Entry, search::Filters};
use mkx_record::names;

#[derive(Default, Debug)]
pub struct Sets {
    membership: Vec<Option<usize>>,
    groups: Vec<Set>,
    viewer: Option<String>,
}

#[derive(Default, Debug)]
pub struct Set {
    /// Entry indices from first to last, regardless of library sort order.
    pub games: Vec<usize>,
    pub scores: Vec<Option<[usize; 2]>>,
    pub wins: [usize; 2],
    pub missing: usize,
    pub fighters: [Vec<Fighter>; 2],
    /// Present only for a personal King of the Hill or Survivor session. The left side
    /// is always the viewer, regardless of controller slot.
    pub hill: Option<Hill>,
}

pub use mkx_record::match_data::{KOTH, PRIVATE_KOTH};
use mkx_record::match_data::{is_room, is_survivor};

#[derive(Debug)]
pub struct Hill {
    pub survivor: bool,
    pub owner: u64,
    pub rivals: Vec<Rival>,
}

#[derive(Debug)]
pub struct Rival {
    pub id: u64,
    pub latest: usize,
    pub played: usize,
    pub wins: [usize; 2],
    last_position: usize,
}

#[derive(Debug)]
pub struct Fighter {
    pub script: &'static str,
    pub played: usize,
    pub wins: usize,
}

#[derive(Default, Debug)]
pub struct Results {
    /// First matching entry in display order represents each visible group.
    pub rows: Vec<usize>,
    pub filtered: bool,
    pub count: usize,
    hits: Vec<bool>,
    counts: Vec<usize>,
}

impl Results {
    pub fn hit(&self, i: usize) -> bool {
        self.hits.get(i).copied().unwrap_or(false)
    }
    pub fn found(&self, sets: &Sets, i: usize) -> usize {
        sets.membership[i].map_or(usize::from(self.hit(i)), |g| self.counts[g])
    }
}

impl Filters<'_> {
    pub fn active(&self) -> bool {
        self.favorites
            || self.recorded
            || self.kind != 0
            || self.outcome != 0
            || [
                self.from,
                self.until,
                self.player,
                self.fighter,
                self.fighter_key,
            ]
            .iter()
            .any(|s| !s.trim().is_empty())
    }
}

fn pair(e: &Entry) -> Option<[u64; 2]> {
    if e.meta.saved_unix <= 0
        || e.meta.info.frames == 0
        || e.local_match().is_some()
        || e.match_data.as_ref().and_then(|d| d.online()) == Some(false)
    {
        return None;
    }
    let [a, b] = e.meta.players.each_ref().map(|p| {
        let s = p.steam_id.as_deref()?;
        let n = s.parse::<u64>().ok()?;
        (s.len() == 17 && n >> 32 == 0x0110_0001 && n as u32 != 0).then_some(n)
    });
    let (a, b) = (a?, b?);
    (a != b).then_some([a.min(b), a.max(b)])
}

fn adjacent(earlier: i64, later: i64, frames: u32) -> bool {
    later
        .checked_sub(earlier)
        .and_then(|s| s.checked_mul(60))
        .and_then(|f| f.checked_sub(i64::from(frames)))
        .is_some_and(|gap| (0..54_000).contains(&gap))
}

impl Sets {
    pub(crate) fn from_groups(entries: &[Entry], groups: &[Vec<i64>]) -> Self {
        let index: std::collections::HashMap<_, _> = entries
            .iter()
            .enumerate()
            .filter_map(|(i, e)| Some((e.match_id?, i)))
            .collect();
        let mut out = Self {
            membership: vec![None; entries.len()],
            ..Self::default()
        };
        // The archive may be refreshing. Never show a partial set as a complete one.
        let mut games = Vec::new();
        for group in groups {
            games.clear();
            games.extend(group.iter().filter_map(|id| index.get(id).copied()));
            if games.len() == group.len() {
                out.push(entries, &games, None);
            }
        }
        out
    }

    pub fn build(entries: &[Entry]) -> Self {
        Self::for_viewer(entries, "")
    }

    pub fn needs_viewer(&self, viewer: &str) -> bool {
        self.viewer.as_deref().is_some_and(|id| id != viewer)
    }

    pub fn for_viewer(entries: &[Entry], viewer: &str) -> Self {
        let owner = viewer.parse::<u64>().ok().filter(|_| viewer.len() == 17);
        let mut out = Self {
            membership: vec![None; entries.len()],
            ..Self::default()
        };
        let mut ids: Vec<_> = (0..entries.len()).rev().collect();
        let time = |i: usize| entries[i].meta.saved_unix;
        ids.sort_by_key(|&i| time(i));
        let mut has_hill = false;
        Self::partitions(
            &ids,
            time,
            |i| {
                let item = &entries[i];
                let mode = item.match_data.as_ref().and_then(|d| d.mode());
                let players = pair(item);
                let key = if is_room(mode) {
                    has_hill = true;
                    // Legacy files have no local receipt. For live matches
                    // require the recorded participant, not just a visible ID.
                    let eligible = item.origin != crate::MatchOrigin::Observed
                        || item
                            .hill_side
                            .and_then(|i| item.meta.players.get(usize::from(i)))
                            .and_then(|p| p.steam_id.as_deref())
                            == Some(viewer);
                    // Zero cannot be a valid Steam identity. No other mode
                    // can join a session, even if its mode label is missing.
                    players.and_then(|ids| {
                        owner
                            .filter(|id| eligible && ids.contains(id))
                            .map(|id| [id, 0])
                    })
                } else {
                    players
                };
                (key, item.meta.info.frames, mode)
            },
            |games| {
                let hill = games.first().is_some_and(|&i| {
                    is_room(entries[i].match_data.as_ref().and_then(|d| d.mode()))
                });
                out.push(entries, games, owner.filter(|_| hill))
            },
        );
        out.viewer = has_hill.then(|| viewer.to_owned());
        out
    }

    // Input is chronological. Statistics can use the same boundaries without
    // building a second archive of paths, aliases and recording metadata.
    pub(super) fn partitions<'a>(
        ids: &[usize],
        time: impl Fn(usize) -> i64,
        mut details: impl FnMut(usize) -> (Option<[u64; 2]>, u32, Option<&'a str>),
        mut emit: impl FnMut(&[usize]),
    ) {
        let mut start = 0;
        let mut last_pair = None;
        let mut known = None;
        for (pos, &i) in ids.iter().enumerate() {
            let (players, frames, mode) = details(i);
            let tied = (pos > 0 && time(ids[pos - 1]) == time(i))
                || ids.get(pos + 1).is_some_and(|&j| time(j) == time(i));
            let current = if tied || frames == 0 || time(i) <= 0 {
                None
            } else {
                players
            };
            if current.is_none()
                || current != last_pair
                || known.zip(mode).is_some_and(|(x, y)| x != y)
                || !adjacent(time(ids[pos - 1]), time(i), frames)
            {
                emit(&ids[start..pos]);
                start = pos;
                known = None;
            }
            known = mode.or(known);
            last_pair = current;
        }
        emit(&ids[start..]);
    }

    fn push(&mut self, entries: &[Entry], games: &[usize], owner: Option<u64>) {
        if games.len() < 2 {
            return;
        }
        let mut group = Set {
            games: games.to_vec(),
            hill: owner.map(|owner| Hill {
                survivor: is_survivor(entries[games[0]].match_data.as_ref().and_then(|d| d.mode())),
                owner,
                rivals: Vec::new(),
            }),
            ..Set::default()
        };
        let p1 = &entries[games[0]].meta.players[0].steam_id;
        let mut rivals = std::collections::HashMap::<u64, usize>::new();
        for (position, &i) in games.iter().enumerate() {
            self.membership[i] = Some(self.groups.len());
            let e = &entries[i];
            let outcome = e.match_data.as_ref().map_or(0, |m| m.outcome());
            let swap = if let Some(hill) = &mut group.hill {
                let ids = e.meta.players.each_ref().map(|p| {
                    p.steam_id
                        .as_deref()
                        .and_then(|id| id.parse::<u64>().ok())
                        .unwrap_or_default()
                });
                let me = usize::from(ids[0] != hill.owner);
                let id = ids[1 - me];
                let idx = *rivals.entry(id).or_insert_with(|| {
                    hill.rivals.push(Rival {
                        id,
                        latest: i,
                        played: 0,
                        wins: [0; 2],
                        last_position: position,
                    });
                    hill.rivals.len() - 1
                });
                let r = &mut hill.rivals[idx];
                r.played += 1;
                r.latest = i;
                r.last_position = position;
                if matches!(outcome, 1 | 2) {
                    r.wins[(usize::from(outcome) - 1) ^ me] += 1;
                }
                me
            } else {
                usize::from(&e.meta.players[0].steam_id != p1)
            };
            if matches!(outcome, 0 | 4) {
                group.missing += 1;
            }
            for side in 0..2 {
                let owner = side ^ swap;
                let win = usize::from(usize::from(outcome) == side + 1);
                group.wins[owner] += win;
                let script = names::side(&e.meta.info, side).map_or("", |(f, _)| f.script);
                let stats = &mut group.fighters[owner];
                if let Some(stat) = stats.iter_mut().find(|f| f.script == script) {
                    stat.played += 1;
                    stat.wins += win;
                } else {
                    stats.push(Fighter {
                        script,
                        played: 1,
                        wins: win,
                    });
                }
            }
            group
                .scores
                .push((group.missing == 0).then_some(group.wins));
        }
        for stats in &mut group.fighters {
            stats.sort_by_key(|f| std::cmp::Reverse(f.played));
        }
        if let Some(hill) = &mut group.hill {
            hill.rivals
                .sort_unstable_by_key(|r| std::cmp::Reverse((r.played, r.last_position)));
        }
        self.groups.push(group);
    }

    pub fn get(&self, i: usize) -> Option<&Set> {
        self.groups.get((*self.membership.get(i)?)?)
    }

    pub fn same(&self, i: usize, j: usize) -> bool {
        i == j
            || self
                .membership
                .get(i)
                .is_some_and(|g| g.is_some() && self.membership.get(j) == Some(g))
    }

    pub fn project(&self, selected: Vec<usize>, filtered: bool, grouped: bool) -> Results {
        let mut out = Results {
            filtered,
            count: selected.len(),
            hits: vec![false; self.membership.len()],
            counts: vec![0; self.groups.len()],
            ..Results::default()
        };
        for i in selected {
            let Some(hit) = out.hits.get_mut(i) else {
                continue;
            };
            *hit = true;
            if let Some(g) = self.membership[i] {
                out.counts[g] += 1;
                if grouped && out.counts[g] > 1 {
                    continue;
                }
            }
            out.rows.push(i);
        }
        out
    }
}

impl Set {
    pub fn winner(&self) -> Option<usize> {
        (self.hill.is_none() && self.missing == 0 && self.wins[0] != self.wins[1])
            .then_some(usize::from(self.wins[1] > self.wins[0]))
    }
    pub fn badge(&self, english: bool) -> String {
        if let Some(side) = self.winner() {
            return format!("FT{}", self.wins[side]);
        }
        if let Some(hill) = &self.hill {
            if hill.survivor {
                return if english { "SURV" } else { "ПГ" }.into();
            }
            return if english { "KOTH" } else { "ЦГ" }.into();
        }
        if self.missing == 0 {
            return if english { "Set" } else { "Сет" }.into();
        }
        let count = self.match_count(english);
        if english {
            format!("Set ({count})")
        } else {
            format!("Сет ({count})")
        }
    }

    pub fn match_count(&self, english: bool) -> String {
        let n = self.games.len();
        if english {
            return format!("{n} matches");
        }
        let unit = match (n % 100, n % 10) {
            (11..=14, _) => "матчей",
            (_, 1) => "матч",
            (_, 2..=4) => "матча",
            _ => "матчей",
        };
        format!("{n} {unit}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{MatchOrigin, Recording, search::SearchIndex};
    use mkx_record::{Meta, Player, match_data::MatchData};
    const A: &str = "76561198000000001";
    const B: &str = "76561198000000002";
    const C: &str = "76561198000000003";

    fn game(i: i64, outcome: u8) -> Entry {
        let mut meta = Meta {
            saved_unix: 1_735_689_500 + i * 120,
            players: [A, B].map(|s| Player {
                steam_id: Some(s.into()),
                name: Some(s.into()),
            }),
            ..Default::default()
        };
        meta.info.frames = 3600;
        meta.info.fighters = vec!["cagejr_o".into(), "kano_c".into()];
        Entry {
            meta,
            game_len: 0,
            recording: Recording::Available(format!("{i}.mkxr").into()),
            match_id: Some(i),
            origin: MatchOrigin::Observed,
            hill_side: None,
            duplicates: vec![],
            aliases: vec![],
            match_data: Some(
                MatchData::parse(&[1, 2, 0, 0, outcome, 0, 1, 0, 255, 255, 0, 0]).unwrap(),
            ),
        }
    }

    #[test]
    fn profile_uses_original_groups_across_imports_filters_and_incomplete_snapshots() {
        let entries = [game(3, 2), game(2, 1), game(1, 1)];
        let groups = [vec![1, 3]];
        let sets = Sets::from_groups(&entries, &groups);
        assert!(sets.get(1).is_none());
        let g = sets.get(0).unwrap();
        assert_eq!(g.games, [2, 0]);
        assert_eq!(g.wins, [1, 1]);
        let r = sets.project(vec![0], true, true);
        assert_eq!(r.found(&sets, 2), 1);
        assert_eq!(r.rows, [0]);
        assert!(Sets::from_groups(&entries[1..], &groups).groups.is_empty());
        let incomplete = Sets::build(&[game(2, 4), game(1, 1)]);
        let g = incomplete.get(0).unwrap();
        assert_eq!(g.winner(), None);
        assert_eq!(g.scores, [Some([1, 0]), None]);
    }

    fn hill(i: i64, opponent: &str, flip: bool, result: u8) -> Entry {
        let mut e = game(i, 1);
        e.hill_side = Some(u8::from(flip));
        e.meta.players[1].steam_id = Some(opponent.into());
        if flip {
            e.meta.players.swap(0, 1);
        }
        let mut bytes = vec![1, 2, 1, KOTH.len() as u8, result, 0, 1, 0, 255, 255, 0, 0];
        bytes.extend_from_slice(KOTH.as_bytes());
        e.match_data = Some(MatchData::parse(&bytes).unwrap());
        e
    }

    #[test]
    fn hill_keeps_the_last_two_players_in_the_same_room() {
        let mut rows: Vec<_> = (0..28)
            .map(|i| {
                hill(
                    i,
                    if i < 17 && i % 2 == 0 { B } else { C },
                    i % 2 != 0,
                    if i == 3 { 0 } else { 1 },
                )
            })
            .collect();
        rows.reverse();
        let sets = Sets::for_viewer(&rows, A);
        let s = sets.get(0).unwrap();
        assert_eq!(s.games.len(), 28);
        assert_eq!(s.wins, [14, 13]);
        assert_eq!(s.missing, 1);
        assert_eq!(s.winner(), None);
        assert_eq!(s.badge(false), "ЦГ");
        assert_eq!(s.badge(true), "KOTH");
        assert_eq!(s.match_count(false), "28 матчей");
        let rivals = &s.hill.as_ref().unwrap().rivals;
        assert_eq!(rivals.len(), 2);
        assert_eq!(rivals[0].played, 19);
        assert_eq!(rivals[0].wins, [5, 13]);
        let r = sets.project(vec![1, 12, 22], true, true);
        assert_eq!(r.rows.len(), 1);
        assert_eq!(r.found(&sets, 0), 3);
        assert_eq!(sets.project(vec![1, 12, 22], true, false).rows.len(), 3);
        assert!(Sets::build(&rows).get(0).is_none());
    }

    #[test]
    fn hill_checks_time_owner_and_mode_before_filtering() {
        let mut a = hill(0, B, false, 1);
        let mut b = hill(1, C, true, 2);
        b.meta.saved_unix = a.meta.saved_unix + 60 + 899;
        assert!(Sets::for_viewer(&[b.clone(), a.clone()], A).same(0, 1));
        b.meta.saved_unix += 1;
        assert!(!Sets::for_viewer(&[b, a.clone()], A).same(0, 1));
        let long: Vec<_> = (0..135).map(|i| hill(i, C, true, 2)).collect();
        assert_eq!(Sets::for_viewer(&long, A).get(0).unwrap().games.len(), 135);
        a.meta.players[0].steam_id = Some(C.into());
        assert!(!Sets::for_viewer(&[a, hill(1, B, true, 1)], A).same(0, 1));
        assert!(!Sets::for_viewer(&[hill(0, B, false, 1), game(1, 1)], A).same(0, 1));
    }

    #[test]
    fn private_hill_matches_use_both_filters_and_keep_the_room_boundary() {
        let private = |i, other, swap| {
            let mut item = hill(i, other, swap, 2);
            let mut rounds = mkx_record::match_data::LiveRounds::default();
            rounds.observe(1, 2, [0, 1], false);
            rounds.observe(2, 2, [0, 2], true);
            item.match_data = rounds.finish(Some(true), Some(PRIVATE_KOTH));
            item
        };
        let rows = [
            private(3, C, true),
            private(2, B, false),
            hill(1, B, false, 1),
            hill(0, B, false, 2),
        ];
        let sets = Sets::for_viewer(&rows, A);
        assert_eq!(sets.get(0).unwrap().wins, [1, 1]);
        assert!(sets.get(0).unwrap().hill.is_some());
        assert!(!sets.same(1, 2));
        assert!(sets.same(2, 3));
        let search = SearchIndex::build(&rows).unwrap();
        let query = |kind| {
            search
                .select(&Filters {
                    kind,
                    ..Default::default()
                })
                .unwrap()
        };
        assert_eq!(query(1), [0, 1, 2, 3]);
        assert_eq!(query(2), [0, 1, 2, 3]);
        assert_eq!(query(4), [0, 1]);
        assert!(query(3).is_empty());
    }

    #[test]
    fn survivor_groups_only_its_own_mode_and_counts_confirmed_matches() {
        use mkx_record::match_data::{LiveRounds, PRIVATE_SURVIVOR, SURVIVOR};
        let battle = |i, mode, opponent, flip, finished| {
            let mut item = hill(i, opponent, flip, 1);
            let mut rounds = LiveRounds::default();
            rounds.observe(1, 1, [1, 0], finished);
            item.match_data = rounds.finish(Some(true), Some(mode));
            item
        };
        let rows = [
            battle(5, PRIVATE_SURVIVOR, B, true, true),
            battle(4, PRIVATE_SURVIVOR, C, false, false),
            battle(3, PRIVATE_SURVIVOR, B, false, true),
            battle(2, SURVIVOR, B, false, true),
            battle(1, SURVIVOR, B, false, true),
            hill(0, B, false, 1),
        ];
        let sets = Sets::for_viewer(&rows, A);
        let room = sets.get(0).unwrap();
        assert_eq!(room.games, [2, 1, 0]);
        assert_eq!(room.wins, [1, 1]);
        assert_eq!(room.missing, 1);
        assert_eq!(room.badge(false), "ПГ");
        assert_eq!(sets.get(3).unwrap().badge(true), "SURV");
        assert!(!sets.same(2, 3));
        assert!(!sets.same(4, 5));
        let search = SearchIndex::build(&rows).unwrap();
        let find = |kind| {
            search
                .select(&Filters {
                    kind,
                    ..Default::default()
                })
                .unwrap()
        };
        assert_eq!(find(7), [0, 1, 2, 3, 4]);
        assert_eq!(find(4), [0, 1, 2]);
        assert_eq!(find(2), [5]);
        assert_eq!(find(1), [0, 1, 2, 3, 4, 5]);
    }

    #[test]
    fn legacy_hill_files_still_follow_the_selected_participant() {
        let mut rows = [hill(1, B, true, 2), hill(0, B, false, 1)];
        rows[0].origin = MatchOrigin::Imported;
        rows[1].origin = MatchOrigin::File;
        for row in &mut rows {
            row.hill_side = None;
        }
        assert_eq!(Sets::for_viewer(&rows, A).get(0).unwrap().wins, [2, 0]);
        assert_eq!(Sets::for_viewer(&rows, B).get(0).unwrap().wins, [0, 2]);
        assert!(!Sets::for_viewer(&rows, C).same(0, 1));
        assert!(!Sets::build(&rows).same(0, 1));
        rows[1].origin = MatchOrigin::Observed;
        assert!(!Sets::for_viewer(&rows, A).same(0, 1));
    }

    #[test]
    fn exact_breaks_and_bad_timestamps() {
        let a = game(0, 1);
        for (gap, expected) in [
            (-1, false),
            (0, true),
            (53940, true),
            (53999, true),
            (54000, false),
            (54060, false),
            (86400 * 60, false),
        ] {
            let mut b = game(1, 2);
            b.meta.saved_unix = a.meta.saved_unix + 1800 + gap / 60;
            b.meta.info.frames = (108_000 - gap % 60) as u32;
            assert_eq!(
                Sets::build(&[b, a.clone()]).get(0).is_some(),
                expected,
                "{gap}"
            );
        }
        let mut b = game(1, 2);
        for stamp in [0, -1, a.meta.saved_unix, i64::MAX] {
            b.meta.saved_unix = stamp;
            assert!(Sets::build(&[a.clone(), b.clone()]).groups.is_empty());
        }
        for f in [0, u32::MAX] {
            b = game(1, 1);
            b.meta.info.frames = f;
            assert!(Sets::build(&[a.clone(), b.clone()]).groups.is_empty());
        }
        assert!(
            Sets::build(&[a, game(1, 1), game(1, 2), game(2, 2)])
                .groups
                .is_empty()
        );
    }
    #[test]
    fn changing_sides_across_midnight_and_missing_results() {
        let mut v: Vec<_> = (0..199).map(|i| game(i, 1)).collect();
        for e in v.iter_mut().skip(1).step_by(2) {
            e.meta.players.swap(0, 1);
            e.meta.players[1].name = Some("Renamed".into());
            e.meta.info.fighters.swap(0, 1);
        }
        for (len, wins) in [(9, 5), (19, 10), (39, 20), (199, 100)] {
            let sets = Sets::build(&v[..len]);
            let set = sets.get(1).unwrap();
            assert_eq!(set.wins, [wins, wins - 1]);
            assert_eq!(set.badge(false), format!("FT{wins}"));
            assert_eq!(set.fighters[0][0].played, len);
            assert_eq!(set.fighters[1][0].wins, wins - 1);
        }
        assert_eq!(Sets::build(&v[..8]).get(0).unwrap().badge(false), "Сет");
        v[2].match_data = None;
        let s = Sets::build(&v[..7]);
        let g = s.get(0).unwrap();
        assert_eq!(g.badge(false), "Сет (7 матчей)");
        assert_eq!(g.scores[1], Some([1, 1]));
        assert!(g.scores[2..].iter().all(Option::is_none));
        assert_eq!(g.winner(), None);
        assert_eq!(g.wins, [3, 3]);
        assert_eq!(
            Sets::build(&[game(0, 3), game(1, 4)]).get(0).unwrap().wins,
            [0, 0]
        );
    }

    #[test]
    fn missing_mode_does_not_hide_known_changes_or_offline_play() {
        let mode = |i, m: &str| {
            let mut e = game(i, 1);
            let mut bytes = vec![1, 2, 1, m.len() as u8, 1, 0, 1, 0, 255, 255, 0, 0];
            bytes.extend_from_slice(m.as_bytes());
            e.match_data = Some(MatchData::parse(&bytes).unwrap());
            e
        };
        let mut v = [
            mode(0, "GM_PLAYER_MATCH_ON_KOTH"),
            game(1, 1),
            mode(2, "GM_PRIVATE_MATCH_ON_1V1"),
            game(3, 2),
        ];
        v[1].match_data = None;
        let s = Sets::build(&v);
        assert!(!s.same(0, 1) && s.same(1, 2) && s.same(2, 3));
        v[1].match_data =
            Some(MatchData::parse(&[1, 1, 0, 0, 1, 0, 1, 0, 255, 255, 0, 0]).unwrap());
        assert!(Sets::build(&v).get(0).is_none());
        for id in [None, Some("0"), Some(A), Some(C)] {
            v[1] = game(1, 1);
            v[1].meta.players[1].steam_id = id.map(str::to_owned);
            assert!(Sets::build(&v).get(0).is_none());
        }
    }

    #[test]
    fn projections_preserve_search_and_hidden_boundaries() {
        let mut v: Vec<_> = (0..9).map(|i| game(i, 1)).collect();
        for i in [1, 3] {
            v[i].meta.favorite = true;
            v[i].meta.info.fighters[0] = "kitana_a".into();
        }
        v[0].aliases.push((A.into(), "Former".into()));
        let index = SearchIndex::build(&v).unwrap();
        let sets = Sets::build(&v);
        for player in ["", A, "Former", "absent"] {
            for fighter in ["", "Kitana", "Китана", "Kano"] {
                for outcome in 0..=5 {
                    for favorites in [false, true] {
                        let f = Filters {
                            player,
                            fighter,
                            outcome,
                            favorites,
                            viewer: A,
                            ..Default::default()
                        };
                        let hits = index.select(&f).unwrap();
                        for reversed in [false, true] {
                            let mut ids = hits.clone();
                            if reversed {
                                ids.reverse();
                            }
                            assert_eq!(sets.project(ids.clone(), f.active(), false).rows, ids);
                            let r = sets.project(ids.clone(), f.active(), true);
                            assert_eq!(r.rows, ids.iter().copied().take(1).collect::<Vec<_>>());
                            assert_eq!(r.found(&sets, 0), ids.len());
                            assert_eq!(r.count, ids.len());
                        }
                    }
                }
            }
        }
        let f = Filters {
            favorites: true,
            ..Default::default()
        };
        assert_eq!(index.select(&f).unwrap(), [1, 3]);
        v[2].meta.players[1].steam_id = Some(C.into());
        let sets = Sets::build(&v);
        assert_eq!(
            sets.project(index.select(&f).unwrap(), true, true).rows,
            [1, 3]
        );
    }
    #[test]
    fn losing_the_deciding_file_keeps_ft10() {
        let mut v: Vec<_> = (0..19).map(|i| game(i, 1 + (i % 2) as u8)).collect();
        let old = v[18].recording.clone();
        for recording in [Recording::Missing, old] {
            v[18].recording = recording;
            let sets = Sets::build(&v);
            let search = SearchIndex::build(&v).unwrap();
            let ids = search
                .select(&Filters {
                    recorded: true,
                    ..Default::default()
                })
                .unwrap();
            let shown = sets.project(ids, true, true);
            assert_eq!(shown.rows, [0]);
            assert_eq!(
                shown.found(&sets, 0),
                18 + usize::from(v[18].path().is_some())
            );
            assert_eq!(sets.get(0).unwrap().badge(false), "FT10");
        }
    }
}

#[cfg(test)]
#[test]
#[ignore = "requires MKX_ARCHIVE_DIR with real recordings"]
#[allow(clippy::print_stderr)]
fn sets_corpus() {
    use std::{path::PathBuf, time::Instant};
    let entries = crate::scan(&PathBuf::from(std::env::var_os("MKX_ARCHIVE_DIR").unwrap()));
    assert!(!entries.is_empty());
    let now = Instant::now();
    let sets = Sets::build(&entries);
    let elapsed = now.elapsed();
    let total = entries.len();
    let r = sets.project((0..total).collect(), false, true);
    let sizes: Vec<_> = sets.groups.iter().map(|g| g.games.len()).collect();
    eprintln!(
        "{total} matches, groups {sizes:?}, build {elapsed:?}, {} rows",
        r.rows.len()
    );
    assert_eq!(
        total,
        r.rows
            .iter()
            .map(|&i| sets.get(i).map_or(1, |g| g.games.len()))
            .sum::<usize>()
    );
}
