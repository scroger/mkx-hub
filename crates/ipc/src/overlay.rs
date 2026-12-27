//! Page-based requests. No archive paths, notes or raw game data on this channel.
use super::{HudKeys, OverlaySettings, PauseKeys, SpeedKeys};
use serde::{Deserialize, Serialize};

/// Session-local visual identity only. Never used to authorize a file operation.
pub fn file_key(path: &std::path::Path) -> u64 {
    use std::hash::{DefaultHasher, Hash, Hasher};
    let mut h = DefaultHasher::new();
    path.hash(&mut h);
    h.finish().max(1)
}

pub const PAGE: usize = 18;
pub const HINTS: usize = 5;

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Query {
    #[serde(default)]
    pub preview_sets: bool,
    #[serde(default)]
    pub preview_home: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub recent: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub segment: Option<(u64, u8)>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub against: Option<i64>,
    pub picks: [u8; 2],
    #[serde(skip_serializing_if = "Option::is_none")]
    pub duel: Option<crate::profile::DuelQuery>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub roster: Option<crate::profile::RosterQuery>,
    pub player: String,
    pub fighter: String,
    pub fighter_key: String,
    pub from: String,
    pub until: String,
    pub favorites: bool,
    pub recorded: bool,
    pub outcome: i32,
    pub perspective: i32,
    pub oldest_first: bool,
    pub offset: usize,
    pub hints: HintKind,
    #[serde(default)]
    pub hint_offset: usize,
    #[serde(default)]
    pub kind: i32,
    #[serde(default)]
    pub hill_player: String,
    #[serde(default)]
    pub hill_fighter: String,
    pub group: Option<u64>,
    pub all: bool,
    pub anchor: Option<u64>,
}

