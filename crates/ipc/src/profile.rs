//! A bounded display snapshot shared by the desktop and the overlay.
//! Only visible opponent labels may carry display IDs. Actions use local handles.
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Fighter {
    pub name: String,
    pub portrait: i32,
    pub variation: i32,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Score {
    pub played: String,
    pub wins: String,
    pub losses: String,
    pub rate: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Mode {
    pub name: String,
    pub score: Score,
    pub best: String,
    pub rank: String,
    pub updated: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Recent {
    pub id: i64,
    pub score: String,
    pub label: String,
    pub result: i8,
    pub date: String,
    pub opponent: String,
    pub mine: Fighter,
    pub theirs: Fighter,
    pub mode: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Metric {
    pub title: String,
    pub value: String,
    pub hint: String,
    pub enabled: bool,
    pub height: u16,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Trend {
    pub sets: Vec<Metric>,
    pub preset: u8,
    pub from: String,
    pub until: String,
    pub note: String,
    pub totals: Vec<Metric>,
    pub points: Vec<[Metric; 2]>,
}

pub const SETS: u8 = 241;

impl Trend {
    /// A single result has no direction. Ignore empty intervals even if the
    /// timeline itself has a full set of labels.
    pub fn can_plot(&self, column: usize) -> bool {
        self.points
            .iter()
            .filter(|p| p.get(column).is_some_and(|m| m.enabled))
            .nth(1)
            .is_some()
    }

    /// Totals, then alternating match counts and win rates for each interval.
    pub fn metric(&self, key: u8) -> Option<&Metric> {
        let i = usize::from(key);
        if key == SETS {
            self.sets.first()
        } else if i < 10 {
            self.totals.get(i)
        } else {
            self.points.get((i - 10) / 2)?.get(i % 2)
        }
    }
    fn valid(&self) -> bool {
        self.preset <= 6
            && self.from.len() <= 10
            && self.until.len() <= 10
            && self.note.len() <= 512
            && (self.totals.is_empty() || self.totals.len() == 10)
            && (self.sets.is_empty() || self.sets.len() == 6)
            && self.points.len() <= 10
            && self
                .totals
                .iter()
                .chain(&self.sets)
                .chain(self.points.iter().flatten())
                .all(|m| {
                    m.title.len() <= 80
                        && m.hint.len() <= 384
                        && m.value.len() <= 32
                        && m.height <= 1000
                })
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Insight {
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub opponent_id: String,
    pub title: String,
    pub name: String,
    pub portraits: [i32; 2],
    pub score: Score,
    pub rival: Option<i64>,
    pub picks: [u8; 2],
}

pub const PREVIEW: usize = 10;
pub const ACCOUNT_ROWS: usize = 5;

/// A choice is valid only for the profile generation that supplied it.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct AccountChoice {
    pub name: String,
    pub status: String,
    pub selected: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Profile {
    pub accounts: Vec<AccountChoice>,
    pub steam_active: bool,
    pub unavailable: bool,
    /// All-time local fighter keys. Zero opens the MKX online fighter table.
    pub featured: Vec<u8>,
    pub variations: Vec<String>,
    pub insights: Vec<Insight>,
    pub duel: Option<Box<DuelPage>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub roster: Option<Box<RosterPage>>,
    pub trend: Trend,
    pub generation: u64,
    pub loading: bool,
    pub message: String,
    pub name: String,
    pub status: String,
    pub playing: bool,
    pub other: bool,
    pub position: usize,
    pub count: usize,
    pub avatar: i32,
    pub top: Vec<Fighter>,
    pub recent: Vec<Recent>,
    pub local: Score,
    pub local_note: String,
    pub mkx: [Score; 3],
    pub mkx_note: String,
    pub modes: Vec<Mode>,
}

impl Score {
    /// Display a smaller denominator when draws or unknown results are included.
    /// Missing values stay missing. This does not change the stored rate.
    pub fn rate_base(&self) -> Option<u64> {
        let n = self
            .wins
            .parse::<u64>()
            .ok()?
            .checked_add(self.losses.parse().ok()?)?;
        (n > 0 && n < self.played.parse().ok()?).then_some(n)
    }

    pub fn rate_caption(&self, english: bool) -> Option<String> {
        let n = self.rate_base()?;
        Some(if english {
            format!("Win rate ({} of {n})", self.wins)
        } else {
            format!("% побед ({} из {n})", self.wins)
        })
    }

    pub fn short_rate_caption(&self, english: bool) -> Option<String> {
        let n = self.rate_base()?;
        let title = if self.wins.len() + n.to_string().len() > 5 {
            "%"
        } else if english {
            "Win %"
        } else {
            "% побед"
        };
        Some(format!("{title} ({}/{n})", self.wins))
    }

    pub(crate) fn valid(&self) -> bool {
        [&self.played, &self.wins, &self.losses, &self.rate]
            .iter()
            .all(|s| s.len() <= 32)
    }
}

impl Profile {
    pub(crate) fn valid(&self) -> bool {
        self.accounts.len() <= ACCOUNT_ROWS.min(self.count)
            && self
                .accounts
                .iter()
                .all(|a| a.name.len() <= 512 && a.status.len() <= 128)
            && self.accounts.iter().filter(|a| a.selected).count() <= 1
            && self.featured.len() <= self.top.len()
            && self
                .featured
                .iter()
                .all(|&key| key == 0 || (30..METRICS).contains(&key) && key.is_multiple_of(5))
            && self.duel.as_ref().is_none_or(|d| d.valid())
            && self.roster.as_ref().is_none_or(|r| r.valid())
            && self.trend.valid()
            && self.variations.len() <= 3
            && self.variations.iter().all(|s| s.len() <= 128)
            && self.insights.len() <= 4
            && self.insights.iter().all(|v| {
                v.title.len() <= 96
                    && v.name.len() <= 256
                    && valid_display_id(&v.opponent_id)
                    && v.score.valid()
                    && valid_picks(v.picks)
                    && v.rival.is_none_or(|id| id > 0)
            })
            && self.top.len() <= 3
            && self.recent.len() <= 10
            && self.recent.iter().all(|r| {
                r.id > 0
                    && (-1..=1).contains(&r.result)
                    && r.score.len() <= 16
                    && r.label.len() <= 512
                    && r.opponent.len() <= 256
                    && r.date.len() <= 32
                    && r.mode.len() <= 128
                    && r.mine.name.len() <= 128
                    && r.theirs.name.len() <= 128
            })
            && self.modes.len() <= 7
            && self.position <= self.count
            && self.name.len() <= 512
            && self.status.len() <= 640
            && self.message.len() <= 512
            && self.local_note.len() <= 256
            && self.mkx_note.len() <= 256
            && self.top.iter().all(|f| f.name.len() <= 128)
            && self.local.valid()
            && self.mkx.iter().all(Score::valid)
            && self.modes.iter().all(|m| {
                m.name.len() <= 128
                    && m.updated.len() <= 32
                    && m.best.len() <= 32
                    && m.rank.len() <= 32
                    && m.score.valid()
            })
    }
}

pub const METRICS: u8 = 30 + 5 * mkx_record::names::ROSTER.len() as u8;
pub const ROSTER_ROWS: usize = 6;
pub const CHOICE_ROWS: usize = 5;

pub const OPPONENTS: u8 = 5;
pub const RIVAL_ROW: u8 = 200;
/// Sources are launcher, MKX online/offline/combined and opponents. Slot 4 is retired.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct RosterQuery {
    /// An opponent handle in the current snapshot, not a Steam ID.
    pub selected: Option<i64>,
    /// Reveal an expansion once. Scrolling after that must not snap back to it.
    pub reveal: bool,
    pub against: Option<i64>,
    pub list_offset: usize,
    pub list_sort: (u8, bool),
    pub source: u8,
    pub column: u8,
    pub ascending: bool,
    pub expanded: Option<u8>,
    pub offset: usize,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RosterAction {
    Compare(usize),
    BackToList,
    Search,
    Source(u8),
    Sort(u8),
    Expand(u8),
    Scroll(bool),
    Pick(usize),
}

impl RosterQuery {
    /// MKX totals and the opponent summary each use the space of one row.
    pub fn page_size(self) -> usize {
        if (1..=3).contains(&self.source) || self.against.is_some() {
            ROSTER_ROWS - 1
        } else {
            ROSTER_ROWS
        }
    }

    pub(crate) fn valid(self) -> bool {
        self.source <= OPPONENTS
            && self.source != 4
            && self
                .selected
                .is_none_or(|id| id > 0 && self.source == OPPONENTS)
            && (!self.reveal || self.expanded.is_some())
            && self.column <= 3
            && self.list_offset < i32::MAX as usize
            && self.list_sort.0 <= 3
            && self.against.is_none_or(|k| k > 0 && self.source == 0)
            && self.offset < self.limit()
            && self.expanded.is_none_or(|key| {
                self.source == 0 && (30..METRICS).contains(&key) && key.is_multiple_of(5)
            })
    }
    fn limit(self) -> usize {
        if self.source == OPPONENTS {
            i32::MAX as usize
        } else {
            mkx_record::names::ROSTER.len() + 4
        }
    }
    pub fn opponent_list(self) -> Self {
        Self {
            source: OPPONENTS,
            offset: self.list_offset,
            column: self.list_sort.0,
            ascending: self.list_sort.1,
            ..Self::default()
        }
    }
    fn change(&mut self, action: RosterAction) {
        use RosterAction::*;
        match action {
            Compare(_) | Pick(_) => {}
            Search => {
                self.offset = 0;
                self.selected = None;
            }
            BackToList => *self = self.opponent_list(),
            Source(source) => {
                *self = Self {
                    source,
                    ..Self::default()
                }
            }
            Sort(column) => {
                self.ascending = self.column == column && !self.ascending;
                self.column = column;
                self.expanded = None;
                self.reveal = false;
                self.offset = 0;
            }
            Expand(key) => {
                self.expanded = (self.expanded != Some(key)).then_some(key);
                self.reveal = self.expanded.is_some();
            }
            Scroll(forward) => {
                self.reveal = false;
                self.offset = if forward {
                    self.offset.saturating_add(1)
                } else {
                    self.offset.saturating_sub(1)
                }
            }
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct RosterRow {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hint: Option<crate::overlay::Hint>,
    #[serde(default)]
    pub same_name: bool,
    pub opponent: Option<i64>,
    pub key: u8,
    pub fighter: Fighter,
    pub score: Score,
}

fn valid_display_id(id: &str) -> bool {
    id.is_empty() || (id.len() == 17 && id.bytes().all(|b| b.is_ascii_digit()))
}

impl RosterRow {
    // Older pages and unlabelled rows still need a working mouse and pad target.
    pub fn suggestion(&self) -> std::borrow::Cow<'_, crate::overlay::Hint> {
        if let Some(hint) = &self.hint {
            return std::borrow::Cow::Borrowed(hint);
        }
        std::borrow::Cow::Owned(crate::overlay::Hint {
            label: self.fighter.name.clone(),
            portrait: self.fighter.portrait,
            variation: self.fighter.variation,
            ..Default::default()
        })
    }

    pub fn opponent_id(&self) -> &str {
        if self.same_name && self.opponent.is_some() {
            self.hint.as_ref().map_or("", |h| h.subtitle.as_str())
        } else {
            ""
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct RosterPage {
    pub query: RosterQuery,
    pub rows: Vec<RosterRow>,
    pub total: usize,
    pub note: String,
}

impl RosterPage {
    pub fn next_query(&self, action: RosterAction) -> RosterQuery {
        let mut q = self.query;
        if let RosterAction::Scroll(true) = action
            && q.offset + self.rows.len() >= self.total
        {
            return q;
        }
        if let RosterAction::Pick(i) = action {
            if q.source == OPPONENTS
                && let Some(id) = self.rows.get(i).and_then(|row| row.opponent)
            {
                q.selected = Some(id);
                q.offset = 0;
            }
            return q;
        }
        if let RosterAction::Compare(i) = action {
            if let Some(token) = self.rows.get(i).and_then(|r| r.opponent) {
                return RosterQuery {
                    against: Some(token),
                    list_offset: q.offset,
                    list_sort: (q.column, q.ascending),
                    ..Default::default()
                };
            }
            return q;
        }
        q.change(action);
        q
    }
    fn valid(&self) -> bool {
        self.query.valid()
            && self.note.len() <= 512
            && self.rows.len() <= self.query.page_size()
            && self.total <= self.query.limit()
            && self.query.offset + self.rows.len() <= self.total
            && self.rows.iter().enumerate().all(|(i, r)| {
                let key = if self.query.source == OPPONENTS {
                    r.key == RIVAL_ROW + i as u8 && r.opponent.is_some_and(|k| k > 0)
                } else {
                    (30..METRICS).contains(&r.key) && r.opponent.is_none()
                };
                key && r.hint.as_ref().is_none_or(crate::overlay::Hint::valid)
                    && r.fighter.name.len() <= 300
                    && r.score.valid()
            })
    }
}

pub(crate) fn valid_picks(keys: [u8; 2]) -> bool {
    keys.into_iter()
        .all(|k| k == 0 || (30..METRICS).contains(&k))
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct DuelQuery {
    pub grid: Option<MatrixNav>,
    pub picks: [u8; 2],
    pub against: Option<i64>,
    pub outcome: u8,
    /// 0 is the results screen, 1..=3 edit my fighter, their fighter or opponent.
    pub field: u8,
    pub search: String,
    pub offset: usize,
}
impl DuelQuery {
    /// Reopen the applied matchup without a transient picker, search draft or matrix navigation.
    pub fn criteria(&self) -> Self {
        Self {
            picks: self.picks,
            against: self.against,
            outcome: self.outcome,
            ..Default::default()
        }
    }

    pub fn picked(&self) -> bool {
        self.picks != [0; 2] || self.against.is_some()
    }
    pub(crate) fn valid(&self) -> bool {
        self.grid.is_none_or(|g| {
            usize::from(g.page) * COLUMNS < FIGHTERS
                && (g.detail || self.field == 0)
                && g.origin.is_none_or(|(keys, token, outcome)| {
                    valid_picks(keys) && token.is_none_or(|k| k > 0) && outcome <= 2
                })
        }) && valid_picks(self.picks)
            && self.against.is_none_or(|k| k > 0)
            && self.outcome <= 2
            && self.field <= 3
            && self.search.len() <= 256
            && self.offset < i32::MAX as usize
    }
    pub fn from_row(table: &RosterPage, i: usize) -> Option<Self> {
        let row = table.rows.get(i)?;
        Some(Self {
            picks: [if row.opponent.is_some() { 0 } else { row.key }, 0],
            against: row.opponent.or(table.query.against),
            ..Default::default()
        })
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Pair {
    pub picks: [u8; 2],
    pub fighters: [Fighter; 2],
    pub score: Score,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct DuelPage {
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub opponent_id: String,
    pub matrix: Option<Box<MatrixPage>>,
    pub query: DuelQuery,
    pub labels: [Fighter; 3],
    pub score: Score,
    pub enabled: bool,
    pub note: String,
    pub choices: Vec<RosterRow>,
    pub total: usize,
    pub highlights: Vec<Pair>,
}

impl DuelPage {
    fn valid(&self) -> bool {
        self.query.valid()
            && match (self.query.matrix_page(), self.matrix.as_deref()) {
                (Some(i), Some(p)) => p.valid(i),
                (None, None) => true,
                _ => false,
            }
            && self.note.len() <= 512
            && self.score.valid()
            && valid_display_id(&self.opponent_id)
            && self.labels.iter().all(|f| f.name.len() <= 300)
            && self.highlights.len() <= 2
            && self.highlights.iter().all(|p| {
                valid_picks(p.picks)
                    && p.score.valid()
                    && p.fighters.iter().all(|f| f.name.len() <= 300)
            })
            && self.total <= i32::MAX as usize
            && self.choices.len() <= CHOICE_ROWS
            && self.query.offset + self.choices.len() <= self.total
            && self.choices.iter().all(|r| {
                r.hint.as_ref().is_none_or(crate::overlay::Hint::valid)
                    && r.fighter.name.len() <= 300
                    && r.score.valid()
                    && if self.query.field == 3 {
                        r.opponent.is_some_and(|id| id > 0)
                    } else {
                        (30..METRICS).contains(&r.key)
                    }
            })
    }

    /// The two renderers share the same picker, paging and selection rules.
    pub fn changed(&self, command: u8) -> Option<DuelQuery> {
        let mut q = self.query.clone();
        match command {
            1..=3 => q.field = command,
            4..=5 => q.picks[usize::from(command - 4)] = 0,
            6 => q.against = None,
            7..=9 => q.outcome = command - 7,
            10 => {
                return Some(DuelQuery {
                    grid: q.grid,
                    ..Default::default()
                });
            }
            11 => q.field = 0,
            15 | 16 if q.field != 0 => {
                if command == 16 && q.offset + self.choices.len() >= self.total {
                    return None;
                }
                q.offset = if command == 15 {
                    q.offset.checked_sub(1)?
                } else {
                    q.offset + 1
                };
                return Some(q);
            }
            12 | 13 => {
                if command == 13 && q.offset + self.choices.len() >= self.total {
                    return None;
                }
                q.offset = if command == 12 {
                    q.offset.saturating_sub(CHOICE_ROWS)
                } else {
                    q.offset + CHOICE_ROWS
                };
                return Some(q);
            }
            20..=24 => {
                let r = self.choices.get(usize::from(command - 20))?;
                match q.field {
                    1 | 2 => q.picks[usize::from(q.field - 1)] = r.key,
                    3 => q.against = Some(r.opponent?),
                    _ => return None,
                }
                q.field = 0;
            }
            30 | 31 => {
                return Some(DuelQuery {
                    grid: q.grid,
                    picks: self.highlights.get(usize::from(command - 30))?.picks,
                    ..Default::default()
                });
            }
            40 if q.grid.is_none() => {
                let origin = Some((q.picks, q.against, q.outcome));
                q = DuelQuery::matrix();
                q.grid.as_mut()?.origin = origin;
            }
            41 | 42 => {
                let g = q.grid.as_mut()?;
                if command == 41 {
                    g.page = g.page.checked_sub(1)?;
                } else if (usize::from(g.page) + 1) * COLUMNS < self.matrix.as_ref()?.total {
                    g.page += 1;
                } else {
                    return None;
                }
            }
            43 => {
                let mut g = q.grid?;
                if g.detail {
                    g.detail = false;
                    q = DuelQuery {
                        grid: Some(g),
                        ..Default::default()
                    };
                } else {
                    let (picks, against, outcome) = g.origin?;
                    q = DuelQuery {
                        picks,
                        against,
                        outcome,
                        ..Default::default()
                    };
                }
            }
            _ => return None,
        }
        q.search.clear();
        q.offset = 0;
        Some(q)
    }
}

pub const COLUMNS: usize = 7;
const FIGHTERS: usize = mkx_record::names::ROSTER.len();

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct MatrixNav {
    pub page: u8,
    pub detail: bool,
    // Preserve the previous filters when entering via Matchups.
    origin: Option<([u8; 2], Option<i64>, u8)>,
}
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Axis {
    pub key: u8,
    pub fighter: Fighter,
}
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Cell {
    pub wins: u64,
    pub losses: u64,
    pub tenths: u16,
    /// Empty, small, normal, then five established bands from poor to great.
    pub tone: u8,
}
impl Cell {
    pub fn rate(self, english: bool) -> String {
        if self.tone == 0 {
            return "—".into();
        }
        format!(
            "{}{}{}%",
            self.tenths / 10,
            if english { '.' } else { ',' },
            self.tenths % 10
        )
    }
    pub fn record(self) -> String {
        if self.tone == 0 {
            return String::new();
        }
        format!("{} / {}", self.wins, self.losses)
    }
}
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct MatrixPage {
    pub rows: Vec<Axis>,
    pub columns: Vec<Axis>,
    pub total: usize,
    pub cells: Vec<Cell>,
}
impl MatrixPage {
    fn valid(&self, page: u8) -> bool {
        let start = usize::from(page) * COLUMNS;
        self.total <= FIGHTERS
            && self.rows.len() <= FIGHTERS
            && start <= self.total
            && (start == 0 || start < self.total)
            && self.columns.len() == (self.total - start).min(COLUMNS)
            && self.rows.is_empty() == self.columns.is_empty()
            && self.rows.iter().chain(&self.columns).all(|a| {
                (30..METRICS).contains(&a.key)
                    && a.key.is_multiple_of(5)
                    && a.fighter.name.len() <= 128
            })
            && self.cells.len() == self.rows.len() * self.columns.len()
            && self.cells.iter().all(|c| {
                c.tone <= 7 && c.tenths <= 1000 && (c.tone == 0) == (c.wins == 0 && c.losses == 0)
            })
    }
}
impl DuelQuery {
    pub fn matrix() -> Self {
        Self {
            grid: Some(MatrixNav::default()),
            ..Default::default()
        }
    }
    pub fn matrix_page(&self) -> Option<u8> {
        self.grid.filter(|g| !g.detail).map(|g| g.page)
    }
    pub fn nested(&self) -> bool {
        self.grid.is_some_and(|g| g.detail || g.origin.is_some())
    }
}
impl DuelPage {
    pub fn select_pair(&self, row: usize, column: usize) -> Option<DuelQuery> {
        let p = self.matrix.as_deref()?;
        let picks = [p.rows.get(row)?.key, p.columns.get(column)?.key];
        if p.cells.get(row * p.columns.len() + column)?.tone == 0 {
            return None;
        }
        let mut nav = self.query.grid?;
        nav.detail = true;
        Some(DuelQuery {
            grid: Some(nav),
            picks,
            ..Default::default()
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn trend_requires_two_populated_intervals_for_the_selected_metric() {
        let mut t = Trend::default();
        for n in 0..4 {
            t.points.push(std::array::from_fn(|k| Metric {
                enabled: n == 1 || (n == 3 && k == 0),
                ..Default::default()
            }));
        }
        assert!(t.can_plot(0));
        assert!(!t.can_plot(1));
        t.points[0][1].enabled = true;
        assert!(t.can_plot(1));
        t.points.clear();
        assert!(!t.can_plot(1));
    }

    #[test]
    fn win_rate_explains_a_partial_record_only_with_valid_decided_matches() {
        let mut s = Score {
            played: "10".into(),
            wins: "5".into(),
            losses: "3".into(),
            rate: "62.5%".into(),
        };
        assert_eq!(s.rate_base(), Some(8));
        assert_eq!(
            s.short_rate_caption(false).as_deref(),
            Some("% побед (5/8)")
        );
        assert_eq!(s.rate_caption(false).as_deref(), Some("% побед (5 из 8)"));
        assert_eq!(s.rate_caption(true).as_deref(), Some("Win rate (5 of 8)"));
        for (wins, losses) in [
            ("5", "5"),
            ("0", "0"),
            ("5", "—"),
            ("—", "3"),
            ("18446744073709551615", "1"),
        ] {
            s.wins = wins.into();
            s.losses = losses.into();
            assert_eq!(s.rate_caption(false), None);
        }
    }
}