impl Query {
    /// Backfill the final page if the filtered result shrank while we were away.
    pub fn page_offset(&self, total: usize) -> usize {
        self.offset.min(total.saturating_sub(PAGE))
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum HintKind {
    #[default]
    None,
    Players,
    Fighters,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Action {
    #[default]
    Browse,
    Profile {
        generation: u64,
        step: i8,
    },
    Period {
        generation: u64,
        preset: u8,
        from: String,
        until: String,
    },
    Watch(u64),
    Restore(u64),
    Favorite {
        id: u64,
        value: bool,
    },
    Cancel {
        /// Keep the current profile projection on the acknowledgement. The
        /// overview has no roster or preview flags to infer this from.
        profile: bool,
    },
    Recording(u8),
    Smooth(bool),
    Group(bool),
    MineLeft(bool),
    Bind {
        hud: bool,
        action: i32,
        key: u8,
    },
    Shortcut(u8),
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Request {
    pub session: usize,
    pub serial: u64,
    pub query: Query,
    pub action: Action,
}

impl Request {
    /// Row actions from a home or matchup preview refresh that profile and its rows.
    pub fn expects_profile(&self) -> bool {
        let matches = self
            .query
            .duel
            .as_ref()
            .is_some_and(|d| d.field == 0 && d.matrix_page().is_none());
        match self.action {
            Action::Profile { .. } | Action::Period { .. } | Action::Cancel { profile: true } => {
                true
            }
            Action::MineLeft(_) => self.query.preview_home || self.query.preview_sets || matches,
            Action::Favorite { .. } | Action::Watch(_) | Action::Restore(_) => {
                self.query.preview_home || matches
            }
            _ => false,
        }
    }

    pub fn valid(&self) -> bool {
        if self.query.hint_offset > i32::MAX as usize {
            return false;
        }
        let q = &self.query;
        self.session != 0
            && self.serial != 0
            && q.player.len() <= 512
            && q.hill_player.len() <= 512
            && q.hill_fighter.len() <= 512
            && q.recent.is_none_or(|id| id > 0 && q.segment.is_none())
            && q.segment.is_none_or(|(g, k)| {
                g != 0 && (k < crate::profile::METRICS || k == crate::profile::SETS)
            })
            && q.against.is_none_or(|k| {
                k > 0
                    && q.segment.is_some_and(|(_, metric)| {
                        metric <= 2 || (30..crate::profile::METRICS).contains(&metric)
                    })
            })
            && (q.picks == [0; 2]
                || (q.segment.is_some_and(|(_, m)| m <= 2) && crate::profile::valid_picks(q.picks)))
            && (!q.preview_home
                || !q.preview_sets
                    && q.duel.is_none()
                    && q.roster.is_none()
                    && q.recent.is_none()
                    && q.segment.is_none()
                    && self.expects_profile())
            && (!q.preview_sets || q.duel.is_none() && q.roster.is_none() && self.expects_profile())
            && q.duel
                .as_ref()
                .is_none_or(|d| d.valid() && q.roster.is_none() && self.expects_profile())
            && q.roster.is_none_or(|r| r.valid() && self.expects_profile())
            && q.fighter.len() <= 512
            && q.fighter_key.len() <= 128
            && q.from.len() <= 10
            && q.until.len() <= 10
            && (0..=7).contains(&q.kind)
            && (0..=5).contains(&q.outcome)
            && (0..=3).contains(&q.perspective)
            && match self.action {
                Action::Period {
                    generation,
                    preset,
                    ref from,
                    ref until,
                } => {
                    generation != 0
                        && preset <= 6
                        && [from, until].iter().all(|d| {
                            d.len() <= 10 && d.bytes().all(|b| b.is_ascii_digit() || b == b'.')
                        })
                }
                Action::Profile { generation, step } => {
                    (-1..=(crate::profile::ACCOUNT_ROWS as i8 + 1)).contains(&step)
                        && (step == 0 || generation != 0)
                }
                Action::Recording(n) => n <= 2,
                Action::Shortcut(n) => n <= 9,
                Action::Bind { hud, action, key } => {
                    action == -1
                        || ((0..=if hud { 3 } else { 5 }).contains(&action)
                            && (1..=12).contains(&key))
                }
                _ => true,
            }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Player {
    pub nick: String,
    pub trait_name: String,
    pub extra: i32,
    pub grouped: bool,
    pub fighter: String,
    pub score: String,
    pub mine: bool,
    pub won: bool,
    pub portrait: i32,
    pub variation: i32,
}

pub const QUITALITY: &str = "Quitality";

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Row {
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub hill: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub quitality: bool,
    pub compact_date: String,
    pub playing: bool,
    pub queued: bool,
    pub missing: String,
    pub description: String,
    pub hint: String,
    pub badge: String,
    pub number: usize,
    pub running: String,
    pub found: bool,
    pub id: u64,
    pub favorite: bool,
    pub status: String,
    pub restorable: bool,
    pub date: String,
    pub players: [Player; 2],
    pub mode: String,
    pub arena: String,
    pub duration: String,
}

pub const HINT_LABEL_LIMIT: usize = 2048;
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Hint {
    /// Latest display name, independent of the alias list and exact selection key.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub latest: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub subtitle: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub info: String,
    pub label: String,
    pub key: String,
    pub portrait: i32,
    pub variation: i32,
}

impl Hint {
    pub(crate) fn valid(&self) -> bool {
        self.latest.len() <= 256
            && self.info.len() <= 128
            && self.subtitle.len() <= 300
            && self.label.len() <= HINT_LABEL_LIMIT
            && self.key.len() <= 128
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Standing {
    pub portrait: i32,
    pub name: String,
    pub wins: usize,
    pub played: usize,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct HillDetail {
    pub score: crate::profile::Score,
}
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Detail {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hill: Option<HillDetail>,
    pub header: Row,
    pub fighters: [Vec<Standing>; 2],
}

/// Only send the result. A playback error may contain a private path.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum PlaybackEnd {
    Cancelled,
    Failed,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Page {
    pub reduce_motion: bool,
    // Keep the original field name for older plugins. This option now
    // controls the home page exclusively.
    #[serde(default, rename = "living_color")]
    pub home_light: bool,
    pub playback_end: Option<PlaybackEnd>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub account_avatar: Option<i32>,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub account_label: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub profile: Option<Box<crate::profile::Profile>>,
    pub grouped: bool,
    #[serde(default)]
    pub mine_left: bool,
    pub matches_found: usize,
    pub detail: Option<Detail>,
    pub anchor: Option<usize>,
    pub session: usize,
    pub serial: u64,
    pub total: usize,
    pub offset: usize,
    pub rows: Vec<Row>,
    pub hints: Vec<Hint>,
    #[serde(default)]
    pub more_hints: bool,
    pub english: bool,
    pub recording: u8,
    pub hud_enabled: bool,
    pub speed: SpeedKeys,
    pub pause: PauseKeys,
    pub hud: HudKeys,
    pub overlay: OverlaySettings,
    pub waiting: bool,
    #[serde(default)]
    pub manual_return: bool,
    pub summary: Option<crate::profile::Score>,
    pub breakdown: String,
    pub error: String,
}

impl Page {
    pub fn matches(&self, request: &Request) -> bool {
        self.session == request.session
            && self.account_label.len() <= 512
            && self.error.len() <= 512
            && !(self.waiting && self.playback_end.is_some())
            && self.serial == request.serial
            && self.profile.is_some() == request.expects_profile()
            && self
                .profile
                .as_deref()
                .is_none_or(crate::profile::Profile::valid)
            && self.detail.as_ref().is_none_or(|d| {
                d.fighters.iter().all(|v| v.len() <= 64)
                    && d.hill.as_ref().is_none_or(|h| h.score.valid())
            })
            && self.anchor.is_none_or(|n| n < self.total)
            && self
                .summary
                .as_ref()
                .is_none_or(crate::profile::Score::valid)
            && self.breakdown.len() <= 256
            && self.rows.len()
                <= if self.profile.is_some() {
                    crate::profile::PREVIEW
                } else {
                    PAGE
                }
            && self.hints.len() <= HINTS
            && self.hints.iter().all(Hint::valid)
            && self.offset <= self.total
            && self.rows.len() <= self.total - self.offset
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Command, Event, from_line, to_line};

    #[test]
    fn optional_quitality_marker_keeps_existing_rows_compatible() {
        let mut row = serde_json::to_value(Row::default()).unwrap();
        assert!(row.get("quitality").is_none());
        assert!(
            !serde_json::from_value::<Row>(row.clone())
                .unwrap()
                .quitality
        );
        row["quitality"] = true.into();
        let marker = serde_json::from_value::<Row>(row.clone()).unwrap();
        assert!(marker.quitality);
        assert_eq!(serde_json::to_value(marker).unwrap(), row);
    }

    #[test]
    fn home_light_uses_the_existing_wire_field() {
        let mut json = serde_json::to_value(Page {
            home_light: true,
            ..Default::default()
        })
        .unwrap();
        assert_eq!(json["living_color"], true);
        assert!(json.get("home_light").is_none());
        assert!(
            serde_json::from_value::<Page>(json.clone())
                .unwrap()
                .home_light
        );
        json.as_object_mut().unwrap().remove("living_color");
        assert!(!serde_json::from_value::<Page>(json).unwrap().home_light);
    }

    #[test]
    fn shrinking_results_keep_a_full_last_page() {
        let q = Query {
            offset: 75,
            ..Default::default()
        };
        for total in [0, 1, 8, 17, 18, 19, 76, 80, 93, 120] {
            let start = q.page_offset(total);
            assert_eq!(start, 75.min(total.saturating_sub(PAGE)));
            assert!(start <= total.saturating_sub(8));
            assert!(start + PAGE >= 80.min(total.saturating_sub(8)) + total.min(8));
        }
    }

    #[test]
    fn roster_queries_are_bounded_and_do_not_leak_into_browse() {
        use crate::profile::{METRICS, RosterAction, RosterPage, RosterQuery, RosterRow};
        let q = RosterQuery {
            expanded: Some(30),
            ..Default::default()
        };
        let mut req = Request {
            session: 1,
            serial: 1,
            ..Default::default()
        };
        req.query.roster = Some(q);
        assert!(!req.valid());
        req.action = Action::Profile {
            generation: 0,
            step: 0,
        };
        assert!(req.valid());
        for bad in [
            RosterQuery { source: 1, ..q },
            RosterQuery { column: 4, ..q },
            RosterQuery {
                expanded: Some(METRICS),
                ..q
            },
            RosterQuery {
                expanded: Some(31),
                ..q
            },
            RosterQuery {
                offset: usize::MAX,
                ..q
            },
        ] {
            req.query.roster = Some(bad);
            assert!(!req.valid());
        }
        let mut page = RosterPage {
            query: q,
            rows: [30, 31, 32, 33, 35]
                .map(|key| RosterRow {
                    key,
                    ..Default::default()
                })
                .to_vec(),
            total: 9,
            ..Default::default()
        };
        let next = page.next_query(RosterAction::Scroll(true));
        assert_eq!((next.offset, next.expanded), (1, Some(30)));
        let sort = page.next_query(RosterAction::Sort(0));
        assert!(sort.ascending && sort.expanded.is_none());
        let mut profile = crate::profile::Profile {
            roster: Some(Box::new(page.clone())),
            ..Default::default()
        };
        assert!(profile.valid());
        page.rows.push(RosterRow {
            key: 40,
            ..Default::default()
        });
        profile.roster = Some(Box::new(page.clone()));
        assert!(profile.valid());
        page.rows.push(RosterRow {
            key: 45,
            ..Default::default()
        });
        profile.roster = Some(Box::new(page));
        assert!(!profile.valid());
    }

    #[test]
    fn matrix_pages_validate_dimensions_and_restore_the_previous_filters() {
        use crate::profile::{Axis, Cell, DuelPage, DuelQuery, MatrixPage, Profile};
        let origin = DuelQuery {
            picks: [31, 37],
            against: Some(12),
            outcome: 2,
            ..Default::default()
        };
        let mut d = DuelPage {
            query: origin.clone(),
            ..Default::default()
        };
        d.query = d.changed(40).unwrap();
        let axis = |i: usize| Axis {
            key: 30 + 5 * i as u8,
            ..Default::default()
        };
        let mut count = 0;
        for page in 0..5 {
            let end = (7 * page + 7).min(33);
            let len = 33 * (end - 7 * page);
            d.matrix = Some(Box::new(MatrixPage {
                rows: (0..33).map(axis).collect(),
                columns: (7 * page..end).map(axis).collect(),
                total: 33,
                cells: vec![
                    Cell {
                        wins: 1,
                        tenths: 1000,
                        tone: 1,
                        ..Default::default()
                    };
                    len
                ],
            }));
            assert!(
                Profile {
                    duel: Some(Box::new(d.clone())),
                    ..Default::default()
                }
                .valid()
            );
            for r in 0..33 {
                for j in 0..end - 7 * page {
                    let drill = d.select_pair(r, j).unwrap();
                    assert_eq!(drill.picks, [axis(r).key, axis(7 * page + j).key]);
                    let detail = DuelPage {
                        query: drill,
                        ..Default::default()
                    };
                    assert_eq!(detail.changed(43).unwrap(), d.query);
                    count += 1;
                }
            }
            if page < 4 {
                d.query = d.changed(42).unwrap();
            }
        }
        assert_eq!(count, 1089);
        assert_eq!(d.changed(43).unwrap(), origin);
        assert!(d.changed(42).is_none());
        assert!(d.select_pair(32, 5).is_none());
        d.matrix.as_mut().unwrap().cells[0] = Cell::default();
        assert!(d.select_pair(0, 0).is_none());
        d.matrix.as_mut().unwrap().cells.pop();
        assert!(
            !Profile {
                duel: Some(Box::new(d)),
                ..Default::default()
            }
            .valid()
        );
    }

    #[test]
    fn matchup_queries_validate_each_pick_and_keep_paging_separate() {
        use crate::profile::{DuelPage, DuelQuery, RosterRow};
        let mut req = Request {
            session: 1,
            serial: 1,
            ..Default::default()
        };
        req.query.picks = [32, 36];
        assert!(!req.valid());
        req.query.segment = Some((1, 1));
        assert!(req.valid());
        req.query.picks = [29, 36];
        assert!(!req.valid());
        req.query.picks = [30, 255];
        assert!(!req.valid());
        let d = DuelPage {
            query: DuelQuery {
                field: 2,
                picks: [31, 0],
                search: "ca".into(),
                ..Default::default()
            },
            choices: vec![
                RosterRow {
                    key: 36,
                    ..Default::default()
                };
                5
            ],
            total: 6,
            ..Default::default()
        };
        let next = d.changed(13).unwrap();
        assert_eq!((next.offset, next.search.as_str()), (5, "ca"));
        assert_eq!(
            d.changed(22).unwrap(),
            DuelQuery {
                picks: [31, 36],
                ..Default::default()
            }
        );
        assert!(d.changed(30).is_none());
        assert_eq!(d.changed(11).unwrap().field, 0);
    }

    #[test]
    fn sixth_opponent_keeps_its_identity_across_pages_and_drilldown() {
        use crate::profile::{
            OPPONENTS, RIVAL_ROW, RosterAction, RosterPage, RosterQuery, RosterRow,
        };
        let list = RosterPage {
            query: RosterQuery {
                source: OPPONENTS,
                ..Default::default()
            },
            total: 7,
            rows: (0..6)
                .map(|i| RosterRow {
                    key: RIVAL_ROW + i,
                    opponent: Some(i64::from(i) + 1),
                    ..Default::default()
                })
                .collect(),
            ..Default::default()
        };
        let next = list.next_query(RosterAction::Scroll(true));
        assert_eq!(next.offset, 1);
        let row = list.next_query(RosterAction::Compare(5));
        assert_eq!(row.against, Some(6));
        assert_eq!(row.opponent_list(), list.query);
        assert_eq!(row.page_size(), 5);
        assert_eq!(list.next_query(RosterAction::Compare(6)), list.query);
        let page = crate::profile::Profile {
            roster: Some(Box::new(list)),
            ..Default::default()
        };
        assert!(page.valid());
    }

    #[test]
    fn opponent_handles_require_a_valid_row_and_restore_list_sort() {
        use crate::profile::{
            OPPONENTS, RIVAL_ROW, RosterAction, RosterPage, RosterQuery, RosterRow,
        };
        let list = RosterPage {
            query: RosterQuery {
                source: OPPONENTS,
                offset: 15,
                column: 3,
                ascending: true,
                ..Default::default()
            },
            total: 16,
            rows: vec![RosterRow {
                key: RIVAL_ROW,
                opponent: Some(73),
                ..Default::default()
            }],
            ..Default::default()
        };
        let duel = list.next_query(RosterAction::Compare(0));
        assert_eq!(duel.against, Some(73));
        assert_eq!(duel.opponent_list(), list.query);
        assert_eq!(list.next_query(RosterAction::Compare(1)), list.query);
        let mut p = crate::profile::Profile {
            roster: Some(Box::new(list)),
            ..Default::default()
        };
        assert!(p.valid());
        p.roster.as_mut().unwrap().rows[0].opponent = Some(-2);
        assert!(!p.valid());
        let mut req = Request {
            session: 1,
            serial: 1,
            ..Default::default()
        };
        req.query.against = Some(73);
        assert!(!req.valid());
        req.query.segment = Some((21, 30));
        assert!(req.valid());
        req.query.against = Some(0);
        assert!(!req.valid());
    }

    #[test]
    fn trend_request_and_response_limits() {
        let mut req = Request {
            session: 1,
            serial: 1,
            ..Default::default()
        };
        req.query.segment = Some((1, 29));
        assert!(req.valid());
        req.query.recent = Some(1);
        assert!(!req.valid());
        req.query.recent = None;
        req.query.segment = Some((1, crate::profile::SETS));
        assert!(req.valid());
        req.query.against = Some(10);
        assert!(!req.valid());
        req.query.against = None;
        req.query.picks = [30, 0];
        assert!(!req.valid());
        req.query.picks = [0; 2];
        req.query.segment = Some((1, crate::profile::METRICS));
        assert!(!req.valid());
        req.query.segment = None;
        req.action = Action::Period {
            generation: 4,
            preset: 6,
            from: "01.03.2024".into(),
            until: "30.03.2024".into(),
        };
        let mut p = Page {
            session: 1,
            serial: 1,
            profile: Some(Box::default()),
            ..Default::default()
        };
        p.profile
            .as_mut()
            .unwrap()
            .trend
            .points
            .resize(10, Default::default());
        assert!(req.valid() && p.matches(&req));
        p.profile.as_mut().unwrap().trend.points[0][1].height = 1001;
        assert!(!p.matches(&req));
        p.profile
            .as_mut()
            .unwrap()
            .trend
            .points
            .push(Default::default());
        p.profile.as_mut().unwrap().trend.points[0][1].height = 999;
        assert!(!p.matches(&req));
        if let Action::Period { ref mut from, .. } = req.action {
            from.push('1');
        }
        assert!(!req.valid());
    }

    #[test]
    fn home_actions_return_only_the_ten_latest_matches() {
        let mut req = Request {
            session: 1,
            serial: 2,
            query: Query {
                preview_home: true,
                ..Default::default()
            },
            ..Default::default()
        };
        let mut page = Page {
            session: 1,
            serial: 2,
            total: 11,
            rows: vec![Row::default(); 10],
            profile: Some(Box::default()),
            ..Default::default()
        };
        for action in [
            Action::Profile {
                generation: 0,
                step: 0,
            },
            Action::Favorite { id: 1, value: true },
            Action::Watch(1),
            Action::Restore(1),
        ] {
            req.action = action;
            assert!(req.valid() && page.matches(&req));
            req.query.preview_sets = true;
            assert!(!req.valid());
            req.query.preview_sets = false;
        }
        page.rows.push(Row::default());
        assert!(!page.matches(&req));
    }

    #[test]
    fn matchup_actions_refresh_only_the_bounded_profile_preview() {
        let mut req = Request {
            session: 1,
            serial: 2,
            query: Query {
                duel: Some(Default::default()),
                ..Default::default()
            },
            ..Default::default()
        };
        let mut page = Page {
            session: 1,
            serial: 2,
            total: 10,
            rows: vec![Row::default(); 10],
            profile: Some(Box::default()),
            ..Default::default()
        };
        assert!(!req.valid());
        for action in [
            Action::Favorite { id: 1, value: true },
            Action::Watch(1),
            Action::Restore(1),
        ] {
            req.action = action;
            assert!(req.valid() && page.matches(&req));
            req.query.preview_sets = true;
            assert!(!req.valid());
            req.query.preview_sets = false;
        }
        req.action = Action::MineLeft(true);
        assert!(req.valid() && page.matches(&req));
        req.query.duel = None;
        req.query.preview_sets = true;
        assert!(req.valid() && page.matches(&req));
        req.query.preview_sets = false;
        req.query.duel = Some(Default::default());
        req.action = Action::Restore(1);
        page.rows.push(Row::default());
        page.total += 1;
        assert!(!page.matches(&req));
        req.query.duel = None;
        assert!(req.valid() && !page.matches(&req));
    }

    #[test]
    fn profile_is_a_separate_bounded_reply() {
        let mut req = Request {
            session: 11,
            serial: 12,
            ..Default::default()
        };
        let mut page = Page {
            session: 11,
            serial: 12,
            ..Default::default()
        };
        req.action = Action::Profile {
            generation: 1,
            step: 2,
        };
        assert!(req.valid());
        req.action = Action::Profile {
            generation: 1,
            step: crate::profile::ACCOUNT_ROWS as i8 + 2,
        };
        assert!(!req.valid());
        req.action = Action::Profile {
            generation: 0,
            step: 2,
        };
        assert!(!req.valid());
        req.action = Action::Profile {
            generation: 1,
            step: -1,
        };
        assert!(req.valid() && !page.matches(&req));
        page.profile = Some(Box::default());
        assert!(page.matches(&req));
        page.profile
            .as_mut()
            .unwrap()
            .top
            .resize(4, Default::default());
        assert!(!page.matches(&req));
        page.profile = Some(Box::default());
        page.profile.as_mut().unwrap().recent.resize(
            10,
            crate::profile::Recent {
                id: 5,
                ..Default::default()
            },
        );
        assert!(page.matches(&req));
        page.profile
            .as_mut()
            .unwrap()
            .recent
            .push(crate::profile::Recent {
                id: 7,
                ..Default::default()
            });
        assert!(!page.matches(&req));
        page.profile = Some(Box::default());
        page.profile.as_mut().unwrap().mkx[0].rate = "a".repeat(33);
        assert!(!page.matches(&req));
        page.profile = Some(Box::default());
        req.action = Action::Browse;
        assert!(!page.matches(&req));
    }

    #[test]
    fn only_the_current_bounded_page_is_accepted() {
        let mut req = Request {
            session: 2,
            serial: 4,
            ..Default::default()
        };
        let mut page = Page {
            session: 2,
            serial: 4,
            total: 1,
            rows: vec![Row::default()],
            ..Default::default()
        };
        assert!(req.valid() && page.matches(&req));
        page.summary = Some(crate::profile::Score {
            rate: "x".repeat(33),
            ..Default::default()
        });
        assert!(!page.matches(&req));
        page.summary.as_mut().unwrap().rate = "50.0%".into();
        page.error = "я".repeat(257);
        assert!(!page.matches(&req));
        page.error.clear();
        page.reduce_motion = true;
        page.playback_end = Some(PlaybackEnd::Cancelled);
        page.waiting = true;
        assert!(!page.matches(&req));
        page.waiting = false;
        assert!(page.matches(&req));
        let event = Event::Overlay {
            request: Box::new(req.clone()),
        };
        let cmd = Command::OverlayPage {
            page: Box::new(page.clone()),
        };
        assert_eq!(from_line::<Event>(&to_line(&event)).unwrap(), event);
        assert_eq!(from_line::<Command>(&to_line(&cmd)).unwrap(), cmd);
        page.offset = usize::MAX;
        assert!(!page.matches(&req));
        page.offset = 0;
        req.serial += 1;
        assert!(!page.matches(&req));
        req.serial -= 1;
        req.session += 1;
        assert!(!page.matches(&req));
        req.action = Action::Shortcut(10);
        assert!(!req.valid());
        req.action = Action::Bind {
            hud: true,
            action: 4,
            key: 7,
        };
        assert!(!req.valid());
    }
}
