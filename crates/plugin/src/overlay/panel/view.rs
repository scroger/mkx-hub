use super::*;
use mkx_game::hud::panel::{
    imgui::{DrawListMut, ImColor32, TextureId, Ui},
    theme::*,
};
use mkx_ipc::overlay::HintKind;
use mkx_ipc::profile::{DuelQuery, RosterAction, RosterQuery};
mod feedback;
mod profile;
use std::time::Instant;
pub(super) const WIDTH: u32 = 2000;
pub(super) const HEIGHT: u32 = 1300;

// Match PlayerCell in Slint. A missing individual portrait must not change
// the column grid. Only a card can reclaim that space for one player.
fn player_indent(portrait: Option<f32>) -> f32 {
    portrait.map_or(2. * (ICON_SIZE + TIGHT_GAP) as f32, |size| {
        size + 2. * COLUMN_GAP as f32
    })
}

fn row_indent(slots: &[usize]) -> f32 {
    player_indent((!slots.is_empty()).then_some(2. * PORTRAIT_SIZE as f32))
}

const MATRIX_ROWS: usize = 5;
const HISTORY_INSET: usize = 48;
const RESET_WIDTH: f32 = 2. * FILTER_RESET_WIDTH as f32;
const HILL_FIELD_STEP: f32 = (1928. - RESET_WIDTH) / 2.;
const HILL_FIELD_WIDTH: f32 = HILL_FIELD_STEP - 2. * OUTER_GAP as f32;
const HOME_ROWS: usize = 3;
const ROWS: usize = (1110 - 306 - HISTORY_INSET - 2 * HEADER_HEIGHT) / (2 * ROW_HEIGHT);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Target {
    Tab(u8),
    Recent(usize),
    LatestRow(usize),
    Section(u8),
    LauncherStats,
    MkxStats,
    PeriodHistory,
    Insight(usize),
    ChoosePeriod,
    PreviewScroll(bool),
    FullProfile,
    Featured(usize),
    OpenAccounts,
    ToGameTab,
    History,
    Resume,
    Account,
    ProfileStep(i8),
    ChooseMode,
    ProfileMode(usize),
    ClearRival,
    RosterCmd(RosterAction),
    Period(u8),
    ApplyDates,
    Chart(bool),
    MatrixCell(usize, usize),
    MatrixScroll(bool),
    DuelOpen(usize),
    DuelName(usize),
    ReadRow(usize),
    RivalHint(usize),
    DuelCmd(u8),
    Metric(u8),
    ReturnStats,
    HistoryPanel,
    NextReplay,
    Close,
    Edit(u8),
    Hint(usize),
    Sort,
    Favorites,
    Groups,
    MineLeft,
    LeaveSet,
    AllGames,
    HillPanel,
    ProfilePanel,
    ClearScope(u8),
    ResetSets,
    ResetHill,
    MatchKind,
    PickKind(usize),
    Fighters(bool),
    StepSet(bool),
    ToGame(usize),
    Track,
    Jump,
    StatsPage(bool),
    Recorded,
    Outcome,
    Perspective,
    Clear,
    Row(usize),
    Star(usize),
    Back,
    Watch(usize),
    Restore(usize),
    Cancel,
    Scroll(bool),
    Control(u8),
    Record(u8),
    Shortcut,
    Key(bool, i32),
    Reset,
    Choice(u8),
    Smooth,
    Help,
}
struct BrowseState {
    caption: String,
    query: Query,
    player_key: String,
    first: usize,
    selected: Option<u64>,
    focus: Target,
}
#[derive(Default)]
pub(super) struct View {
    feedback: feedback::Feedback,
    // Invalid text belongs only to the editor. Every IPC request, including
    // background refreshes, continues to use the last valid archive range.
    date_draft: Option<[String; 2]>,
    pub query: Query,
    pub page: Page,
    profile: mkx_ipc::profile::Profile,
    profile_mode: usize,
    interval: Option<usize>,
    sets_open: bool,
    boards: bool,
    choosing_period: bool,
    samples: Vec<mkx_ipc::overlay::Row>,
    sample_start: usize,
    home_start: usize,
    home_selected: Option<u64>,
    sample_return: bool,
    summary: bool,
    hill_filters: bool,
    profile_filters: bool,
    // The editor always contains the displayed name. Resolve an accepted
    // suggestion to its exact Steam identity only when composing a request.
    player_key: String,
    set_key: String,
    hill_key: String,
    set_search: String,
    saved_duel: DuelQuery,
    roster: Option<RosterQuery>,
    duel: Option<DuelQuery>,
    duel_origin: Option<Target>,
    // First visible row, selected row, selected column within the page.
    matrix_pos: [usize; 3],
    opponent_search: String,
    scrolling_row: Option<(usize, Target)>,
    counts: bool,
    custom: bool,
    dates: [String; 2],
    previous: Option<BrowseState>,
    featured_portrait: Option<i32>,
    mode_menu: bool,
    account_menu: bool,
    picker_from_body: bool,
    recent_card: Option<(i64, Target, Box<Page>)>,
    pub speed: u8,
    pub paused: bool,
    replay: bool,
    pub(super) online: bool,
    practice: bool,
    pub(super) passive: bool,
    demo: bool,
    help: bool,
    standalone: bool,
    tab: u8,
    card: Option<u64>,
    library: Option<(usize, usize, u64)>,
    last_match: Option<(u64, u64)>,
    stats: Option<usize>,
    stats_right: bool,
    jump: Option<String>,
    last_hit: Option<u64>,
    edit: Option<u8>,
    focus: Option<Target>,
    binding: Option<Target>,
    selected: Option<u64>,
    hits: Vec<(Rect, Target)>,
    pointer: Option<[f32; 2]>,
    first: usize,
    pending_row: Option<usize>,
    requested: Option<(u64, String)>,
}
pub(super) enum Effect {
    None,
    Draw,
    Control(u8),
    Request(Command),
}
type Rect = [f32; 4];
type Color = [u8; 3];
fn color([r, g, b]: Color) -> ImColor32 {
    ImColor32::from_rgb(r, g, b)
}
fn contains([x, y, w, h]: Rect, px: f32, py: f32) -> bool {
    px >= x && px < x + w && py >= y && py < y + h
}

impl View {
    pub(super) fn open(&mut self, scene: Scene) {
        self.feedback = Default::default();
        self.date_draft = None;
        self.choosing_period = false;
        self.leave_recent();
        self.leave_stats();
        self.summary = true;
        self.account_menu = false;
        self.mode_menu = false;
        if let Some((first, offset, id)) = self.library.take() {
            self.first = first;
            self.query.offset = offset;
            self.selected = Some(id);
        }
        self.stats = None;
        self.query.group = None;
        self.query.hill_player.clear();
        self.hill_key.clear();
        self.query.hill_fighter.clear();
        self.hill_filters = false;
        self.query.anchor = None;
        self.jump = None;
        self.online = scene == Scene::OnlineMenu;
        self.replay = scene == Scene::Replay;
        self.practice = scene == Scene::Practice;
        self.passive = scene.browsing_only();
        self.demo = scene == Scene::Demo;
        self.open_help(self.practice);
        self.tab = if self.replay { 1 } else { 0 };
        self.edit = None;
        self.card = None;
        self.binding = None;
        self.query.hints = HintKind::None;
        self.pointer = None;
        self.focus = Some(Target::Tab(self.tab));
    }
    pub(super) fn transition(&mut self, scene: Scene) {
        if !matches!(self.tab, 0 | 3) || self.replay || self.online || self.practice {
            self.open(scene);
            return;
        }
        self.passive = scene.browsing_only();
        self.demo = scene == Scene::Demo;
        self.account_menu = false;
        self.binding = None;
        self.help = false;
        self.standalone = false;
        self.pointer = None;
        self.hits.clear();
        if self.card.is_some() {
            self.focus = Some(Target::Back);
        } else if self.focus.is_some_and(|t| !self.accepts(t)) {
            self.focus = Some(Target::Tab(self.tab));
        }
    }

    fn accepts(&self, t: Target) -> bool {
        use Target::*;
        !self.passive
            || !matches!(
                t,
                Tab(1 | 2 | 4)
                    | Star(_)
                    | Restore(_)
                    | Watch(_)
                    | Cancel
                    | Groups
                    | MineLeft
                    | NextReplay
                    | Control(_)
                    | Record(_)
                    | Shortcut
                    | Smooth
                    | Key(..)
                    | Choice(_)
                    | Reset
                    | ProfileStep(_)
                    | Help
                    | OpenAccounts
            )
    }

    pub(super) fn open_help(&mut self, standalone: bool) {
        self.standalone = !self.passive && (standalone || self.practice);
        self.help = self.standalone;
    }
    fn has_match_filters(&self) -> bool {
        let q = &self.query;
        q.recorded
            || q.kind != 0
            || q.outcome != 0
            || !q.player.is_empty()
            || !q.fighter.is_empty()
            || !q.from.is_empty()
            || !q.until.is_empty()
    }
    pub(super) fn profile_visible(&self) -> bool {
        self.tab == 3
    }
    pub(super) fn home(&self) -> bool {
        self.tab == 4
    }
    pub(super) fn request_query(&self) -> Query {
        if let Some((id, _, _)) = self.recent_card.as_ref() {
            Query {
                recent: Some(*id),
                ..Default::default()
            }
        } else {
            let mut query = self.query.clone();
            if !self.player_key.is_empty() {
                query.player.clone_from(&self.player_key);
            }
            if !self.hill_key.is_empty() {
                query.hill_player.clone_from(&self.hill_key);
            }
            if self.home() {
                query.preview_home = true;
                query.segment = None;
                query.against = None;
                query.picks = [0; 2];
                query.group = None;
            } else if self.tab == 3 {
                query.preview_sets = self.sets_open && self.duel.is_none() && self.roster.is_none();
                if query.preview_sets {
                    query.player.clone_from(if self.set_key.is_empty() {
                        &self.set_search
                    } else {
                        &self.set_key
                    });
                }
                if let Some(q) = &self.duel {
                    query.duel = Some(q.clone());
                    return query;
                }
                query.roster = self.roster;
                if self.roster.is_some() {
                    query.player.clone_from(&self.opponent_search);
                }
            }
            query
        }
    }
    fn leave_stats(&mut self) -> bool {
        let Some(old) = self.previous.take() else {
            return false;
        };
        // A direct close inside a profile set bypasses leave_set. Its local
        // scroll position must not replace the ordinary history on reopen.
        if self
            .query
            .segment
            .is_some_and(|(_, k)| k == mkx_ipc::profile::SETS)
        {
            self.library = None;
        }
        self.page.detail = None;
        self.sample_return = false;
        self.summary = true;
        self.first = old.first;
        self.selected = old.selected;
        self.focus = Some(old.focus);
        self.query = old.query;
        self.player_key = old.player_key;
        self.pending_row = None;
        self.tab = 3;
        self.card = None;
        self.edit = None;
        true
    }

    fn unapplied(&self) -> bool {
        let t = &self.profile.trend;
        self.custom && (t.preset != 6 || t.from != self.dates[0] || t.until != self.dates[1])
    }
    fn set_period(&mut self, preset: u8) -> Effect {
        self.sample_start = 0;
        self.interval = None;
        self.choosing_period = false;
        self.samples.clear();
        if let Some(q) = &mut self.duel
            && let Some(g) = q.grid.as_mut().filter(|g| !g.detail)
        {
            g.page = 0;
            self.matrix_pos = [0; 3];
        }
        if let Some(q) = &mut self.roster {
            q.offset = 0;
            q.expanded = None;
            q.reveal = false;
        }
        let [from, until] = if preset == 6 {
            self.dates.clone()
        } else {
            Default::default()
        };
        Effect::Request(Command::Period {
            generation: self.profile.generation,
            preset,
            from,
            until,
        })
    }

    fn leave_recent(&mut self) -> bool {
        let Some((_, focus, page)) = self.recent_card.take() else {
            return false;
        };
        let waiting = self.page.waiting;
        self.page = *page;
        self.page.waiting = waiting;
        self.card = None;
        if self.passive {
            self.tab = 0;
            self.focus = Some(Target::Tab(0));
        } else {
            self.focus = Some(focus);
            self.tab = 4;
        }
        true
    }
    /// A set's first match can change on import. Follow the selected match
    /// on background refreshes, never on a new opening or a paging request.
    pub(super) fn refresh_query(&self) -> Query {
        let mut query = self.request_query();
        if query.group.is_some()
            && let Some(id) = self.selected
        {
            query.group = Some(id);
            query.anchor = Some(id);
        }
        query
    }
    pub(super) fn refresh_action(&self) -> Command {
        if self.tab == 3 || self.home() || self.account_menu {
            Command::Profile {
                generation: 0,
                step: 0,
            }
        } else {
            Command::Browse
        }
    }
    fn selected_account(profile: &mkx_ipc::profile::Profile) -> Target {
        let index = profile
            .accounts
            .iter()
            .position(|a| a.selected)
            .unwrap_or_default();
        Target::ProfileStep(2 + index as i8)
    }

    /// The archive header has no account count. A cold click must get the
    /// same shortcut as one from the already loaded profile.
    pub(super) fn single_account(&mut self) -> Option<Command> {
        if self.passive
            || !self.account_menu
            || self.profile.loading
            || self.profile.position != 0
            || self.profile.count != 1
            || self.profile.accounts.len() != 1
        {
            return None;
        }
        self.leave_stats();
        self.account_menu = false;
        self.tab = 3;
        self.select_section(0);
        Some(Command::Profile {
            generation: self.profile.generation,
            step: 2,
        })
    }

    pub(super) fn profile_loading(&self) -> bool {
        (self.tab == 3 || self.home() || self.account_menu) && self.profile.loading
    }
    pub(super) fn update(&mut self, page: Page) {
        self.update_at(page, Instant::now());
    }

    fn update_at(&mut self, mut page: Page, now: Instant) {
        if let Some(keys) = crate::speed::original() {
            page.overlay = keys.overlay(page.overlay);
        }
        self.feedback.receive(&page, now);
        self.page.reduce_motion = page.reduce_motion;
        self.page.home_light = page.home_light;
        if !page.waiting {
            self.requested = None;
        }
        // Handle before the profile and recent-card fast paths. A second
        // press must never requeue playback after confirmation.
        if self.focus == Some(Target::Cancel) && !page.waiting {
            self.focus = Some(if self.card.is_some() || self.recent_card.is_some() {
                Target::Back
            } else if page.detail.is_some() {
                Target::LeaveSet
            } else {
                Target::Tab(self.tab)
            });
        }
        if let Some(profile) = page.profile.take() {
            if self.home() {
                if profile.position != self.profile.position
                    || profile.recent.first().map(|r| r.id)
                        != self.profile.recent.first().map(|r| r.id)
                {
                    self.home_start = 0;
                    self.home_selected = None;
                }
                self.home_start = self
                    .home_start
                    .min(page.rows.len().saturating_sub(HOME_ROWS));
            }
            if profile.position != self.profile.position {
                self.saved_duel = Default::default();
                self.set_search.clear();
                self.set_key.clear();
                self.interval = None;
                self.sample_start = 0;
            }
            self.page.mine_left = page.mine_left;
            self.page.hints = std::mem::take(&mut page.hints);
            self.page.more_hints = page.more_hints;
            self.page.account_avatar = page.account_avatar;
            self.page.account_label = page.account_label;
            // A picker response contains suggestions only. Retain the disabled
            // results underneath while the same snapshot and filters apply.
            if !profile.duel.as_ref().is_some_and(|p| p.query.field != 0)
                || profile.generation != self.profile.generation
                || profile.position != self.profile.position
            {
                self.samples = std::mem::take(&mut page.rows);
            }
            self.sample_start = self
                .sample_start
                .min(self.samples.len().saturating_sub(self.sample_count()));
            if !self.choosing_period {
                self.custom = profile.trend.preset == 6;
                self.dates = [profile.trend.from.clone(), profile.trend.until.clone()];
            }
            if self.duel.is_some()
                && let Some(data) = &profile.duel
            {
                self.duel = Some(data.query.clone());
                if let Some(grid) = &data.matrix {
                    let [first, row, col] = &mut self.matrix_pos;
                    *row = (*row).min(grid.rows.len().saturating_sub(1));
                    *col = (*col).min(grid.columns.len().saturating_sub(1));
                    let count = MATRIX_ROWS;
                    *first = (*first)
                        .min(grid.rows.len().saturating_sub(count))
                        .min(*row)
                        .max((*row + 1).saturating_sub(count));
                    if matches!(
                        self.focus,
                        Some(Target::MatrixCell(..) | Target::Section(4))
                    ) {
                        self.focus = Some(if grid.rows.is_empty() {
                            Target::Section(4)
                        } else {
                            Target::MatrixCell(*row, *col)
                        });
                    }
                }
            }
            if self.roster.is_some()
                && let Some(data) = &profile.roster
            {
                self.roster = Some(data.query);
                if let Some((i, old)) = self.scrolling_row.take() {
                    self.focus =
                        Self::roster_target(data, i.min(data.rows.len().saturating_sub(1)), old)
                            .or(Some(Target::Section(if data.query.source == 5 {
                                2
                            } else {
                                1
                            })));
                }
            }
            if profile.position == 0 {
                self.mode_menu = false;
            }
            if self.account_menu && !profile.loading {
                if profile.count == 0 {
                    self.account_menu = false;
                    self.focus = Some(Target::Account);
                } else if profile.count == 1 && profile.position > 0 {
                    self.account_menu = false;
                    self.tab = 3;
                    self.select_section(0);
                } else if profile.accounts != self.profile.accounts
                    || !matches!(self.focus, Some(Target::ProfileStep(_)))
                {
                    self.focus = Some(Self::selected_account(&profile));
                }
            }
            self.profile = *profile;
            self.page.english = page.english;
            self.page.waiting = page.waiting;
            self.page.manual_return = page.manual_return;
            self.page.error = page.error;
            return;
        }
        if self.recent_card.is_some() {
            if let Some(row) = page.rows.first() {
                self.card = Some(row.id);
                if !matches!(self.focus, Some(Target::Back | Target::Star(_))) {
                    self.focus = Some(if self.passive {
                        Target::Back
                    } else if page.waiting {
                        Target::Cancel
                    } else if row.restorable {
                        Target::Restore(0)
                    } else if row.status.is_empty() {
                        Target::Watch(0)
                    } else {
                        Target::Back
                    });
                }
                self.page = page;
            } else {
                self.leave_recent();
                self.page.error = page.error;
            }
            return;
        }
        let keep_focus = self.query.anchor.is_none() && self.query.group.is_some();
        self.query.anchor = None;
        if let Some(detail) = &page.detail {
            self.query.group = Some(detail.header.id);
            if let Some((_, _, id)) = &mut self.library {
                *id = detail.header.id;
            }
        } else {
            self.stats = None;
            self.jump = None;
            if self.query.group.is_some() {
                // A filter change or the last favorite can remove an entire set.
                self.card = None;
                self.selected = None;
                self.focus = Some(if self.query.favorites {
                    Target::Favorites
                } else {
                    Target::Tab(0)
                });
                self.first = page.offset;
            }
            self.query.group = None;
            self.query.hill_player.clear();
            self.hill_key.clear();
            self.query.hill_fighter.clear();
            self.hill_filters = false;
            self.query.all = false;
            self.library = None;
        }
        if let Some(pos) = page.anchor {
            if keep_focus && page.detail.is_some() {
                let old = self
                    .page
                    .rows
                    .iter()
                    .position(|r| Some(r.id) == self.selected);
                let line = old.map_or(0, |i| (self.page.offset + i).saturating_sub(self.first));
                self.first = pos.saturating_sub(line.min(ROWS - 1)).max(page.offset);
            } else {
                self.first = pos.saturating_sub(2).max(page.offset);
                self.selected = page.rows.get(pos.saturating_sub(page.offset)).map(|r| r.id);
                self.pending_row = Some(pos);
                self.focus = None;
            }
        }
        self.first = self.first.min(page.total.saturating_sub(ROWS));
        self.query.offset = page.offset;
        if !page.rows.iter().any(|r| Some(r.id) == self.card) {
            self.card = None;
        }
        let current = page
            .rows
            .iter()
            .position(|row| Some(row.id) == self.selected);
        if matches!(
            self.focus,
            Some(Target::Watch(_) | Target::Restore(_) | Target::Star(_) | Target::Row(_))
        ) {
            self.focus = match (current, self.focus, self.card) {
                (Some(i), Some(Target::Star(_)), _) if page.rows[i].status.is_empty() => {
                    Some(Target::Star(i))
                }
                (Some(i), _, Some(_)) => Some(if self.passive || page.waiting {
                    Target::Back
                } else if page.rows[i].restorable {
                    Target::Restore(i)
                } else if page.rows[i].status.is_empty() {
                    Target::Watch(i)
                } else {
                    Target::Back
                }),
                (Some(i), _, _) => Some(Target::Row(i)),
                _ if self.tab == 0 && page.total == 0 && self.query.favorites => {
                    self.selected = None;
                    Some(if self.summary && page.summary.is_some() {
                        Target::HistoryPanel
                    } else if self.has_match_filters() {
                        Target::Clear
                    } else {
                        Target::Favorites
                    })
                }
                _ => None,
            };
        }
        if self.card.is_some() && matches!(self.focus, Some(Target::Watch(_))) && page.waiting {
            self.focus = Some(Target::Back);
        }
        if let Some(Target::Hint(i)) = self.focus
            && i >= page.hints.len()
        {
            self.focus = self.edit.map(Target::Edit);
        }
        if let Some(dest) = self.pending_row.take()
            && self.focus.is_none()
            && self.tab == 0
            && let Some(i) = dest.checked_sub(page.offset)
            && let Some(row) = page.rows.get(i)
        {
            self.selected = Some(row.id);
            self.focus = Some(Target::Row(i));
        }
        if page.detail.is_some()
            && !page.rows.iter().any(|r| Some(r.id) == self.selected)
            && self.card.is_none()
            && self.stats.is_none()
        {
            let i = self
                .first
                .saturating_sub(page.offset)
                .min(page.rows.len().saturating_sub(1));
            self.selected = page.rows.get(i).map(|r| r.id);
            self.focus = Some(Target::Row(i));
        }
        if matches!(self.focus, Some(Target::HistoryPanel)) && page.summary.is_none() {
            self.focus = Some(Target::Edit(0));
        }
        self.page = page;
    }
    fn leave_set(&mut self) -> Effect {
        self.query.group = None;
        self.query.hill_player.clear();
        self.hill_key.clear();
        self.query.hill_fighter.clear();
        self.hill_filters = false;
        self.jump = None;
        self.query.all = false;
        if let Some((first, offset, id)) = self.library.take() {
            if let Some(selected) = self.selected {
                self.last_match = Some((id, selected));
            }
            self.selected = Some(id);
            self.first = first;
            self.query.offset = offset;
            self.focus = Some(Target::Row(0));
        }
        if self.sample_return && self.leave_stats() {
            return Effect::Request(self.refresh_action());
        }
        Effect::Request(Command::Browse)
    }

    fn seek(&mut self, to: usize) -> Effect {
        let n = to.min(self.page.total.saturating_sub(1));
        self.first = n
            .saturating_sub(2)
            .min(self.page.total.saturating_sub(ROWS));
        if self.first >= self.page.offset
            && self.first + ROWS <= self.page.offset + self.page.rows.len()
        {
            let i = n - self.page.offset;
            self.focus = Some(Target::Row(i));
            self.selected = self.page.rows.get(i).map(|r| r.id);
            return Effect::Draw;
        }
        self.pending_row = Some(n);
        self.focus = None;
        self.query.offset = self.first.saturating_sub(4);
        Effect::Request(Command::Browse)
    }
    fn refresh(&mut self) -> Effect {
        self.pending_row = None;
        self.first = 0;
        self.query.offset = 0;
        Effect::Request(Command::Browse)
    }
    fn move_hints(&mut self, down: bool) -> Effect {
        if down && self.page.more_hints {
            self.query.hint_offset += 1;
        } else if !down && self.query.hint_offset > 0 {
            self.query.hint_offset -= 1;
        } else {
            return Effect::None;
        }
        Effect::Request(self.refresh_action())
    }

    fn scroll(&mut self, down: bool) -> Effect {
        let old = self.first;
        self.first = if down {
            old.saturating_add(1)
                .min(self.page.total.saturating_sub(ROWS))
        } else {
            old.saturating_sub(1)
        };
        if old == self.first {
            return Effect::None;
        }
        if self.first < self.page.offset
            || self.first + ROWS > self.page.offset + self.page.rows.len()
        {
            self.query.offset = self.first.saturating_sub(5);
            return Effect::Request(Command::Browse);
        }
        Effect::Draw
    }
    fn matrix_scroll(&mut self, down: bool) -> Effect {
        let Some(grid) = self.profile.duel.as_ref().and_then(|d| d.matrix.as_ref()) else {
            return Effect::None;
        };
        if grid.rows.is_empty()
            || grid.columns.is_empty()
            || self.profile.loading
            || self.unapplied()
        {
            return Effect::None;
        }
        let count = MATRIX_ROWS;
        if let Some(Target::MatrixCell(r, c)) = self.focus {
            self.matrix_pos[1] = r;
            self.matrix_pos[2] = c;
        }
        let [first, row, col] = &mut self.matrix_pos;
        *first = if down {
            (*first + 1).min(grid.rows.len().saturating_sub(count))
        } else {
            first.saturating_sub(1)
        };
        *row = (*row).clamp(*first, *first + count - 1);
        self.focus = Some(Target::MatrixCell(*row, *col));
        Effect::Draw
    }

    fn rival_picker(&self) -> bool {
        self.tab == 3
            && self.duel.is_none()
            && self.edit == Some(6)
            && self.profile.roster.as_ref().is_some_and(|p| {
                p.query.source == mkx_ipc::profile::OPPONENTS && !p.rows.is_empty()
            })
    }

    fn roster_index(page: &mkx_ipc::profile::RosterPage, focus: Target) -> Option<usize> {
        use Target::*;
        match focus {
            DuelName(i) | DuelOpen(i) | ReadRow(i) => Some(i),
            Metric(k) | RosterCmd(RosterAction::Expand(k)) => {
                page.rows.iter().position(|r| r.key == k)
            }
            _ => None,
        }
    }

    fn roster_target(
        page: &mkx_ipc::profile::RosterPage,
        index: usize,
        old: Target,
    ) -> Option<Target> {
        use Target::*;
        let key = page.rows.get(index)?.key;
        if page.query.source != 0 && page.query.source != mkx_ipc::profile::OPPONENTS {
            return Some(ReadRow(index));
        }
        Some(match old {
            DuelOpen(_) => DuelOpen(index),
            Metric(_) => Metric(key),
            _ if page.query.source == mkx_ipc::profile::OPPONENTS || !key.is_multiple_of(5) => {
                DuelName(index)
            }
            _ => RosterCmd(RosterAction::Expand(key)),
        })
    }

    fn scroll_roster(&mut self, down: bool) -> Effect {
        let Some(page) = self.profile.roster.as_ref() else {
            return Effect::None;
        };
        let q = page.next_query(RosterAction::Scroll(down));
        if q.offset == page.query.offset {
            return Effect::None;
        }
        self.scrolling_row = self
            .focus
            .and_then(|t| Self::roster_index(page, t).map(|i| (i, t)));
        self.roster = Some(q);
        Effect::Request(self.refresh_action())
    }

    // Result buttons and table rows share the same bounded, newest-first snapshot.
    fn focus_latest(&mut self, index: usize) -> Effect {
        let Some(row) = self.samples.get(index) else {
            return Effect::None;
        };
        self.home_start = self
            .home_start
            .min(index)
            .max((index + 1).saturating_sub(HOME_ROWS));
        self.home_selected = Some(row.id);
        self.focus = Some(Target::LatestRow(index));
        Effect::Draw
    }

    fn navigate(&mut self, direction: Action) -> Effect {
        use Target::*;
        self.pointer = None;
        let forward = matches!(direction, Action::Down | Action::Right);
        let vertical = matches!(direction, Action::Up | Action::Down);
        if self.tab == 3
            && self.duel.is_some()
            && let Some(p) = self.profile.duel.as_ref().and_then(|d| d.matrix.as_ref())
            && !p.rows.is_empty()
            && !p.columns.is_empty()
            && !self.account_menu
            && !self.choosing_period
            && !self.unapplied()
            && let Some(MatrixCell(row, col)) = self.focus
        {
            let start = usize::from(
                self.duel
                    .as_ref()
                    .and_then(DuelQuery::matrix_page)
                    .unwrap_or_default(),
            ) * mkx_ipc::profile::COLUMNS;
            if direction == Action::Left && col == 0 && start > 0 {
                self.matrix_pos[1] = row;
                self.matrix_pos[2] = mkx_ipc::profile::COLUMNS - 1;
                return self.duel_command(41);
            }
            if direction == Action::Right && col + 1 == p.columns.len() && start + col + 1 < p.total
            {
                self.matrix_pos[1] = row;
                self.matrix_pos[2] = 0;
                return self.duel_command(42);
            }
            let (r, j) = match direction {
                Action::Down => ((row + 1).min(p.rows.len() - 1), col),
                Action::Up if row == 0 => {
                    self.focus = Some(Section(4));
                    return Effect::Draw;
                }
                Action::Up => (row - 1, col),
                Action::Left => (row, col.saturating_sub(1)),
                Action::Right => (row, (col + 1).min(p.columns.len() - 1)),
                _ => return Effect::None,
            };
            let count = MATRIX_ROWS;
            self.matrix_pos = [
                self.matrix_pos[0].min(r).max((r + 1).saturating_sub(count)),
                r,
                j,
            ];
            self.focus = Some(MatrixCell(r, j));
            return Effect::Draw;
        }
        let n = self.hits.len();
        if n == 0 {
            return Effect::None;
        }
        // Suggestions form a temporary list above the archive.
        if let Some(field) = self.edit
            && self.query.hints != HintKind::None
            && !self.page.hints.is_empty()
        {
            let count = self.page.hints.len();
            if vertical
                && ((forward && self.focus == Some(Hint(count - 1)) && self.page.more_hints)
                    || (!forward && self.focus == Some(Hint(0)) && self.query.hint_offset > 0))
            {
                return self.move_hints(forward);
            }
            self.focus = Some(match self.focus {
                Some(Hint(i)) if forward && i + 1 < count => Hint(i + 1),
                Some(Hint(i)) if !forward && i > 0 => Hint(i - 1),
                Some(Hint(_)) => Edit(field),
                _ if forward => Hint(0),
                _ => Hint(count - 1),
            });
            return Effect::Draw;
        }
        if self.focus == Some(Track) && !vertical {
            let at = self
                .page
                .rows
                .iter()
                .position(|r| Some(r.id) == self.selected)
                .map_or(self.first, |i| self.page.offset + i);
            return self.seek(if forward {
                at + 9
            } else {
                at.saturating_sub(9)
            });
        }
        let mut next = None;
        if self.rival_picker()
            && vertical
            && let Some(data) = self.profile.roster.as_ref()
        {
            let count = data.rows.len();
            if forward
                && self.focus == Some(RivalHint(count - 1))
                && data.query.offset + count < data.total
                || !forward && self.focus == Some(RivalHint(0)) && data.query.offset > 0
            {
                return self.scroll_roster(forward);
            }
            self.focus = Some(match self.focus {
                Some(RivalHint(i)) if forward && i + 1 < count => RivalHint(i + 1),
                Some(RivalHint(i)) if !forward && i > 0 => RivalHint(i - 1),
                Some(RivalHint(_)) => Edit(6),
                _ if forward => RivalHint(0),
                _ => RivalHint(count - 1),
            });
            return Effect::Draw;
        }
        if self.picking()
            && vertical
            && let Some(p) = &self.profile.duel
            && !p.choices.is_empty()
        {
            let last = 19 + p.choices.len() as u8;
            if forward
                && self.focus == Some(DuelCmd(last))
                && p.query.offset + p.choices.len() < p.total
            {
                return self.duel_command(16);
            }
            if !forward && self.focus == Some(DuelCmd(20)) && p.query.offset > 0 {
                return self.duel_command(15);
            }
            self.focus = Some(match self.focus {
                Some(DuelCmd(i @ 20..=24)) if forward && i < last => DuelCmd(i + 1),
                Some(DuelCmd(i @ 21..=24)) if !forward => DuelCmd(i - 1),
                Some(DuelCmd(20..=24)) => Edit(7),
                _ if forward => DuelCmd(20),
                _ => DuelCmd(last),
            });
            return Effect::Draw;
        }
        if self.tab == 3
            && vertical
            && self.duel.is_none()
            && !self.choosing_period
            && !self.account_menu
            && !self.mode_menu
            && !self.rival_picker()
            && let Some(data) = self.profile.roster.as_deref()
            && let Some(t) = self.focus
            && let Some(i) = Self::roster_index(data, t)
        {
            if forward && i + 1 == data.rows.len() || !forward && i == 0 && data.query.offset > 0 {
                return self.scroll_roster(forward);
            }
            if (forward || i > 0) && !data.rows.is_empty() {
                let j = if forward { i + 1 } else { i - 1 };
                self.focus = Self::roster_target(data, j, t);
                return Effect::Draw;
            }
        }
        if self.account_menu || self.mode_menu || self.picking() || self.rival_picker() {
            let at = self.hits.iter().position(|(_, t)| Some(*t) == self.focus);
            self.focus = Some(
                self.hits[at.map_or(0, |i| {
                    if forward {
                        (i + 1) % n
                    } else {
                        (i + n - 1) % n
                    }
                })]
                .1,
            );
            return Effect::Draw;
        }
        if self.home() && vertical {
            let recent = !self.profile.recent.is_empty();
            let lower = self.profile.recent.len() > 5
                && profile::recent_slot(&self.profile.recent).is_none();
            next = match (self.focus, direction) {
                (Some(Tab(4)), Action::Down) if recent => Some(Recent(0)),
                (Some(Recent(i)), Action::Up) if lower && i >= 5 => Some(Recent(i - 5)),
                (Some(Recent(i)), Action::Down) if lower && i + 5 < self.profile.recent.len() => {
                    Some(Recent(i + 5))
                }
                (Some(Tab(4)), Action::Down) => Some(Resume),
                (Some(Recent(_)), Action::Up) => Some(Tab(4)),
                (Some(Recent(_)), Action::Down) => Some(FullProfile),
                (Some(FullProfile), Action::Up) if recent => {
                    Some(Recent(if lower { 5 } else { 0 }))
                }
                (Some(FullProfile | Resume | MineLeft), Action::Down)
                    if !self.samples.is_empty() =>
                {
                    return self.focus_latest(self.home_start);
                }
                (Some(LatestRow(0) | Star(0) | Watch(0) | Restore(0)), Action::Up) => {
                    Some(FullProfile)
                }
                (Some(LatestRow(i) | Star(i) | Watch(i) | Restore(i)), Action::Up) => {
                    return self.focus_latest(i - 1);
                }
                (Some(LatestRow(i) | Star(i) | Watch(i) | Restore(i)), Action::Down) => {
                    return self.focus_latest((i + 1).min(self.samples.len().saturating_sub(1)));
                }
                _ => None,
            };
        }
        if self.tab == 3
            && vertical
            && (self.roster.is_some()
                || self.duel.is_some()
                || self.sets_open
                || self.hits.iter().any(|(_, t)| matches!(t, Section(_))))
            && self.profile.position > 0
        {
            // Rows can disappear on expansion, period changes or a partial final page.
            // Keep the same column where possible, using only live controls.
            if let Some(([x, y, w, h], _)) =
                self.hits.iter().find(|(_, id)| Some(*id) == self.focus)
            {
                let (cx, cy) = (x + w / 2., y + h / 2.);
                next = self
                    .hits
                    .iter()
                    .filter_map(|([a, b, width, height], id)| {
                        let dy = b + height / 2. - cy;
                        (dy.abs() > 24. && (dy > 0.) == forward)
                            .then_some(((dy.abs() as i32, (a + width / 2. - cx).abs() as i32), *id))
                    })
                    .min_by_key(|(distance, _)| *distance)
                    .map(|(_, id)| id);
            }
        } else if self.tab == 3 && vertical {
            let switch = self
                .hits
                .iter()
                .find_map(|(_, target)| matches!(target, ProfileStep(_)).then_some(*target));
            let mode = (self.profile.position != 0).then_some(ProfileMode(self.profile_mode));
            next = match (self.focus, direction) {
                (Some(Tab(3)), Action::Down) => switch.or(mode),
                (Some(ProfileStep(_)), Action::Up) => Some(Tab(3)),
                (Some(ProfileStep(_)), Action::Down) => mode.or(Some(Tab(3))),
                (Some(ProfileMode(_) | Section(_)), Action::Up) => switch.or(Some(Tab(3))),
                (Some(ProfileMode(_) | Section(_)), Action::Down) => Some(Tab(3)),
                _ => None,
            };
        }
        if self.tab == 0 && self.card.is_none() && self.stats.is_none() && self.binding.is_none() {
            let start = self.first.saturating_sub(self.page.offset);
            let end = (start + ROWS).min(self.page.rows.len());
            let row = || {
                (start..end)
                    .find(|&i| Some(self.page.rows[i].id) == self.selected)
                    .unwrap_or(start)
            };
            next = match (self.focus, direction) {
                (Some(Tab(0)), Action::Up) if self.page.summary.is_some() => Some(HistoryPanel),
                (Some(HistoryPanel | ReturnStats | History), Action::Up) => Some(Tab(0)),
                (Some(HistoryPanel | ReturnStats | History), Action::Down) => {
                    Some(if !self.summary || self.page.summary.is_none() {
                        Edit(0)
                    } else if start < end {
                        Row(row())
                    } else {
                        Tab(0)
                    })
                }
                (Some(Tab(0)), Action::Up) => Some(Edit(0)),
                (Some(Tab(0)), Action::Down) => Some(if start < end {
                    Row(row())
                } else if self.summary && self.page.summary.is_some() {
                    HistoryPanel
                } else {
                    Edit(0)
                }),
                (Some(Edit(_)), Action::Up) if self.page.summary.is_some() => Some(HistoryPanel),
                (Some(Edit(_)), Action::Up) => Some(Tab(0)),
                (Some(Edit(_)), Action::Down) => Some(Favorites),
                (
                    Some(
                        Favorites | Groups | Recorded | MatchKind | Outcome | Sort | Perspective
                        | Clear,
                    ),
                    Action::Up,
                ) => Some(Edit(0)),
                (
                    Some(
                        Favorites | Groups | Recorded | MatchKind | Outcome | Sort | Perspective
                        | Clear,
                    ),
                    Action::Down,
                ) => Some(if start < end { Row(row()) } else { Tab(0) }),
                (Some(Row(i)), Action::Right) if self.passive => Some(Row(i)),
                (Some(Row(i)), Action::Right) => Some(
                    if self
                        .page
                        .rows
                        .get(i)
                        .is_some_and(|r| r.status.is_empty() && r.badge.is_empty())
                    {
                        Star(i)
                    } else {
                        Row(i)
                    },
                ),
                (Some(MineLeft), Action::Down) => Some(Row(row())),
                (Some(MineLeft), Action::Up) => Some(Tab(0)),
                (Some(Star(i)), Action::Left) => Some(Row(i)),
                (Some(Row(_)), Action::Left) => Some(Tab(0)),
                (Some(Star(i)), Action::Right) => Some(Row(i)),
                (Some(Row(i) | Star(i)), _) if vertical => {
                    let absolute = self.page.offset + i;
                    if !forward && absolute == 0 {
                        Some(if self.passive { Tab(0) } else { MineLeft })
                    } else if forward && absolute + 1 >= self.page.total {
                        Some(if !self.passive && self.page.waiting {
                            Cancel
                        } else {
                            Tab(0)
                        })
                    } else {
                        let dest = if forward { absolute + 1 } else { absolute - 1 };
                        self.selected = dest
                            .checked_sub(self.page.offset)
                            .and_then(|i| self.page.rows.get(i))
                            .map(|r| r.id);
                        self.focus = Some(Row(dest.saturating_sub(self.page.offset)));
                        if dest < self.first || dest >= self.first + ROWS {
                            let effect = self.scroll(forward);
                            if matches!(effect, Effect::Request(_)) {
                                self.pending_row = Some(dest);
                                self.focus = None;
                            }
                            return effect;
                        }
                        return Effect::Draw;
                    }
                }
                _ => None,
            };
        }
        if self.page.detail.is_some() && self.card.is_none() && self.stats.is_none() {
            if matches!(next, Some(Tab(_))) {
                next = Some(
                    if self.page.detail.as_ref().is_some_and(|d| d.hill.is_some()) {
                        HillPanel
                    } else {
                        Fighters(false)
                    },
                );
            }
            if vertical
                && matches!(
                    self.focus,
                    Some(
                        Fighters(_)
                            | ClearScope(_)
                            | ResetHill
                            | HillPanel
                            | LeaveSet
                            | AllGames
                            | StepSet(_)
                            | ToGame(_)
                    )
                )
            {
                next = Some(Row(self.first.saturating_sub(self.page.offset)));
            }
        }
        if self.tab == 3 {
            next = next.filter(|n| self.hits.iter().any(|(_, t)| t == n));
        }
        self.focus = next.or_else(|| {
            let pos = self.hits.iter().position(|(_, t)| Some(*t) == self.focus);
            let i = if forward {
                pos.map_or(0, |i| (i + 1) % n)
            } else {
                (pos.unwrap_or(0) + n - 1) % n
            };
            Some(self.hits[i].1)
        });
        if self.tab == 0
            && let Some(Row(i) | Star(i)) = self.focus
        {
            self.selected = self.page.rows.get(i).map(|r| r.id);
        }
        Effect::Draw
    }

    fn remember_duel(&mut self) {
        if let Some(d) = self.duel.as_ref().filter(|d| d.grid.is_none()) {
            self.saved_duel = d.criteria();
        }
    }

    fn select_section(&mut self, k: u8) {
        self.remember_duel();
        self.featured_portrait = None;
        self.focus = Some(Target::Section(k));
        self.choosing_period = false;
        self.mode_menu = false;
        self.opponent_search.clear();
        self.scrolling_row = None;
        self.samples.clear();
        self.sample_start = 0;
        self.sets_open = k == 5;
        self.profile_filters = false;
        self.boards = k == 7;
        self.interval = None;
        self.roster = match k {
            1 | 2 | 6 => Some(RosterQuery {
                source: match k {
                    1 => 0,
                    2 => 5,
                    _ => 1 + self.profile_mode as u8,
                },
                ..Default::default()
            }),
            _ => None,
        };
        self.duel = match k {
            3 => Some(self.saved_duel.clone()),
            4 => Some(DuelQuery::matrix()),
            _ => None,
        };
        self.matrix_pos = [0; 3];
        self.duel_origin = None;
        self.profile.duel = None;
        self.profile.roster = None;
    }
    fn picking(&self) -> bool {
        self.tab == 3 && self.duel.as_ref().is_some_and(|d| d.field != 0)
    }

    fn duel_command(&mut self, cmd: u8) -> Effect {
        if cmd == 98 {
            self.remember_duel();
            self.sample_start = 0;
            self.samples.clear();
            self.edit = None;
            self.duel = None;
            self.focus = self.duel_origin.take().or(Some(Target::Section(0)));
        } else {
            let Some(p) = self.profile.duel.as_deref() else {
                return Effect::None;
            };
            let Some(q) = p.changed(cmd) else {
                return Effect::None;
            };
            if !matches!(cmd, 1..=3 | 11..=13 | 15..=16) {
                self.sample_start = 0;
                self.samples.clear();
            }
            if cmd == 40 {
                self.matrix_pos = [0; 3];
            }
            self.edit = None;
            self.focus = Some(match cmd {
                1..=3 => {
                    self.edit = Some(7);
                    Target::Edit(7)
                }
                11 | 20..=24 => Target::DuelCmd(p.query.field),
                4..=6 => Target::DuelCmd(cmd - 3),
                10 => Target::DuelCmd(1),
                15 | 16 => {
                    self.edit = Some(7);
                    self.focus.unwrap_or(Target::Edit(7))
                }
                12 | 13 => {
                    self.edit = Some(7);
                    Target::DuelCmd(20)
                }
                40..=43 if q.matrix_page().is_some() => {
                    Target::MatrixCell(self.matrix_pos[1], self.matrix_pos[2])
                }
                43 => Target::DuelCmd(40),
                _ => Target::DuelCmd(cmd),
            });
            self.duel = Some(q);
        }
        Effect::Request(self.refresh_action())
    }

    fn discard_draft(&mut self) {
        if self.date_draft.take().is_some() {
            self.feedback.validate_date(None, Instant::now());
        }
    }

    fn scope_refresh(&mut self, field: u8) -> Effect {
        self.focus = Some(Target::Edit(field));
        if field == 8 {
            self.sample_start = 0;
            Effect::Request(self.refresh_action())
        } else {
            self.selected = None;
            self.query.anchor = None;
            self.refresh()
        }
    }

    fn edit_char(&mut self, c: char) -> Effect {
        let Some(field) = self.edit else {
            return Effect::None;
        };
        let q = &mut self.query;
        q.hint_offset = 0;
        let s = match field {
            0 => &mut q.player,
            1 => {
                q.fighter_key.clear();
                &mut q.fighter
            }
            7 => match &mut self.duel {
                Some(d) => &mut d.search,
                None => return Effect::None,
            },
            6 => &mut self.opponent_search,
            8 => &mut self.set_search,
            9 => &mut q.hill_player,
            10 => &mut q.hill_fighter,
            4 | 5 => &mut self.dates[usize::from(field - 4)],
            2 | 3 => {
                let draft = self
                    .date_draft
                    .get_or_insert_with(|| [q.from.clone(), q.until.clone()]);
                &mut draft[usize::from(field - 2)]
            }
            _ => return Effect::None,
        };
        if c == '\u{8}' {
            s.pop();
        } else if !c.is_control()
            && ((field < 2 || (6..=10).contains(&field)) && s.chars().count() < 64
                || (2..=5).contains(&field) && s.len() < 10 && (c.is_ascii_digit() || c == '.'))
        {
            s.push(c);
        } else {
            return Effect::None;
        }
        match field {
            0 => self.player_key.clear(),
            8 => self.set_key.clear(),
            9 => self.hill_key.clear(),
            _ => {}
        }
        if (2..=3).contains(&field)
            && let Some([from, until]) = &self.date_draft
        {
            self.focus = Some(Target::Edit(field));
            let error = mkx_archive::search::filter_days(from, until, self.page.english).err();
            self.feedback.validate_date(error, Instant::now());
            if error.is_some() {
                return Effect::Draw;
            }
            if *from == q.from && *until == q.until {
                self.date_draft = None;
                return Effect::Draw;
            }
            if let Some([from, until]) = self.date_draft.take() {
                q.from = from;
                q.until = until;
            }
            return self.refresh();
        }
        if field == 7 {
            self.focus = Some(Target::Edit(7));
            if let Some(d) = &mut self.duel {
                d.offset = 0;
            }
            Effect::Request(self.refresh_action())
        } else if field == 6 {
            self.focus = Some(Target::Edit(6));
            if let Some(q) = &mut self.roster {
                q.selected = None;
                q.offset = 0;
            }
            Effect::Request(self.refresh_action())
        } else if field >= 8 {
            self.scope_refresh(field)
        } else if field >= 4 {
            Effect::Draw
        } else {
            self.focus = Some(Target::Edit(field));
            self.refresh()
        }
    }
    pub(super) fn input(&mut self, input: Input) -> Effect {
        if self.passive && matches!(input, Input::Help) {
            return Effect::None;
        }
        use Target::*;
        if self
            .feedback
            .intercept(input, &mut self.pointer, Instant::now())
        {
            return Effect::Draw;
        }
        if self.help {
            let close = match input {
                Input::Help | Input::Key(Action::Dismiss | Action::Accept) => true,
                Input::Pointer(x, y, click) => {
                    self.pointer = Some([x, y]);
                    click
                        && self
                            .hits
                            .iter()
                            .any(|(r, t)| *t == Close && contains(*r, x, y))
                }
                _ => return Effect::None,
            };
            if close {
                if self.standalone {
                    return Effect::Control(EXIT);
                }
                self.help = false;
            }
            return Effect::Draw;
        }
        if self.query.hints != HintKind::None && self.edit.is_some() && !self.page.hints.is_empty()
        {
            match input {
                Input::Pointer(x, y, true)
                    if !self.hits.iter().any(|(r, _)| contains(*r, x, y)) =>
                {
                    self.focus = self.edit.take().map(Edit);
                    self.query.hints = HintKind::None;
                    self.query.hint_offset = 0;
                    return Effect::Draw;
                }
                Input::Scroll(down) => return self.move_hints(down),
                Input::Key(Action::Accept) if self.focus == self.edit.map(Edit) => {
                    self.focus = Some(Hint(0));
                }
                _ => {}
            }
        }
        if self.rival_picker() {
            match input {
                Input::Pointer(x, y, true)
                    if !self.hits.iter().any(|(r, _)| contains(*r, x, y)) =>
                {
                    self.edit = None;
                    self.focus = Some(Edit(6));
                    return Effect::Draw;
                }
                Input::Scroll(down) => {
                    return self.navigate(if down { Action::Down } else { Action::Up });
                }
                Input::Key(Action::Accept)
                    if self.focus == Some(Edit(6))
                        && self.hits.iter().any(|(_, t)| *t == RivalHint(0)) =>
                {
                    self.focus = Some(RivalHint(0));
                }
                _ => {}
            }
        }
        if self.picking() && !self.account_menu {
            match input {
                Input::Key(Action::Dismiss) => return self.duel_command(11),
                Input::Pointer(x, y, true)
                    if !self.hits.iter().any(|(r, _)| contains(*r, x, y)) =>
                {
                    return self.duel_command(11);
                }
                Input::Key(Action::Columns(next)) => {
                    return self.duel_command(if next { 13 } else { 12 });
                }
                Input::Scroll(next) => return self.duel_command(if next { 16 } else { 15 }),
                Input::Key(Action::Accept) if self.focus == Some(Edit(7)) => {
                    if self
                        .profile
                        .duel
                        .as_ref()
                        .is_none_or(|p| p.choices.is_empty())
                    {
                        return Effect::None;
                    }
                    return self.duel_command(20);
                }
                _ => {}
            }
        }
        if self.account_menu || self.mode_menu {
            let close = match input {
                Input::Key(Action::Dismiss) => true,
                Input::Pointer(x, y, true) => !self.hits.iter().any(|(r, _)| contains(*r, x, y)),
                Input::Scroll(_) | Input::Char(_) => return Effect::None,
                _ => false,
            };
            if close {
                if self.mode_menu {
                    self.mode_menu = false;
                    self.focus = Some(if self.tab == 0 { MatchKind } else { ChooseMode });
                    return Effect::Draw;
                }
                self.account_menu = false;
                self.focus = Some(if self.picker_from_body {
                    OpenAccounts
                } else {
                    Account
                });
                self.picker_from_body = false;
                return Effect::Draw;
            }
        }
        if matches!(input, Input::Help) {
            self.help = true;
            return Effect::Draw;
        }
        if let Some(text) = &mut self.jump {
            match input {
                Input::Char(c) if c.is_ascii_digit() && text.len() < 8 => {
                    text.push(c);
                    return Effect::Draw;
                }
                Input::Char('\u{8}') => {
                    text.pop();
                    return Effect::Draw;
                }
                Input::Key(Action::Dismiss) => {
                    self.jump = None;
                    return Effect::Draw;
                }
                Input::Key(Action::Accept) => {
                    let Ok(n) = text.parse::<usize>() else {
                        return Effect::None;
                    };
                    if n == 0 || n > self.page.total {
                        return Effect::None;
                    }
                    self.jump = None;
                    return self.seek(n - 1);
                }
                Input::Pointer(_, _, true) => self.jump = None,
                Input::Pointer(_, _, false) => {}
                _ => return Effect::None,
            }
        }
        let target = match input {
            Input::Scroll(down)
                if (self.tab == 3 || self.home())
                    && !self.samples.is_empty()
                    && !self.choosing_period =>
            {
                PreviewScroll(down)
            }
            Input::Key(Action::Columns(next)) => {
                if self.tab == 3
                    && self
                        .duel
                        .as_ref()
                        .is_some_and(|q| q.matrix_page().is_some())
                    && !self.unapplied()
                    && !self.profile.loading
                {
                    return self.duel_command(if next { 42 } else { 41 });
                }
                return Effect::None;
            }
            Input::Scroll(down)
                if self.tab == 3
                    && self
                        .duel
                        .as_ref()
                        .is_some_and(|q| q.matrix_page().is_some()) =>
            {
                return self.matrix_scroll(down);
            }
            Input::Scroll(down)
                if self.tab == 3
                    && self.duel.is_none()
                    && self.roster.is_some()
                    && !self.choosing_period =>
            {
                return self.scroll_roster(down);
            }
            Input::Scroll(down) if self.stats.is_some() => {
                let start = self.stats.unwrap_or_default();
                let len = self
                    .page
                    .detail
                    .as_ref()
                    .map_or(0, |d| d.fighters[0].len().max(d.fighters[1].len()));
                self.stats = Some(if down {
                    (start + 1).min(len.saturating_sub(6))
                } else {
                    start.saturating_sub(1)
                });
                return Effect::Draw;
            }
            Input::Char(c) => return self.edit_char(c),
            Input::Scroll(down) if self.tab == 0 && self.card.is_none() => {
                return self.scroll(down);
            }
            Input::Pointer(x, y, click) => {
                self.pointer = Some([x, y]);
                let hit = self
                    .hits
                    .iter()
                    .rev()
                    .find(|(rect, _)| contains(*rect, x, y))
                    .map(|(_, t)| *t);
                // An incidental pointer move during date entry must not turn
                // Enter into a click on a row action, favorite or Clear.
                if matches!(self.edit, Some(2 | 3)) && (!click || hit.is_none()) {
                    self.focus = self.edit.map(Edit);
                    return Effect::Draw;
                }
                // Crossing empty space must not cancel the keyboard/pad selection.
                if hit.is_some() || click {
                    self.focus = hit;
                }
                if !click {
                    return Effect::Draw;
                }
                let Some(t) = hit else {
                    return Effect::Draw;
                };
                t
            }
            Input::Key(Action::Dismiss) => {
                if self.choosing_period {
                    self.choosing_period = false;
                    self.edit = None;
                    let t = &self.profile.trend;
                    self.dates = [t.from.clone(), t.until.clone()];
                    self.custom = t.preset == 6;
                    self.focus = Some(ChoosePeriod);
                    return Effect::Draw;
                }
                if let Some(original) = self.binding.take() {
                    self.focus = Some(original);
                    return Effect::Draw;
                }
                if let Some(field) = self.edit.take() {
                    self.discard_draft();
                    self.focus = Some(Edit(field));
                    self.query.hints = HintKind::None;
                    return Effect::Draw;
                }
                if self.stats.take().is_some() {
                    self.focus = Some(Fighters(self.stats_right));
                    return Effect::Draw;
                }
                if self.leave_recent() {
                    return Effect::Request(self.refresh_action());
                }
                if self.sample_return
                    && self.card.is_some()
                    && self.query.group.is_none()
                    && self.leave_stats()
                {
                    return Effect::Request(self.refresh_action());
                }
                if let Some(id) = self.card.take() {
                    self.focus = self
                        .page
                        .rows
                        .iter()
                        .position(|r| r.id == id)
                        .map(Target::Row);
                    return Effect::Draw;
                }
                if self.page.detail.is_some() {
                    return self.leave_set();
                }
                if self.leave_stats() {
                    return Effect::Request(self.refresh_action());
                }
                if self.tab == 3
                    && let Some(d) = &self.duel
                {
                    return self.duel_command(if d.field != 0 {
                        11
                    } else if d.nested() {
                        43
                    } else {
                        98
                    });
                }
                if self.tab == 3
                    && let Some(q) = self.roster
                {
                    if q.against.is_some() {
                        self.focus = Some(Edit(6));
                        self.roster = Some(q.opponent_list());
                        return Effect::Request(self.refresh_action());
                    }
                    self.select_section(0);
                    return Effect::Request(self.refresh_action());
                }
                if self.tab == 3 && (self.sets_open || self.boards) {
                    self.select_section(0);
                    return Effect::Request(self.refresh_action());
                }
                Close
            }
            Input::Key(Action::Accept) => {
                if matches!(self.edit, Some(2 | 3)) && self.feedback.invalid_date() {
                    self.focus = self.edit.map(Edit);
                    self.feedback.remind_date(Instant::now());
                    return Effect::Draw;
                }
                if self.edit.is_some() && self.focus == self.edit.map(Edit) {
                    self.discard_draft();
                    self.edit = None;
                    self.query.hints = HintKind::None;
                    return Effect::Draw;
                }
                let Some(t) = self.focus else {
                    return Effect::None;
                };
                if !self.hits.iter().any(|(_, target)| *target == t) {
                    return Effect::None;
                }
                t
            }
            Input::Key(direction) => return self.navigate(direction),
            _ => return Effect::None,
        };
        if !self.accepts(target) {
            return Effect::None;
        }
        let field = self.edit.take();
        if !matches!(target, Edit(2 | 3)) {
            self.discard_draft();
        }
        self.query.hints = HintKind::None;
        self.query.hint_offset = 0;
        let original_target = target;
        let target = match target {
            Account if self.passive => FullProfile,
            ToGameTab if self.passive => Close,
            Account if self.page.account_avatar.is_none() && self.page.account_label.is_empty() => {
                FullProfile
            }
            ToGameTab => Tab(4),
            LauncherStats => Section(0),
            MkxStats => Section(6),
            PeriodHistory => Metric(0),
            v => v,
        };
        match target {
            PreviewScroll(down) if self.home() => {
                self.home_start = if down {
                    (self.home_start + 1).min(self.samples.len().saturating_sub(HOME_ROWS))
                } else {
                    self.home_start.saturating_sub(1)
                };
                if let Some(LatestRow(i) | Star(i) | Watch(i) | Restore(i)) = self.focus
                    && !(self.home_start..self.home_start + HOME_ROWS).contains(&i)
                {
                    self.focus = Some(LatestRow(
                        i.clamp(self.home_start, self.home_start + HOME_ROWS - 1),
                    ));
                }
                return Effect::Draw;
            }
            PreviewScroll(down) => {
                self.sample_start = if down {
                    (self.sample_start + 1)
                        .min(self.samples.len().saturating_sub(self.sample_count()))
                } else {
                    self.sample_start.saturating_sub(1)
                };
            }
            ChoosePeriod => {
                self.choosing_period = true;
                self.focus = Some(Period(self.profile.trend.preset));
            }
            Section(k) => {
                self.select_section(k);
                self.focus = Some(target);
                return Effect::Request(self.refresh_action());
            }
            LauncherStats | MkxStats | PeriodHistory => unreachable!(),
            Insight(i) => {
                let Some(v) = self.profile.insights.get(i).filter(|v| !v.name.is_empty()) else {
                    return Effect::None;
                };
                self.duel = Some(DuelQuery {
                    picks: v.picks,
                    against: v.rival,
                    ..Default::default()
                });
                self.duel_origin = Some(target);
                self.focus = Some(DuelCmd(1));
                return Effect::Request(self.refresh_action());
            }
            NextReplay => {
                self.summary = true;
                self.tab = 0;
                self.focus = Some(Tab(0));
            }
            Featured(i) => {
                let Some(&key) = self
                    .profile
                    .featured
                    .get(i)
                    .filter(|_| !self.profile.loading)
                else {
                    return Effect::None;
                };
                self.leave_stats();
                self.tab = 3;
                self.select_section(1);
                if key == 0 {
                    self.profile_mode = 0;
                    self.featured_portrait = self.profile.top.get(i).map(|p| p.portrait);
                    self.roster = Some(RosterQuery {
                        source: 1,
                        ..Default::default()
                    });
                    self.focus = Some(Section(6));
                } else {
                    self.roster = Some(RosterQuery {
                        reveal: true,
                        expanded: Some(key),
                        ..Default::default()
                    });
                    self.focus = Some(RosterCmd(RosterAction::Expand(key)));
                    if self.profile.trend.preset != 0 {
                        return Effect::Request(Command::Period {
                            generation: self.profile.generation,
                            preset: 0,
                            from: String::new(),
                            until: String::new(),
                        });
                    }
                }
                return Effect::Request(self.refresh_action());
            }
            Account | OpenAccounts => {
                self.picker_from_body = target == OpenAccounts;
                self.account_menu = !self.account_menu;
                if let Some(cmd) = self.single_account() {
                    return Effect::Request(cmd);
                }
                self.focus = Some(if self.account_menu {
                    Self::selected_account(&self.profile)
                } else {
                    Account
                });
                return Effect::Request(self.refresh_action());
            }
            Recent(i) => return self.focus_latest(i),
            LatestRow(i) => {
                let Some(row) = self.profile.recent.get(i) else {
                    return Effect::None;
                };
                self.home_selected = self.samples.get(i).map(|r| r.id);
                self.recent_card = Some((row.id, target, Box::new(std::mem::take(&mut self.page))));
                self.tab = 0;
                self.focus = None;
                return Effect::Request(Command::Browse);
            }
            Resume => return Effect::Control(EXIT),
            ReadRow(_) => return Effect::None,
            RivalHint(i) => {
                let Some(data) = self.profile.roster.as_deref() else {
                    return Effect::None;
                };
                let Some(name) = data.rows.get(i).map(|r| r.fighter.name.clone()) else {
                    return Effect::None;
                };
                let q = data.next_query(RosterAction::Pick(i));
                if q.selected.is_none() {
                    return Effect::None;
                }
                self.roster = Some(q);
                self.opponent_search = name;
                self.focus = Some(DuelName(0));
                return Effect::Request(self.refresh_action());
            }
            ClearRival => {
                self.opponent_search.clear();
                if let Some(q) = &mut self.roster {
                    q.selected = None;
                }
                self.focus = Some(Edit(6));
                if let Some(q) = &mut self.roster {
                    q.offset = 0;
                }
                return Effect::Request(self.refresh_action());
            }
            MatrixScroll(down) => return self.matrix_scroll(down),
            MatrixCell(r, col) => {
                let Some(q) = self
                    .profile
                    .duel
                    .as_deref()
                    .and_then(|d| d.select_pair(r, col))
                else {
                    return Effect::None;
                };
                self.matrix_pos[1] = r;
                self.matrix_pos[2] = col;
                self.duel = Some(q);
                self.focus = Some(DuelCmd(43));
                return Effect::Request(self.refresh_action());
            }
            DuelOpen(i) | DuelName(i) => {
                let Some(q) = self
                    .profile
                    .roster
                    .as_deref()
                    .and_then(|r| DuelQuery::from_row(r, i))
                else {
                    return Effect::None;
                };
                self.duel = Some(q);
                self.duel_origin = Some(target);
                self.focus = Some(DuelCmd(1));
                return Effect::Request(self.refresh_action());
            }
            DuelCmd(cmd) => return self.duel_command(cmd),
            RosterCmd(action) => {
                if matches!(action, RosterAction::Source(_)) {
                    self.featured_portrait = None;
                }
                let Some(data) = self.profile.roster.as_deref() else {
                    return Effect::None;
                };
                match action {
                    RosterAction::Compare(_) if self.unapplied() || self.profile.loading => {
                        return Effect::None;
                    }
                    RosterAction::Compare(_) => self.focus = Some(Metric(0)),
                    RosterAction::BackToList => self.focus = Some(Edit(6)),
                    _ => {}
                }
                self.roster = Some(data.next_query(action));
                return Effect::Request(self.refresh_action());
            }
            Period(preset) => {
                self.custom = preset == 6;
                if !self.custom {
                    return self.set_period(preset);
                }
            }
            ApplyDates => return self.set_period(6),
            Chart(counts) => {
                self.counts = counts;
                self.interval = None;
                self.focus = Some(Chart(!counts));
            }
            Metric(k) => {
                if self.unapplied()
                    || self.profile.loading
                    || !(k == 240
                        && self.duel.is_some()
                        && self.profile.duel.as_ref().is_some_and(|p| p.enabled)
                        || self.profile.trend.metric(k).is_some_and(|m| m.enabled)
                        || self.roster.is_some()
                            && self.profile.roster.as_ref().is_some_and(|r| {
                                matches!(r.query.source, 0 | 5)
                                    && r.rows.iter().any(|row| row.key == k)
                            }))
                {
                    return Effect::None;
                }
                self.previous = Some(BrowseState {
                    query: std::mem::take(&mut self.query),
                    player_key: std::mem::take(&mut self.player_key),
                    first: self.first,
                    selected: self.selected,
                    focus: original_target,
                    caption: self.history_caption(k),
                });
                let mut key = k;
                if k == 240
                    && let Some(d) = &self.duel
                {
                    self.query.picks = d.picks;
                    self.query.against = d.against;
                    key = d.outcome;
                } else if self.roster.is_some()
                    && let Some(page) = &self.profile.roster
                {
                    self.query.against = page.query.against;
                    if let Some(row) = page.rows.iter().find(|r| r.key == k)
                        && row.opponent.is_some()
                    {
                        self.query.against = row.opponent;
                        key = 0;
                    }
                }
                if key == mkx_ipc::profile::SETS {
                    self.query.player.clone_from(&self.set_search);
                    self.player_key.clone_from(&self.set_key);
                }
                self.summary = true;
                self.query.segment = Some((self.profile.generation, key));
                self.selected = None;
                self.tab = 0;
                self.focus = Some(ReturnStats);
                return self.refresh();
            }
            HistoryPanel => {
                if self.page.summary.is_some() {
                    self.summary = !self.summary;
                }
                return Effect::Draw;
            }
            ReturnStats => {
                self.leave_stats();
                return Effect::Request(self.refresh_action());
            }
            FullProfile | History | Tab(_) | ToGameTab => {
                self.leave_stats();
                self.account_menu = false;
                let t = match target {
                    Tab(t) => t,
                    FullProfile => 3,
                    _ => 0,
                };
                self.focus = Some(Tab(t));
                let previous = self.tab;
                self.tab = t;
                if target == FullProfile {
                    self.select_section(0);
                }
                if t == 0 {
                    self.summary = true;
                }
                self.card = None;
                if matches!(t, 3 | 4) || matches!(previous, 3 | 4) {
                    return Effect::Request(self.refresh_action());
                }
            }
            ProfileStep(step) => {
                let step = if step >= 2
                    && self
                        .profile
                        .accounts
                        .get((step - 2) as usize)
                        .is_some_and(|a| a.selected)
                {
                    0
                } else {
                    step
                };
                if self.account_menu {
                    self.leave_stats();
                    self.account_menu = false;
                    self.tab = 3;
                    self.select_section(0);
                    self.focus = Some(Tab(3));
                }
                return Effect::Request(Command::Profile {
                    generation: self.profile.generation,
                    step,
                });
            }
            ChooseMode => {
                self.mode_menu = true;
                self.focus = Some(ProfileMode(self.profile_mode));
            }
            ProfileMode(mode) => {
                if self.mode_menu {
                    self.mode_menu = false;
                    self.focus = Some(ChooseMode);
                }
                self.profile_mode = mode;
                if self.roster.is_some_and(|q| (1..=3).contains(&q.source)) {
                    self.roster = Some(RosterQuery {
                        source: mode as u8 + 1,
                        ..Default::default()
                    });
                    return Effect::Request(self.refresh_action());
                }
            }
            Close => return Effect::Control(EXIT),
            MineLeft => return Effect::Request(Command::MineLeft(!self.page.mine_left)),
            Groups => {
                self.query.anchor = self
                    .last_match
                    .filter(|(id, _)| Some(*id) == self.selected)
                    .map(|(_, m)| m)
                    .or(self.selected);
                return Effect::Request(Command::Group(!self.page.grouped));
            }
            Fighters(right) => {
                self.stats_right = right;
                self.stats = Some(0);
                self.focus = Some(Back);
            }
            StatsPage(down) => return self.input(Input::Scroll(down)),
            HillPanel => {
                self.hill_filters = !self.hill_filters;
                return Effect::Draw;
            }
            ProfilePanel => {
                self.profile_filters = !self.profile_filters;
                return Effect::Draw;
            }
            ResetSets | ClearScope(8) => {
                self.set_search.clear();
                self.set_key.clear();
                self.samples.clear();
                return self.scope_refresh(8);
            }
            ResetHill => {
                self.query.hill_player.clear();
                self.hill_key.clear();
                self.query.hill_fighter.clear();
                return self.scope_refresh(9);
            }
            ClearScope(field) => {
                match field {
                    9 => {
                        self.query.hill_player.clear();
                        self.hill_key.clear();
                    }
                    10 => self.query.hill_fighter.clear(),
                    _ => return Effect::None,
                }
                return self.scope_refresh(field);
            }
            AllGames => {
                self.query.hill_player.clear();
                self.hill_key.clear();
                self.query.hill_fighter.clear();
                self.hill_filters = false;
                if !self.query.all {
                    self.last_hit = self.selected;
                }
                self.query.all = !self.query.all;
                self.query.anchor = if !self.query.all
                    && !self
                        .page
                        .rows
                        .iter()
                        .any(|r| Some(r.id) == self.selected && r.found)
                {
                    self.last_hit
                } else {
                    self.selected
                };
                self.query.offset = 0;
                self.first = 0;
                self.selected = None;
                self.focus = None;
                return Effect::Request(Command::Browse);
            }
            LeaveSet => return self.leave_set(),
            StepSet(forward) => {
                let pos = self
                    .page
                    .rows
                    .iter()
                    .position(|r| Some(r.id) == self.selected)
                    .map_or(self.first, |i| i + self.page.offset);
                return self.seek(if forward {
                    pos + 1
                } else {
                    pos.saturating_sub(1)
                });
            }
            Jump => self.jump = Some(String::new()),
            Track => {
                if let Some([x, _]) = self.pointer {
                    let n = (((x - 580.) / 740.).clamp(0., 1.)
                        * (self.page.total.saturating_sub(1)) as f32)
                        .round();
                    return self.seek(n as usize);
                }
                return Effect::None;
            }
            ToGame(pos) => return self.seek(pos),
            Back => {
                if self.sample_return && self.query.group.is_none() && self.leave_stats() {
                    return Effect::Request(self.refresh_action());
                }
                if self.leave_recent() {
                    return Effect::Request(self.refresh_action());
                }
                if self.stats.take().is_some() {
                    self.focus = Some(Fighters(self.stats_right));
                    return Effect::Draw;
                }
                self.card = None;
                self.focus = self
                    .page
                    .rows
                    .iter()
                    .position(|r| Some(r.id) == self.selected)
                    .map(Row);
            }
            Edit(n) => {
                self.query.hint_offset = 0;
                self.edit = Some(n);
                if n == 6
                    && let Some(q) = &mut self.roster
                    && q.offset != 0
                {
                    q.offset = 0;
                    return Effect::Request(self.refresh_action());
                }
                if (8..=10).contains(&n) {
                    self.query.hints = if n == 10 {
                        HintKind::Fighters
                    } else {
                        HintKind::Players
                    };
                    return Effect::Request(self.refresh_action());
                }
                if n >= 4 {
                    return Effect::Draw;
                }
                self.query.hints = match n {
                    0 => HintKind::Players,
                    1 => HintKind::Fighters,
                    _ => HintKind::None,
                };
                return Effect::Request(Command::Browse);
            }
            Hint(i) => {
                let Some(h) = self.page.hints.get(i) else {
                    return Effect::None;
                };
                self.focus = field.map(Edit);
                if let Some(index @ 8..=10) = field {
                    match index {
                        8 => {
                            self.set_key.clone_from(&h.key);
                            self.set_search.clone_from(&h.latest);
                        }
                        9 => {
                            self.hill_key.clone_from(&h.key);
                            self.query.hill_player.clone_from(&h.latest);
                        }
                        _ => self.query.hill_fighter.clone_from(&h.label),
                    }
                    return self.scope_refresh(index);
                }
                if field == Some(0) {
                    self.player_key.clone_from(&h.key);
                    self.query.player.clone_from(&h.latest);
                } else {
                    self.query.fighter = h.label.clone();
                    self.query.fighter_key = h.key.clone();
                }
                return self.refresh();
            }
            Recorded => {
                self.query.recorded ^= true;
                return self.refresh();
            }
            Favorites => {
                self.query.favorites ^= true;
                return self.refresh();
            }
            Sort => {
                self.query.oldest_first ^= true;
                return self.refresh();
            }
            MatchKind => {
                self.mode_menu = true;
                self.focus = Some(PickKind(self.query.kind as usize));
            }
            PickKind(kind) => {
                self.mode_menu = false;
                self.focus = Some(MatchKind);
                self.query.kind = kind as i32;
                return self.refresh();
            }
            Outcome => {
                self.query.outcome = (self.query.outcome + 1) % 6;
                return self.refresh();
            }
            Perspective => {
                self.query.perspective = (self.query.perspective + 1) % 4;
                return self.refresh();
            }
            Clear => {
                self.player_key.clear();
                self.focus = Some(Edit(0));
                self.query = Query {
                    segment: self.query.segment,
                    against: self.query.against,
                    picks: self.query.picks,
                    ..Default::default()
                };
                return self.refresh();
            }
            Row(i) => {
                if self.tab == 3 {
                    if !self.sets_open && self.duel.is_none() {
                        return Effect::None;
                    }
                    if self.profile.loading || self.unapplied() || i >= self.samples.len() {
                        return Effect::None;
                    }
                    self.previous = Some(BrowseState {
                        query: std::mem::take(&mut self.query),
                        player_key: std::mem::take(&mut self.player_key),
                        first: self.first,
                        selected: self.selected,
                        focus: target,
                        caption: self.history_caption(if self.sets_open {
                            mkx_ipc::profile::SETS
                        } else {
                            240
                        }),
                    });
                    self.query.segment = Some((
                        self.profile.generation,
                        if self.sets_open {
                            self.query.player.clone_from(&self.set_search);
                            self.player_key.clone_from(&self.set_key);
                            mkx_ipc::profile::SETS
                        } else {
                            let d = self.duel.as_ref().unwrap();
                            self.query.picks = d.picks;
                            self.query.against = d.against;
                            d.outcome
                        },
                    ));
                    self.sample_return = true;
                    self.tab = 0;
                    self.first = 0;
                    self.page.offset = 0;
                    self.page.detail = None;
                    self.page.total = self.samples.len();
                    self.page.rows.clone_from(&self.samples);
                }
                if let Some(r) = self.page.rows.get(i)
                    && !r.badge.is_empty()
                {
                    self.library = Some((self.first, self.query.offset, r.id));
                    self.query.group = Some(r.id);
                    self.query.hill_player.clear();
                    self.hill_key.clear();
                    self.query.hill_fighter.clear();
                    self.hill_filters = false;
                    self.last_hit = None;
                    self.query.anchor = None;
                    self.query.all = false;
                    self.selected = None;
                    self.focus = None;
                    return self.refresh();
                }
                self.card = self.page.rows.get(i).map(|r| r.id);
                self.selected = self.card;
                self.focus = Some(match self.page.rows.get(i) {
                    _ if self.passive => Back,
                    Some(r) if !self.page.waiting && r.restorable => Restore(i),
                    Some(r) if !self.page.waiting && r.status.is_empty() => Watch(i),
                    _ => Back,
                });
            }
            Restore(i) => {
                if !self.page.waiting
                    && let Some(row) = (if self.tab == 3 || self.home() {
                        &self.samples
                    } else {
                        &self.page.rows
                    })
                    .get(i)
                    && row.restorable
                    && self.card.is_none_or(|id| id == row.id)
                    && row.badge.is_empty()
                {
                    return Effect::Request(Command::Restore(row.id));
                }
                return Effect::None;
            }
            Star(i) | Watch(i) => {
                let Some(row) = (if self.tab == 3 || self.home() {
                    &self.samples
                } else {
                    &self.page.rows
                })
                .get(i) else {
                    return Effect::None;
                };
                if !row.status.is_empty() || !row.badge.is_empty() {
                    return Effect::None;
                }
                if self.tab != 3 && !self.home() {
                    self.selected = Some(row.id);
                }
                return Effect::Request(if target == Star(i) {
                    Command::Favorite {
                        id: row.id,
                        value: !row.favorite,
                    }
                } else {
                    if self.page.waiting {
                        return Effect::None;
                    }
                    self.requested = Some((row.id, format!("{} · {}", row.date, row.duration)));
                    Command::Watch(row.id)
                });
            }
            Cancel if self.page.waiting => {
                return Effect::Request(Command::Cancel {
                    profile: self.home() || self.profile_visible(),
                });
            }
            Cancel => return Effect::None,
            Scroll(down) => return self.scroll(down),
            Control(code) => return Effect::Control(code),
            Help => self.help = true,
            Smooth => return Effect::Request(Command::Smooth(self.page.overlay.native_fps)),
            Record(n) => return Effect::Request(Command::Recording(n)),
            Reset => return Effect::Request(Command::Shortcut(1)),
            Key(hud, -1) => {
                return Effect::Request(Command::Bind {
                    hud,
                    action: -1,
                    key: 0,
                });
            }
            Shortcut | Key(..) => {
                self.binding = Some(target);
                self.focus = Some(Choice(self.bound_key(target)));
            }
            Choice(key) => {
                let Some(original) = self.binding.take() else {
                    return Effect::None;
                };
                self.focus = Some(original);
                return Effect::Request(match original {
                    Shortcut => Command::Shortcut(key),
                    Key(hud, action) => Command::Bind { hud, action, key },
                    _ => return Effect::None,
                });
            }
        }
        Effect::Draw
    }

    fn bound_key(&self, target: Target) -> u8 {
        match target {
            Target::Key(true, n) => self.page.hud.numbers()[n as usize],
            Target::Key(false, 5) => self.page.overlay.help,
            Target::Key(false, n) => {
                mkx_ipc::PlaybackKeys::new(self.page.speed, self.page.pause).numbers()[n as usize]
            }
            _ => self.page.overlay.digit,
        }
    }

    pub(super) fn retry(&mut self) {
        self.feedback.retry();
    }
    pub(super) fn next_frame(&self) -> Option<Instant> {
        self.feedback.next
    }
    pub(super) fn draw(
        &mut self,
        composer: &mut Composer,
        art: &[Option<Arc<Picture>>],
    ) -> Option<Panel> {
        self.draw_at(composer, art, Instant::now())
    }
    fn draw_at(
        &mut self,
        composer: &mut Composer,
        art: &[Option<Arc<Picture>>],
        now: Instant,
    ) -> Option<Panel> {
        let section = if self.tab == 3 { self.section() } else { 0 };
        let shade = self.feedback.advance((self.tab, section), now);
        let dark_slot = mkx_archive::art::random_slot() as usize + 5;
        let paired = self.page.home_light
            && !self.page.reduce_motion
            && self.home()
            && art.get(dark_slot).is_some_and(Option::is_some);
        let reveal = paired.then(|| self.highlight_home());
        let light = self.feedback.home_light(now, reveal);

        if self.tab == 3
            && let Some(Target::Metric(k @ 10..=29)) = self.focus
        {
            self.interval = Some(usize::from(k - 10) / 2);
        }
        let mut pictures = Vec::new();
        let mut slots = vec![0; art.len()];
        let mut add = |id: i32| {
            let i = id as usize;
            if let Some(Some(pic)) = art.get(i)
                && slots[i] == 0
            {
                pictures.push(pic.clone());
                slots[i] = pictures.len();
            }
        };
        if self.account_menu {
            add(mkx_archive::art::random_slot());
        }
        add(self
            .page
            .account_avatar
            .unwrap_or_else(mkx_archive::art::random_slot));
        if self.tab == 3 {
            add(mkx_archive::art::random_slot() + 4);
        }
        if self.home() {
            let dragon = mkx_archive::art::random_slot() + 1;
            add(dragon);
            add(dragon + 1);
            add(dragon + 2);
            if paired {
                add(dragon + 4);
            }
            for r in self.samples.iter().skip(self.home_start).take(HOME_ROWS) {
                for f in &r.players {
                    add(f.portrait);
                    add(f.variation);
                }
            }
        }
        if self.tab == 3
            && let Some(d) = &self.profile.duel
            && self.duel.is_some()
        {
            if let Some(m) = &d.matrix {
                for a in m
                    .columns
                    .iter()
                    .chain(m.rows.iter().skip(self.matrix_pos[0]).take(MATRIX_ROWS))
                {
                    add(a.fighter.portrait);
                }
            }
            for f in d
                .labels
                .iter()
                .chain(d.choices.iter().map(|r| &r.fighter))
                .chain(d.highlights.iter().flat_map(|p| p.fighters.iter()))
            {
                add(f.portrait);
                add(f.variation);
            }
        } else if self.tab == 3
            && self.roster.is_some()
            && let Some(page) = &self.profile.roster
        {
            for row in &page.rows {
                add(row.fighter.portrait);
                add(row.fighter.variation);
            }
        }
        if self.tab == 3 {
            for insight in &self.profile.insights {
                for id in insight.portraits {
                    add(id);
                }
            }
            for r in self
                .samples
                .iter()
                .skip(self.sample_start)
                .take(self.sample_count())
            {
                for p in &r.players {
                    add(p.portrait);
                    add(p.variation);
                    add(p.extra);
                }
            }
        }
        if self.tab == 3 || self.home() {
            add(self.profile.avatar);
            for f in &self.profile.top {
                add(f.portrait);
                add(f.variation);
            }
        }
        if self.tab == 0 {
            for row in &self.page.rows {
                for p in &row.players {
                    add(p.portrait);
                    add(p.extra);
                    add(p.variation);
                }
            }
            if let Some(d) = &self.page.detail {
                for p in &d.header.players {
                    add(p.portrait);
                    add(p.extra);
                }
                if let Some(start) = self.stats {
                    for side in &d.fighters {
                        for f in side.iter().skip(start).take(6) {
                            add(f.portrait);
                        }
                    }
                }
            }
            for hint in &self.page.hints {
                add(hint.portrait);
                add(hint.variation);
            }
        }
        let mut hits = Vec::new();
        let packet = composer.compose([WIDTH, HEIGHT], pictures, |ui| {
            let mut canvas = Canvas {
                ui,
                list: ui.get_background_draw_list(),
                hits: &mut hits,
                focus: self.focus,
                slots: &slots,
                light,
                english: self.page.english,
            };
            if (self.account_menu || self.mode_menu) && !self.help {
                canvas.focus = None;
            }
            self.layout(&mut canvas);
            if shade > 0.
                && !self.help
                && self.card.is_none()
                && self.page.detail.is_none()
                && self.binding.is_none()
            {
                let [r, g, b] = BACKGROUND;
                canvas
                    .list
                    .add_rect(
                        [0., 112.],
                        [WIDTH as f32, 1180.],
                        ImColor32::from_rgba(r, g, b, (255. * shade).round() as u8),
                    )
                    .filled(true)
                    .build();
            }
            if self.account_menu && !self.help {
                canvas.focus = self.focus;
                self.account_layout(&mut canvas);
            } else if self.mode_menu && !self.help {
                canvas.focus = self.focus;
                if self.tab == 0 {
                    self.match_kinds_layout(&mut canvas);
                } else {
                    self.modes_layout(&mut canvas);
                }
            }
            if !self.help
                && let Some(n @ 8..=10) = self.edit
                && self.query.hints != HintKind::None
                && !self.page.hints.is_empty()
            {
                let (x, y, w) = match n {
                    8 => (profile::FILTER_LEFT, 588., 950.),
                    9 => (36., 201., HILL_FIELD_WIDTH),
                    _ => (36. + HILL_FIELD_STEP, 201., HILL_FIELD_WIDTH),
                };
                let area = [x, y, w, 12. + 104. * self.page.hints.len() as f32];
                canvas.rect(area, PANEL);
                for (i, hint) in self.page.hints.iter().enumerate() {
                    canvas.suggestion(
                        [x + 6., y + 6. + i as f32 * 104., w - 12., 104.],
                        Target::Hint(i),
                        hint,
                    );
                }
                canvas.frame(area, GOLD);
            }
            if !self.help
                && self.binding.is_none()
                && self.edit.is_some()
                && self.query.hints != HintKind::None
                && !self.page.hints.is_empty()
            {
                canvas.hits.retain(|(_, t)| {
                    matches!(
                        t,
                        Target::Hint(_)
                            | Target::Edit(_)
                            | Target::ClearScope(_)
                            | Target::ResetHill
                            | Target::ResetSets
                            | Target::Clear
                            | Target::Close
                            | Target::Help
                    )
                });
            }
            if !self.help
                && let Some(t) = self.focus
                && let Some(([x, y, w, h], _)) = canvas.hits.iter().find(|(_, id)| *id == t)
            {
                // The compact two-row strip has only a four-unit gutter.
                // Centre the focus stroke on the border to clear the text.
                let inset = if matches!(t, Target::Recent(_)) && *h <= 32. {
                    0.
                } else if matches!(
                    t,
                    Target::Metric(240)
                        | Target::Resume
                        | Target::Watch(_)
                        | Target::Restore(_)
                        | Target::Control(PAUSE)
                ) {
                    -4.
                } else {
                    2.
                };
                canvas
                    .list
                    .add_rect(
                        [x + inset, y + inset],
                        [x + w - inset, y + h - inset],
                        color(TEXT),
                    )
                    .thickness(2.)
                    .build();
            }
            // Notifications own only their visible area. Preserve focus and the
            // queue controls beneath cards, pickers and the shortcut reference.
            let bottom = if self.tab == 0 && self.card.is_some() && !self.help {
                962.
            } else if self.page.waiting && !self.help {
                1184.
            } else {
                HEIGHT as f32
            };
            self.feedback.paint(&canvas, now, self.pointer, bottom);
            if let Some([x, y]) = self.pointer {
                canvas
                    .list
                    .add_circle([x, y], 9., color(GOLD))
                    .thickness(3.)
                    .build();
            }
        })?;
        if self.passive {
            hits.retain(|(_, t)| self.accepts(*t));
        }
        self.hits = hits;
        Some(packet)
    }
}

struct Canvas<'a, 'b> {
    ui: &'a Ui,
    list: DrawListMut<'a>,
    hits: &'b mut Vec<(Rect, Target)>,
    focus: Option<Target>,
    slots: &'b [usize],
    light: f32,
    english: bool,
}
fn suggestion_width(player: bool) -> f32 {
    2. * (if player { PLAYER_POPUP } else { FIGHTER_POPUP }) as f32
}

impl Canvas<'_, '_> {
    fn cancel_label(&self, replay: bool) -> &'static str {
        if replay {
            self.t("Отменить следующий просмотр", "Cancel next replay")
        } else {
            self.t("Отменить запуск повтора", "Cancel replay launch")
        }
    }

    fn t<'a>(&self, ru: &'a str, en: &'a str) -> &'a str {
        if self.english { en } else { ru }
    }
    fn rect(&self, [x, y, w, h]: Rect, c: Color) {
        self.list
            .add_rect([x, y], [x + w, y + h], color(c))
            .filled(true)
            .build();
    }
    fn text(&self, [x, y, w, h]: Rect, label: &str, c: Color, center: bool) {
        let size = self.ui.calc_text_size(label);
        let dx = if center {
            ((w - size[0]) / 2.).max(0.)
        } else {
            0.
        };
        self.list.with_clip_rect([x, y], [x + w, y + h], || {
            self.list.add_text(
                [(x + dx).round(), (y + (h - size[1]) / 2.).round()],
                color(c),
                label,
            )
        });
    }
    fn star(&self, cx: f32, cy: f32, favorite: bool, active: bool) {
        let mut pts = Vec::new();
        for j in 0..=10 {
            let angle = std::f32::consts::PI * (j as f32 / 5. - 0.5);
            let d = ROW_ACTION_SIZE as f32 * if j % 2 == 0 { 0.86 } else { 0.43 };
            pts.push([cx + d * angle.cos(), cy + d * angle.sin()]);
        }
        if favorite {
            let center = [cx, cy];
            for pair in pts.windows(2) {
                self.list
                    .add_triangle(center, pair[0], pair[1], color(GOLD))
                    .filled(true)
                    .build();
            }
        }
        self.list
            .add_polyline(
                pts,
                color(if favorite {
                    GOLD
                } else if active {
                    ACCENT
                } else {
                    SECONDARY
                }),
            )
            .thickness(2.)
            .build();
    }
    fn suggestion(&mut self, rect: Rect, target: Target, hint: &mkx_ipc::overlay::Hint) {
        let icons = [hint.portrait, hint.variation];
        let (label, subtitle, info) = (
            hint.label.as_str(),
            hint.subtitle.as_str(),
            hint.info.as_str(),
        );
        let [x, y, w, h] = rect;
        self.hits.push((rect, target));
        let active = self.focus == Some(target);
        self.rect(rect, if active { ROW_SELECTED } else { PANEL });
        if active {
            self.rect([x, y, 4., h], GOLD);
        }
        self.rect([x, y + h - 2., w, 2.], TABLE_LINE);
        let inset = if icons[0] > 0 {
            self.profile_portrait(icons[0], icons[1], [x + 14., y + 10., h - 20., h - 20.], 0);
            h + 10.
        } else {
            20.
        };
        let available = w - inset - 20.;
        let left = x + inset;
        {
            let _small = (self.ui.calc_text_size(label)[0] > available)
                .then(|| self.ui.push_font(self.ui.fonts().fonts()[2]));
            self.text([left, y + 4., available, h * 0.49], label, TEXT, false);
        }
        let _small = self.ui.push_font(self.ui.fonts().fonts()[2]);
        let amount = (self.ui.calc_text_size(info)[0].ceil() + 4.).min(available);
        if !subtitle.is_empty() {
            let subtitle = if self.ui.calc_text_size(subtitle)[0] > available - amount - 12. {
                subtitle
                    .split_once(" — ")
                    .map_or(subtitle, |(_, variation)| variation)
            } else {
                subtitle
            };
            self.text(
                [
                    left,
                    y + h * 0.49,
                    (available - amount - 12.).max(0.),
                    h * 0.45,
                ],
                subtitle,
                STAT_RATE,
                false,
            );
        }
        self.text(
            [left + available - amount, y + h * 0.49, amount, h * 0.45],
            info,
            SECONDARY,
            false,
        );
    }

    fn filter_reset(&mut self, right: f32, top: f32, height: f32, target: Target, enabled: bool) {
        let area = [right - RESET_WIDTH, top, RESET_WIDTH, height];
        let label = self.t("Сбросить", "Reset");
        if enabled {
            self.button(area, target, label, false);
        } else {
            self.rect(area, CONTROL);
            self.text(area, label, DISABLED_TEXT, true);
        }
    }

    fn panel_toggle(&mut self, area: Rect, t: Target, filters: bool, can_summarize: bool) {
        let text = if filters {
            self.t("Сводка", "Summary")
        } else {
            self.t("Фильтры", "Filters")
        };
        if filters && !can_summarize {
            self.rect(area, CONTROL);
            self.text(area, text, DISABLED_TEXT, true);
        } else {
            self.button(area, t, text, false);
        }
    }

    fn button(&mut self, r: Rect, t: Target, label: &str, active: bool) {
        self.hits.push((r, t));
        let focused = self.focus == Some(t);
        let primary = matches!(
            t,
            Target::Metric(240 | mkx_ipc::profile::SETS)
                | Target::PeriodHistory
                | Target::Resume
                | Target::OpenAccounts
                | Target::ToGameTab
                | Target::Watch(_)
                | Target::Restore(_)
                | Target::Control(PAUSE)
        );
        let tab = matches!(t, Target::Section(_) | Target::Tab(_));
        self.rect(
            r,
            if primary {
                ACCENT
            } else if focused {
                ROW_SELECTED
            } else if active {
                SELECTED_CONTROL
            } else if tab {
                PANEL
            } else {
                CONTROL
            },
        );
        let [x, y, w, h] = r;
        if matches!(
            t,
            Target::LauncherStats
                | Target::MkxStats
                | Target::ChoosePeriod
                | Target::ProfileMode(_)
        ) {
            self.list
                .add_rect(
                    [x, y],
                    [x + w, y + h],
                    color(if active { GOLD } else { STAT_DIVIDER }),
                )
                .thickness(2.)
                .build();
        }
        let ink = if primary {
            BACKGROUND
        } else if active {
            GOLD
        } else {
            TEXT
        };
        let glyph = matches!(
            t,
            Target::Star(_)
                | Target::Watch(_)
                | Target::Control(PAUSE | STEP)
                | Target::Reset
                | Target::Key(_, -1)
        );
        let shift = if glyph && self.ui.calc_text_size(label)[0] + 48. < w {
            40.
        } else {
            0.
        };
        if shift > 0. {
            let cx = x + (w - self.ui.calc_text_size(label)[0] - shift) / 2. + 14.;
            let cy = y + h / 2.;
            let line = |a, b| {
                self.list.add_line(a, b, color(ink)).thickness(2.5).build();
            };
            if matches!(t, Target::Star(_)) {
                self.star(cx, cy, active, focused);
            } else if matches!(t, Target::Key(_, -1) | Target::Reset) {
                let arc = (0..=18)
                    .map(|k| {
                        let a = 3.45 + k as f32 * 0.29;
                        [cx + 11. * a.cos(), cy + 11. * a.sin()]
                    })
                    .collect::<Vec<_>>();
                self.list
                    .add_polyline(arc, color(ink))
                    .thickness(2.5)
                    .build();
                line([cx - 11., cy - 3.], [cx - 11., cy - 12.]);
                line([cx - 11., cy - 3.], [cx - 3., cy - 3.]);
            } else if t == Target::Control(PAUSE) && !active {
                for dx in [-5., 5.] {
                    line([cx + dx, cy - 11.], [cx + dx, cy + 11.]);
                }
            } else {
                self.list
                    .add_polyline(
                        vec![
                            [cx - 8., cy - 11.],
                            [cx + 9., cy],
                            [cx - 8., cy + 11.],
                            [cx - 8., cy - 11.],
                        ],
                        color(ink),
                    )
                    .thickness(2.5)
                    .build();
                if t == Target::Control(STEP) {
                    line([cx + 13., cy - 11.], [cx + 13., cy + 11.]);
                }
            }
        }
        self.text([x + shift, y, w - shift, h], label, ink, true);
        if active
            && !primary
            && !matches!(
                t,
                Target::LauncherStats | Target::MkxStats | Target::ProfileMode(_)
            )
        {
            self.rect([x, y + h - 4., w, 4.], GOLD);
        }
    }
    fn stat_number(&self, [x, y, w, h]: Rect, value: &str, ink: Color) {
        let fonts = self.ui.fonts().fonts();
        let big = self.ui.push_font(fonts[4]);
        if self.ui.calc_text_size(value)[0] <= w {
            self.text([x, y, w, h], value, ink, false);
        } else {
            drop(big);
            let _small = self.ui.push_font(fonts[3]);
            self.text([x, y, w, h], value, ink, false);
        }
    }
    fn image(&self, id: i32, x: f32, y: f32, size: f32) {
        if let Some(&slot) = self.slots.get(id as usize)
            && slot > 0
        {
            self.list
                .add_image(TextureId::new(slot), [x, y], [x + size, y + size])
                .build();
        }
    }
    fn portrait(&self, id: i32, variation: i32, x: f32, y: f32, size: f32, won: bool) {
        if self.slots.get(id as usize).copied().unwrap_or(0) != 0 {
            self.image(id, x, y, size);
            self.frame([x, y, size, size], if won { GOLD } else { PORTRAIT_EDGE });
        }
        if self.slots.get(variation as usize).copied().unwrap_or(0) != 0 {
            let d = (size * 0.56).min(2. * TRAIT_SIZE as f32 + 6.);
            self.list
                .add_circle(
                    [x + size - d / 2., y + d / 2.],
                    d / 2.,
                    ImColor32::from_rgba(10, 11, 14, 210),
                )
                .filled(true)
                .build();
            let slot = self.slots[variation as usize];
            self.list
                .add_image(
                    TextureId::new(slot),
                    [x + size - d + 3., y + 3.],
                    [x + size - 3., y + d - 3.],
                )
                .col(if won {
                    color(GOLD)
                } else {
                    ImColor32::from_rgb(255, 255, 255)
                })
                .build();
        }
    }
    fn row_actions(
        &mut self,
        r: &mkx_ipc::overlay::Row,
        i: usize,
        [x, y, w, h]: Rect,
        waiting: bool,
        online: bool,
    ) {
        use Target::*;
        let mid = y + h / 2.;
        let cx = x + 0.72 * w;
        let solo = r.badge.is_empty();
        if solo && !r.status.is_empty() && !r.restorable && !r.playing && !r.queued {
            return;
        }
        let launch = solo && r.status.is_empty() && !waiting;
        if r.playing {
            let at = if r.queued { x + w * 0.22 } else { cx };
            for (dx, len) in [(-12., 5.), (-4., 14.), (4., 10.), (12., 6.)] {
                self.rect([at + dx, mid - len, 3., len * 2.], SEARCH_HIT);
            }
        }
        if r.queued {
            self.text([cx - 30., y, 60., h], "#1", SEARCH_HIT, true);
        } else if solo && !r.playing {
            let ink = if launch { METADATA } else { DISABLED_TEXT };
            let points = [
                [cx - 10., mid - 14.],
                [cx + 12., mid],
                [cx - 10., mid + 14.],
                [cx - 10., mid - 14.],
            ];
            for pair in points.windows(2) {
                self.list
                    .add_line(pair[0], pair[1], color(ink))
                    .thickness(2.5)
                    .build();
            }
        }
        if !solo {
            return;
        }
        if launch && !r.playing {
            // In an online room the card explicitly confirms leaving online mode.
            if !online {
                self.hits.push(([cx - 28., mid - 32., 56., 64.], Watch(i)));
            }
        }
        if !r.status.is_empty() {
            let at = x + 0.19 * w;
            let enabled = r.restorable && !waiting;
            let ink = if enabled { METADATA } else { DISABLED_TEXT };
            let mut last = [at - 12., mid - 4.];
            for i in 0..=17 {
                let a = 3.48 + i as f32 * 0.29;
                let next = [at + 12. * a.cos(), mid + 12. * a.sin()];
                self.list
                    .add_line(last, next, color(ink))
                    .thickness(2.4)
                    .build();
                last = next;
            }
            for end in [[at - 12., mid - 14.], [at - 2., mid - 4.]] {
                self.list
                    .add_line([at - 12., mid - 4.], end, color(ink))
                    .thickness(2.4)
                    .build();
            }
            if enabled {
                self.hits
                    .push(([at - 26., mid - 32., 52., 64.], Restore(i)));
            }
        }
    }

    fn result(&self, r: &mkx_ipc::overlay::Row, [x, y, w, h]: Rect) {
        if r.badge.is_empty() {
            self.score(r, [x, y, w, h]);
            return;
        }
        {
            let fonts = self.ui.fonts().fonts();
            let _font = self.ui.push_font(fonts[2]);
            let center = y + h / 2. - if r.missing.is_empty() { 0. } else { 12. };
            if !r.missing.is_empty() {
                self.text([x, y + h / 2. + 24., w, 30.], &r.missing, SECONDARY, true);
            }
            let emblem = if r.hill { 34. } else { 0. };
            let width = (self.ui.calc_text_size(&r.badge)[0] + 18. + emblem).min(w);
            self.rect(
                [x + (w - width) / 2., center - 46., width, 38.],
                SELECTED_CONTROL,
            );
            if r.hill {
                self.crown(x + (w - width) / 2. + 9., center - 27.);
            }
            self.text(
                [x + emblem, center - 46., w - emblem, 38.],
                &r.badge,
                ACCENT,
                true,
            );
        }
        self.score(
            r,
            [x, y + if r.missing.is_empty() { 24. } else { 3. }, w, h],
        );
    }
    fn score(&self, r: &mkx_ipc::overlay::Row, rect: Rect) {
        let fonts = self.ui.fonts().fonts();
        if r.quitality {
            let _font = self.ui.push_font(fonts[0]);
            self.text(rect, mkx_ipc::overlay::QUITALITY, TEXT, true);
            return;
        }
        let players = &r.players;
        let _font = self.ui.push_font(fonts[3]);
        if players.iter().any(|p| p.score.is_empty()) {
            self.text(rect, "–", METADATA, true);
        } else {
            self.text(
                rect,
                &format!("{} : {}", players[0].score, players[1].score),
                TEXT,
                true,
            );
        }
    }
    fn player(&self, p: &mkx_ipc::overlay::Player, x: f32, y: f32, w: f32, size: f32) {
        let fonts = self.ui.fonts().fonts();
        let card = size > 2. * ROW_HEIGHT as f32;
        let right = x + w / 2. < WIDTH as f32 / 2.;
        let portrait = if card {
            size
        } else {
            2. * PORTRAIT_SIZE as f32
        };
        let middle = y + size / 2.;
        let visible = self.slots.get(p.portrait as usize).copied().unwrap_or(0) != 0;
        let photo = if visible {
            portrait
        } else {
            2. * ICON_SIZE as f32
        };
        let portrait_x = if right { x + w - photo } else { x };
        if visible {
            self.portrait(
                p.portrait,
                p.variation,
                portrait_x,
                middle - portrait / 2.,
                if p.extra > 0 {
                    portrait * 0.78
                } else {
                    portrait
                },
                p.won,
            );
            if p.extra > 0 {
                self.portrait(
                    p.extra,
                    0,
                    portrait_x + portrait * 0.32,
                    middle - portrait * 0.22,
                    portrait * 0.68,
                    p.won,
                );
            }
        }
        let indent = if card {
            player_indent(visible.then_some(photo))
        } else {
            row_indent(self.slots)
        };
        let start = if right { x } else { x + indent };
        let available = w - indent;
        let row = if card { 56. } else { 2. * NICK_HEIGHT as f32 };
        let wrap = !card && !p.trait_name.is_empty() && {
            let _font = self.ui.push_font(fonts[2]);
            self.ui.calc_text_size(&p.fighter)[0] + 6. + self.ui.calc_text_size(&p.trait_name)[0]
                > available
        };
        let middle = if !card && !p.grouped {
            middle - 16.
        } else {
            middle
        };
        let ink = if p.won { GOLD } else { TEXT };
        let mark = if p.mine { 20. } else { 0. };
        let indent = if right {
            (available - mark - self.ui.calc_text_size(&p.nick)[0]).max(0.)
        } else {
            0.
        };
        if p.mine {
            self.diamond(start + indent + 7., middle - row / 2., ink);
        }
        self.text(
            [
                start + indent + mark,
                middle - row,
                available - indent - mark,
                row,
            ],
            &p.nick,
            ink,
            false,
        );
        if !p.fighter.is_empty() {
            let _font = self.ui.push_font(fonts[2]);
            let first = self.ui.calc_text_size(&p.fighter)[0];
            let both = first
                + if p.trait_name.is_empty() {
                    0.
                } else {
                    6. + self.ui.calc_text_size(&p.trait_name)[0]
                };
            let offset = if right {
                (available - if wrap { first } else { both }).max(0.)
            } else {
                0.
            };
            self.text(
                [start + offset, middle, available - offset, row],
                &p.fighter,
                METADATA,
                false,
            );
            if wrap {
                let dx = if right {
                    (available - self.ui.calc_text_size(&p.trait_name)[0]).max(0.)
                } else {
                    0.
                };
                self.text(
                    [start + dx, middle + row - 3., available - dx, row],
                    &p.trait_name,
                    SECONDARY,
                    false,
                );
            } else if available - offset > first + 6. && !p.trait_name.is_empty() {
                self.text(
                    [
                        start + offset + first + 6.,
                        middle,
                        available - offset - first - 6.,
                        row,
                    ],
                    &p.trait_name,
                    SECONDARY,
                    false,
                );
            }
        }
    }

    fn diamond(&self, x: f32, y: f32, ink: Color) {
        for sign in [-1., 1.] {
            self.list
                .add_triangle([x - 6., y], [x + 6., y], [x, y + sign * 6.], color(ink))
                .filled(true)
                .build();
        }
    }

    fn crown(&self, x: f32, middle: f32) {
        let icon = 28.;
        let points = [
            (1., 4.),
            (4.5, 6.5),
            (7., 2.),
            (9.5, 6.5),
            (13., 4.),
            (11.5, 10.),
            (2.5, 10.),
            (1., 4.),
        ]
        .map(|(dx, dy)| [x + dx * 2., middle - icon / 2. + dy * 2.]);
        self.list
            .add_polyline(points.to_vec(), color(GOLD))
            .thickness(2.)
            .build();
        self.list
            .add_line([x + 6., middle + 10.], [x + 22., middle + 10.], color(GOLD))
            .thickness(2.)
            .build();
    }
}

impl View {
    fn help_layout(&self, c: &mut Canvas) {
        let o = self.page.overlay;
        let alternate = crate::speed::original();
        let keys = mkx_ipc::PlaybackKeys::new(self.page.speed, self.page.pause).numbers();
        let hud = self.page.hud.numbers();
        c.text(
            [60., 28., 1500., 80.],
            c.t("ГОРЯЧИЕ КЛАВИШИ", "KEYBOARD SHORTCUTS"),
            TEXT,
            false,
        );
        c.button(
            [1580., 28., 360., 80.],
            Target::Close,
            &format!("F{}   /   Esc    ×", o.help),
            true,
        );
        let title = if self.practice {
            c.t("СКОРОСТЬ ТРЕНИРОВКИ", "PRACTICE SPEED")
        } else if self.replay {
            c.t("УПРАВЛЕНИЕ ПОВТОРОМ", "REPLAY CONTROLS")
        } else {
            c.t("КЛАВИШИ ПРОСМОТРА", "PLAYBACK KEYS")
        };
        c.text([60., 133., 1880., 60.], title, GOLD, false);
        let names = if c.english {
            [
                "Slower",
                "Normal speed",
                "Faster",
                "Pause / resume",
                "Step one frame",
            ]
        } else {
            [
                "Медленнее",
                "Скорость ×1",
                "Быстрее",
                "Пауза / продолжить",
                "Один кадр",
            ]
        };
        for (i, key) in keys.iter().enumerate() {
            let x = 60. + i as f32 * 378.;
            let active = self.replay || self.practice && i < 3;
            c.rect([x, 210., 366., 142.], CONTROL);
            c.text(
                [x, 210., 366., 70.],
                &alternate.map_or_else(
                    || format!("F{key}"),
                    |a| mkx_ipc::LabKeys::label(a.playback[i]),
                ),
                if active { GOLD } else { SECONDARY },
                true,
            );
            c.text(
                [x, 279., 366., 70.],
                names[i],
                if active { TEXT } else { SECONDARY },
                true,
            );
        }
        c.text(
            [60., 362., 1880., 60.],
            if alternate.is_some() {
                c.t("Цифры — в верхнем ряду. Пауза и шаг доступны только в повторе. Для шага поставьте повтор на паузу.", "Use the top number row. Pause and step are replay only. Pause the replay to step one frame.")
            } else {c.t(
                "Пауза и шаг доступны только в повторе. Для шага поставьте повтор на паузу.",
                "Pause and step are replay only. Pause the replay to step one frame.",
            )},
            SECONDARY,
            false,
        );
        c.text(
            [60., 440., 1880., 64.],
            c.t(
                "ФРЕЙМДАТА   ·   ПОВТОР С ИНФОРМАЦИЕЙ И ОФЛАЙН-ТРЕНИРОВКА",
                "FRAME DATA   ·   REPLAY WITH INFORMATION AND OFFLINE PRACTICE",
            ),
            GOLD,
            false,
        );
        let selected = crate::advantage::hud_mode();
        #[cfg(windows)]
        let backdrop = crate::damage::backdrop();
        #[cfg(not(windows))]
        let backdrop = false;
        for (i, hint) in mkx_ipc::frame_hints(c.english).iter().enumerate() {
            let y = 520. + i as f32 * 88.;
            c.rect(
                [60., y, 270., 76.],
                if selected == i { ROW_SELECTED } else { CONTROL },
            );
            c.text(
                [60., y, 270., 76.],
                &alternate.map_or_else(
                    || format!("Ctrl + F{}", hud[i]),
                    |a| mkx_ipc::LabKeys::label(a.hud[i]),
                ),
                if self.replay || self.practice {
                    TEXT
                } else {
                    SECONDARY
                },
                true,
            );
            let label = match i {
                3 if backdrop => c.t("Фон · вкл.", "BG · on").to_string(),
                3 => c.t("Фон · выкл.", "BG · off").to_string(),
                _ => format!(
                    "{}{}",
                    if selected == i { "• " } else { "" },
                    mkx_ipc::frame_labels(c.english)[i]
                ),
            };
            c.text(
                [350., y, 260., 76.],
                &label,
                if selected == i || i == 3 && backdrop {
                    GOLD
                } else {
                    TEXT
                },
                false,
            );
            c.text([612., y, 1336., 76.], hint, SECONDARY, false);
        }
        #[cfg(windows)]
        let lab = crate::lab::shortcuts();
        #[cfg(not(windows))]
        let lab: Option<([u8; 5], u32, bool)> = None;
        let offset = if let Some(([menu, boxes, meter, pause, step], reserved, native)) = lab {
            let replay = self.replay && native;
            let title = if replay {
                c.t("FRAME LAB   ·   ПОВТОР", "FRAME LAB   ·   REPLAY")
            } else if native {
                c.t(
                    "FRAME LAB   ·   ТРЕНИРОВКА   ·   Ctrl+F5 — перезагрузить мод",
                    "FRAME LAB   ·   PRACTICE   ·   Ctrl+F5 reloads the mod",
                )
            } else {
                c.t(
                    "FRAME LAB 1.0   ·   КЛАВИШИ МОДА",
                    "FRAME LAB 1.0   ·   MOD SHORTCUTS",
                )
            };
            c.text([60., 876., 1880., 60.], title, GOLD, false);
            let mut shortcuts = vec![
                (menu, c.t("Меню", "Menu")),
                (boxes, c.t("Хитбоксы", "Hitboxes")),
                (meter, c.t("Панель", "Meter")),
                (0x77, c.t("Снимок", "Screenshot")),
            ];
            if replay {
                shortcuts.push((0x79, "P1 / P2"));
            } else {
                shortcuts.push((pause, c.t("Стоп-кадр", "Freeze")));
                shortcuts.push((step, c.t("Шаг", "Step")));
            }
            let width = 1890. / shortcuts.len() as f32;
            for (i, (vk, name)) in shortcuts.into_iter().enumerate() {
                let x = 60. + width * i as f32;
                let key = match vk {
                    0 => "—".to_string(),
                    0x70..=0x7b => {
                        let shift = if reserved & (1 << (vk - 0x70)) != 0 {
                            "Shift+"
                        } else {
                            ""
                        };
                        format!("{shift}F{}", vk - 0x6f)
                    }
                    b'A'..=b'Z' | b'0'..=b'9' => char::from(vk).to_string(),
                    _ => format!("VK {vk:02X}"),
                };
                c.rect([x, 944., width - 12., 118.], CONTROL);
                let active = self.practice || replay || (self.replay && !native);
                c.text(
                    [x, 944., width - 12., 59.],
                    &key,
                    if active { GOLD } else { SECONDARY },
                    true,
                );
                c.text(
                    [x, 1003., width - 12., 59.],
                    name,
                    if active { TEXT } else { SECONDARY },
                    true,
                );
            }
            110.
        } else {
            c.text(
                [60., 878., 1880., 64.],
                &format!(
                    "{} {}   ·   {}",
                    c.t("Режим", "Selected"),
                    mkx_ipc::frame_labels(c.english)[selected],
                    c.t(
                        "По умолчанию — «Таблица». Без оценки появится только итог.",
                        "TABLE is the default. Without an estimate only the result appears."
                    )
                ),
                SECONDARY,
                false,
            );
            0.
        };
        for (x, name, key, desc) in [
            (
                60.,
                c.t("СПРАВКА", "HELP"),
                format!("F{}", o.help),
                c.t("Открыть или закрыть справку", "Show or hide shortcuts"),
            ),
            (
                1020.,
                c.t("ОВЕРЛЕЙ", "OVERLAY"),
                format!("Ctrl+{} / RS", o.digit),
                c.t("В бою только просмотр", "Read only during fights"),
            ),
        ] {
            c.text([x, 962. + offset, 900., 60.], name, GOLD, false);
            c.rect([x, 1036. + offset, 270., 76.], CONTROL);
            c.text([x, 1036. + offset, 270., 76.], &key, TEXT, true);
            c.text(
                [x + 298., 1036. + offset, 640., 76.],
                desc,
                SECONDARY,
                false,
            );
        }
        c.text(
            [60., 1200. + offset * 0.25, 1880., 70.],
            c.t(
                if alternate.is_some() {
                    "Esc / B   Назад       ·       Временные клавиши на этот сеанс"
                } else {
                    "Esc / B   Назад       ·       Назначения можно изменить в настройках"
                },
                if alternate.is_some() {
                    "Esc / B   Back       ·       Temporary shortcuts for this session"
                } else {
                    "Esc / B   Back       ·       Change shortcuts in Settings"
                },
            ),
            SECONDARY,
            false,
        );
    }

    fn layout(&self, c: &mut Canvas) {
        use Target::*;
        c.rect([0., 0., 2000., 1300.], PANEL);
        c.rect([0., 0., 2000., 3.], GOLD);
        if self.help {
            self.help_layout(c);
            return;
        }
        if !self.passive {
            c.button(
                [36., 26., 116., 74.],
                Tab(4),
                c.t("Игра", "Game"),
                self.home(),
            );
        }
        let offset = if self.passive { 128. } else { 0. };
        c.button(
            [164. - offset, 26., 166., 74.],
            Tab(3),
            c.t("Профиль", "Profile"),
            self.tab == 3,
        );
        c.button(
            [342. - offset, 26., 278., 74.],
            Tab(0),
            c.t("История матчей", "Match History"),
            self.tab == 0,
        );
        if self.replay {
            c.button(
                [632., 26., 182., 74.],
                Tab(1),
                c.t("Просмотр", "Playback"),
                self.tab == 1,
            );
        }
        let avatar = self
            .page
            .account_avatar
            .unwrap_or_else(mkx_archive::art::random_slot);
        let x = profile::RAIL_LEFT;
        if self.passive {
            let message = if self.demo {
                c.t("Заставка · Только просмотр", "Demo · Read only")
            } else {
                c.t(
                    "Бой продолжается · Только просмотр",
                    "Fight in progress · Read only",
                )
            };
            c.text([510., 26., 704., 74.], message, STAT_RATE, true);
        } else {
            c.button(
                [if self.replay { 826. } else { 632. }, 26., 206., 74.],
                Tab(2),
                c.t("Настройки", "Settings"),
                self.tab == 2,
            );
            c.button(
                [1044., 26., 182., 74.],
                Help,
                &format!("F{}  ?", self.page.overlay.help),
                false,
            );
        }
        c.button(
            [1238., 26., 284., 74.],
            Close,
            &format!("Ctrl + {}    ×", self.page.overlay.digit),
            false,
        );
        c.button(
            [x, 26., profile::RAIL_WIDTH, 74.],
            Account,
            "",
            self.account_menu,
        );
        c.profile_portrait(avatar, 0, [x + 6., 32., 62., 62.], 0);
        {
            let caption = if self.profile.unavailable && self.page.account_label.is_empty() {
                c.t("Профили недоступны", "Profiles unavailable")
            } else if self.passive && self.page.account_avatar.is_none() {
                c.t("Нет профиля", "No profile")
            } else if !self.page.account_label.is_empty() {
                &self.page.account_label
            } else if self.page.account_avatar.is_some() {
                if self.profile.name.is_empty() {
                    c.t("Профиль", "Profile")
                } else {
                    &self.profile.name
                }
            } else if self.profile.count > 0 {
                c.t("Выбрать профиль", "Choose profile")
            } else {
                c.t("Нет профиля", "No profile")
            };
            let _body = c.ui.push_font(c.ui.fonts().fonts()[1]);
            c.text([x + 82., 26., 306., 74.], caption, TEXT, false);
        }
        if !self.passive {
            c.text([x + 394., 26., 32., 74.], "›", TEXT, true);
        }
        if self.tab == 3 && self.profile.position > 0 {
            self.profile_header(c);
        }
        match self.tab {
            0 => self.archive(c),
            1 => self.controls(c),
            3 if self.duel.is_some() && self.profile.position > 0 => self.duel_layout(c),
            3 if self.roster.is_some() && self.profile.position > 0 => self.roster_layout(c),
            3 if self.sets_open && self.profile.position > 0 => self.sets_layout(c),
            3 => self.profile_layout(c),
            4 => self.home_layout(c),
            _ => self.settings(c),
        }
        if self.tab == 3 && self.choosing_period {
            c.hits.clear();
            c.rect(
                [24., 336., 1952., if self.custom { 190. } else { 96. }],
                PANEL,
            );
            let _body = c.ui.push_font(c.ui.fonts().fonts()[1]);
            self.periods(c, 350.);
        }
        if let Some(binding) = self.binding {
            c.hits.clear();
            c.rect([36., 375., 1928., 794.], PANEL);
            c.text(
                [60., 406., 1880., 84.],
                c.t(
                    "Выберите сочетание   ·   Esc / B для отмены",
                    "Choose a shortcut   ·   Esc / B to cancel",
                ),
                SECONDARY,
                true,
            );
            let digit = binding == Shortcut;
            if !digit {
                c.text(
                    [60., 982., 1880., 70.],
                    c.t(
                        "Если клавиша занята, действия обменяются клавишами.",
                        "Choosing an assigned key swaps the shortcuts.",
                    ),
                    SECONDARY,
                    true,
                );
            }
            let current = self.bound_key(binding);
            let owners = match binding {
                Shortcut => [""; 12],
                Key(true, _) => self.page.hud.owners(c.english),
                _ => mkx_ipc::PlaybackKeys::new(self.page.speed, self.page.pause)
                    .owners(self.page.overlay.help, c.english),
            };
            for i in 0..if digit { 10u8 } else { 12u8 } {
                let key = if digit { i } else { i + 1 };
                let prefix = match binding {
                    Shortcut => "Ctrl + ",
                    Key(true, _) => "Ctrl + F",
                    _ => "F",
                };
                let owner = owners[usize::from(i)];
                let label = if current == key || owner.is_empty() {
                    format!("{prefix}{key}")
                } else {
                    format!("{prefix}{key} · {owner}")
                };
                c.button(
                    [
                        180. + 412. * f32::from(i % 4),
                        540. + 116. * f32::from(i / 4),
                        400.,
                        96.,
                    ],
                    Choice(key),
                    &label,
                    current == key,
                );
            }
        }
        let card = self.tab == 0 && self.card.is_some();
        if self.tab == 0
            && !card
            && self.stats.is_none()
            && !self.page.waiting
            && let Some(r) = self.page.rows.iter().find(|r| Some(r.id) == self.selected)
        {
            let fonts = c.ui.fonts().fonts();
            let _body = c.ui.push_font(fonts[1]);
            let w = c.ui.calc_text_size(&r.description)[0].min(if r.hint.is_empty() {
                1928.
            } else {
                1200.
            });
            c.text([36., 1184., w, 52.], &r.description, METADATA, false);
            if !r.hint.is_empty() {
                let _small = c.ui.push_font(fonts[2]);
                c.text(
                    [52. + w, 1184., 1912. - w, 52.],
                    &format!("({})", r.hint),
                    SECONDARY,
                    false,
                );
            }
        }
        let legend = c.t(
            "Стрелки   Переход       Enter / A   Выбрать       Esc / B   Назад",
            "Arrows   Navigate       Enter / A   Select       Esc / B   Back",
        );
        if !self.passive && self.page.waiting && self.binding.is_none() {
            let target = self
                .requested
                .as_ref()
                .map_or("", |(_, label)| label.as_str());
            let status = if self.page.manual_return {
                c.t(
                    "Для просмотра вернитесь в главное меню игры.",
                    "Return to the main menu to start the replay.",
                )
                .into()
            } else if self.online {
                c.t(
                    "Выходим из сетевого режима перед просмотром…",
                    "Leaving online mode to start the replay…",
                )
                .into()
            } else {
                format!(
                    "{} {}   ·   {}",
                    c.t("В очереди №1", "Queued #1"),
                    target,
                    if self.replay {
                        c.t(
                            "Начнётся после выхода из повтора.",
                            "Starts when you leave this replay.",
                        )
                    } else {
                        c.t("Ожидание запуска повтора.", "Waiting for playback.")
                    }
                )
            };
            if card {
                c.text([36., 1074., 1928., 76.], &status, SECONDARY, true);
            } else {
                c.text([36., 1184., 1200., 52.], &status, SECONDARY, false);
                c.button(
                    [1264., 1200., 700., 70.],
                    Cancel,
                    c.cancel_label(self.replay),
                    false,
                );
            }
        }
        let busy = !self.passive && self.page.waiting && !card && self.binding.is_none();
        if self.passive && self.page.detail.is_some() {
            c.text(
                [1440., 1235., 524., 52.],
                if self.demo {
                    c.t("Заставка", "Demo")
                } else {
                    c.t("Бой продолжается", "Fight in progress")
                },
                STAT_RATE,
                true,
            );
        }
        c.text(
            [
                36.,
                1235.,
                if busy {
                    1200.
                } else if self.passive && self.page.detail.is_some() {
                    1380.
                } else {
                    1560.
                },
                52.,
            ],
            legend,
            SECONDARY,
            false,
        );
    }
    fn scope_field(&self, c: &mut Canvas, field: u8, [x, y, w, h]: Rect) {
        let value = match field {
            8 => &self.set_search,
            9 => &self.query.hill_player,
            _ => &self.query.hill_fighter,
        };
        let active = self.edit == Some(field);
        let label = if active {
            format!("{value}|")
        } else if !value.is_empty() {
            value.clone()
        } else if field == 10 {
            c.t("Персонаж или вариация", "Character or variation")
                .into()
        } else {
            c.t("Ник или SteamID соперника", "Opponent’s name or Steam ID")
                .into()
        };
        let field_rect = [x, y, w, h];
        let clear = if value.is_empty() { 0. } else { h };
        c.rect(field_rect, CONTROL);
        c.frame(field_rect, if active { GOLD } else { STAT_DIVIDER });
        c.hits.push(([x, y, w - clear, h], Target::Edit(field)));
        c.text(
            [x + 16., y, w - clear - 24., h],
            &label,
            if active {
                GOLD
            } else if value.is_empty() {
                SECONDARY
            } else {
                TEXT
            },
            false,
        );
        if clear > 0. {
            c.link([x + w - h, y, h, h], Target::ClearScope(field), "×", false);
        }
    }
    fn set_header(&self, c: &mut Canvas, d: &mkx_ipc::overlay::Detail) {
        use Target::*;
        let r = &d.header;
        let (day, time) = r.compact_date.split_once('\n').unwrap_or((&r.date, ""));
        c.rect([0., 4., 2000., 298.], PANEL);
        c.text(
            [36., 26., if r.hill { 608. } else { 1050. }, 74.],
            &format!(
                "{}   {day}   {time}",
                if r.hill {
                    r.mode.as_str()
                } else {
                    c.t("Матчи сета", "Set matches")
                }
            ),
            METADATA,
            false,
        );
        c.button([1890., 26., 74., 74.], LeaveSet, "×", false);
        let shift = if r.hill { 224. } else { 0. };
        if !r.status.is_empty() {
            c.text([1086. - shift, 26., 382., 74.], &r.status, SEARCH_HIT, true);
            c.button(
                [1480. - shift, 26., 390., 74.],
                AllGames,
                if self.query.all {
                    c.t("Только найденные", "Found only")
                } else {
                    c.t("Все матчи", "All matches")
                },
                false,
            );
        }
        if let Some(h) = &d.hill {
            let fonts = c.ui.fonts().fonts();
            let _small = c.ui.push_font(fonts[2]);
            c.panel_toggle([1662., 33., 208., 60.], HillPanel, self.hill_filters, true);
            if self.hill_filters {
                self.scope_field(c, 9, [36., 119., HILL_FIELD_WIDTH, 74.]);
                self.scope_field(c, 10, [36. + HILL_FIELD_STEP, 119., HILL_FIELD_WIDTH, 74.]);
                c.filter_reset(
                    1964.,
                    119.,
                    74.,
                    ResetHill,
                    !self.query.hill_player.is_empty()
                        || !self.hill_key.is_empty()
                        || !self.query.hill_fighter.is_empty(),
                );
            } else {
                c.score_panel(&h.score, 109., 98.);
            }
        } else {
            let w = 2. * RESULT_WIDTH as f32;
            c.player(&r.players[0], 36., 106., 940. - w / 2., 110.);
            c.player(&r.players[1], 1024. + w / 2., 106., 940. - w / 2., 110.);
            for (right, x) in [(false, 36.), (true, 1024. + w / 2.)] {
                c.hits
                    .push(([x, 106., 940. - w / 2., 110.], Fighters(right)));
            }
            c.result(r, [1000. - w / 2., 106., w, 110.]);
        }
        let at = self
            .page
            .rows
            .iter()
            .position(|r| Some(r.id) == self.selected)
            .unwrap_or(self.first.saturating_sub(self.page.offset));
        let n = self.page.rows.len().min(9);
        let start = at
            .saturating_sub(4)
            .min(self.page.rows.len().saturating_sub(n));
        let long = self.page.total > 9;
        let x = if long { 140. } else { 36. };
        let step = (2000. - 2. * x + 8.) / n.max(1) as f32;
        if long {
            if at + self.page.offset > 0 {
                c.button([36., 222., 94., 70.], StepSet(false), "<", false);
            }
            if at + self.page.offset + 1 < self.page.total {
                c.button([1870., 222., 94., 70.], StepSet(true), ">", false);
            }
        }
        let fonts = c.ui.fonts().fonts();
        let _font = c.ui.push_font(fonts[2]);
        for (k, item) in self.page.rows.iter().enumerate().skip(start).take(n) {
            let left = x + step * (k - start) as f32;
            let rect = [left, 222., step - 8., 70.];
            c.hits.push((rect, ToGame(self.page.offset + k)));
            c.rect(rect, if k == at { ROW_SELECTED } else { CONTROL });
            c.text(
                [left, 222., step - 8., 34.],
                &format!("#{}", item.number),
                if item.found { SEARCH_HIT } else { SECONDARY },
                true,
            );
            let ink = if !r.hill {
                TEXT
            } else if item.players.iter().any(|p| p.won && p.mine) {
                STAT_WIN
            } else if item.players.iter().any(|p| p.won) {
                STAT_LOSS
            } else {
                SECONDARY
            };
            c.text([left, 256., step - 8., 36.], &item.running, ink, true);
            if k == at {
                c.rect([left, 289., step - 8., 3.], GOLD);
            }
        }
    }

    fn set_fighters(&self, c: &mut Canvas, d: &mkx_ipc::overlay::Detail, start: usize) {
        use Target::*;
        c.hits.clear();
        c.list
            .add_rect([0., 0.], [2000., 1300.], ImColor32::from_rgba(0, 0, 0, 190))
            .filled(true)
            .build();
        c.rect([130., 110., 1740., 1050.], PANEL);
        c.text(
            [176., 136., 900., 74.],
            c.t("Бойцы сета", "Set fighters"),
            TEXT,
            false,
        );
        c.button(
            [1510., 136., 314., 74.],
            Back,
            c.t("К матчам", "Back to matches"),
            false,
        );
        let mut count = 0;
        for (side, stats) in d.fighters.iter().enumerate() {
            count = count.max(stats.len());
            let x = 176. + side as f32 * 848.;
            let p = &d.header.players[side];
            c.text(
                [x, 220., 454., 70.],
                &p.nick,
                if p.won { GOLD } else { TEXT },
                false,
            );
            c.text(
                [x + 472., 220., 164., 70.],
                c.t("Победы", "Wins"),
                METADATA,
                true,
            );
            c.text(
                [x + 636., 220., 164., 70.],
                c.t("Матчи", "Matches"),
                METADATA,
                true,
            );
            for (i, f) in stats.iter().skip(start).take(6).enumerate() {
                let y = 296. + i as f32 * 118.;
                c.rect(
                    [x, y, 800., 116.],
                    if i % 2 == 0 { ROW_ALT } else { BACKGROUND },
                );
                c.portrait(f.portrait, 0, x + 12., y + 14., 88., false);
                c.text([x + 126., y, 344., 116.], &f.name, TEXT, false);
                c.text(
                    [x + 472., y, 164., 116.],
                    &f.wins.to_string(),
                    METADATA,
                    true,
                );
                c.text(
                    [x + 636., y, 164., 116.],
                    &f.played.to_string(),
                    METADATA,
                    true,
                );
            }
        }
        if count > 6 {
            c.button(
                [1320., 1040., 240., 72.],
                StatsPage(false),
                c.t("Выше", "Up"),
                false,
            );
            c.button(
                [1584., 1040., 240., 72.],
                StatsPage(true),
                c.t("Ниже", "Down"),
                false,
            );
        }
    }
    fn archive(&self, c: &mut Canvas) {
        use Target::*;
        if self.page.detail.is_some() {
            self.table(c);
            if let Some(d) = &self.page.detail
                && let Some(start) = self.stats
            {
                self.set_fighters(c, d, start);
                return;
            }
            if self.card.is_none() {
                return;
            }
            c.list
                .add_rect([0., 0.], [2000., 1300.], ImColor32::from_rgba(0, 0, 0, 190))
                .filled(true)
                .build();
            c.rect([16., 120., 1968., 1040.], PANEL);
        }
        if let Some((i, r)) = self
            .page
            .rows
            .iter()
            .enumerate()
            .find(|(_, r)| Some(r.id) == self.card)
        {
            c.hits.clear();
            c.button([36., 144., 264., 72.], Back, c.t("Назад", "Back"), false);
            c.text(
                [334., 144., 1332., 72.],
                &format!("{}    {}    {}", r.date, r.mode, r.duration),
                TEXT,
                true,
            );
            c.rect([36., 324., 1928., 398.], ROW_ALT);
            c.player(&r.players[0], 76., 376., 844., 256.);
            c.player(&r.players[1], 1080., 376., 844., 256.);
            c.score(r, [928., 376., 144., 256.]);
            c.text([36., 764., 1928., 100.], &r.arena, METADATA, true);
            if self.passive {
                if !r.quitality && r.players.iter().any(|p| p.score.is_empty()) {
                    c.text(
                        [36., 650., 1928., 60.],
                        c.t("Счёт неизвестен", "Score unknown"),
                        SECONDARY,
                        true,
                    );
                }
                c.text([36., 862., 1928., 80.], &r.status, SECONDARY, true);
                return;
            }
            if !r.status.is_empty() {
                c.text([36., 862., 1928., 80.], &r.status, SECONDARY, true);
                if self.page.waiting {
                    c.button(
                        [650., 962., 700., 88.],
                        Cancel,
                        c.cancel_label(self.replay),
                        false,
                    );
                } else if r.restorable {
                    c.button(
                        [782., 962., 436., 88.],
                        Restore(i),
                        c.t("Восстановить", "Restore"),
                        true,
                    );
                }
                return;
            }
            c.button(
                [if self.page.waiting { 420. } else { 552. }, 962., 436., 88.],
                Star(i),
                if r.favorite {
                    c.t("В избранном", "Favorited")
                } else {
                    c.t("В избранное", "Add to favorites")
                },
                r.favorite,
            );
            if !r.quitality && r.players.iter().any(|p| p.score.is_empty()) {
                c.text(
                    [36., 650., 1928., 60.],
                    c.t("Счёт неизвестен", "Score unknown"),
                    SECONDARY,
                    true,
                );
            }
            if self.page.waiting {
                c.button(
                    [880., 962., 700., 88.],
                    Cancel,
                    c.cancel_label(self.replay),
                    false,
                );
            } else {
                if self.online {
                    c.text(
                        [36., 1074., 1928., 76.],
                        c.t(
                            "Перед просмотром игра выйдет из сетевого режима.",
                            "The game will leave online mode before playback.",
                        ),
                        SECONDARY,
                        true,
                    );
                }
                c.button(
                    [1012., 962., 436., 88.],
                    Watch(i),
                    if self.online {
                        c.t("Выйти и смотреть", "Leave and watch")
                    } else {
                        c.t("Смотреть", "Watch")
                    },
                    true,
                );
            }
            return;
        }
        self.table(c);
    }

    fn sample_top(&self) -> f32 {
        610.
    }
    fn sample_count(&self) -> usize {
        (1100 - self.sample_top() as usize - 2 * HEADER_HEIGHT) / (2 * ROW_HEIGHT)
    }
    fn list_rows(&self, c: &mut Canvas, preview: bool) {
        use Target::*;
        let home = self.home();
        let (rows, a, count, y0) = if home {
            (&self.samples, self.home_start, HOME_ROWS, 738.)
        } else if preview {
            (
                &self.samples,
                self.sample_start,
                self.sample_count(),
                self.sample_top(),
            )
        } else {
            (
                &self.page.rows,
                self.first.saturating_sub(self.page.offset),
                ROWS,
                306. + self.history_inset(),
            )
        };
        let width = 1928.;
        let left = 36.;
        let header = if home { 40. } else { 2. * HEADER_HEIGHT as f32 };
        let height = 2. * ROW_HEIGHT as f32;

        let number = left + 2. * (ROW_INSET + DATE_INDENT) as f32;
        let number_span = if !preview && self.page.detail.is_some() {
            110.
        } else {
            0.
        };
        let date = number + number_span;
        let actions = 108.;
        let gap = 2. * COLUMN_GAP as f32;
        let first = left + 2. * (ROW_INSET + DATE_WIDTH) as f32 + gap + number_span;
        let player = (width
            - actions
            - number_span
            - 4. * ROW_INSET as f32
            - 5. * gap
            - 2. * RESULT_WIDTH as f32
            - 2. * (DATE_WIDTH + ARENA_WIDTH + DURATION_WIDTH) as f32)
            / 2.;
        let score = first + player + gap;
        let second = score + 2. * RESULT_WIDTH as f32 + gap;
        let arena = second + player + gap;
        let duration = arena + 2. * ARENA_WIDTH as f32 + gap;
        let indent = row_indent(c.slots);
        let fonts = c.ui.fonts().fonts();
        let body = c.ui.push_font(fonts[1]);
        {
            c.list.add_rect_filled_multicolor(
                [left, y0],
                [left + width, y0 + header],
                color(STEEL),
                color(STEEL),
                color(HEADER),
                color(HEADER),
            );
            if number_span > 0. {
                c.text(
                    [number, y0, number_span, header],
                    c.t("Матч", "Match"),
                    METADATA,
                    false,
                );
            }
            let personal = self.page.mine_left;
            let p1 = if personal {
                c.t("Я", "Me")
            } else {
                c.t("Игрок 1", "Player 1")
            };
            let p2 = if personal {
                c.t("Соперник", "Opponent")
            } else {
                c.t("Игрок 2", "Player 2")
            };
            let title_x = first + player - indent - c.ui.calc_text_size(p1)[0];
            let focused = c.focus == Some(MineLeft) && !self.passive;
            let ink = if focused {
                ACCENT
            } else if personal {
                TEXT
            } else {
                METADATA
            };
            if !self.passive {
                let area = [first, y0, player, header];
                c.hits.push((area, MineLeft));
                if focused {
                    c.frame(area, ACCENT);
                }
            }
            if personal {
                c.diamond(title_x - 13., y0 + header / 2., ink);
            }
            c.text([title_x, y0, player - indent, header], p1, ink, false);
            for (x, w, label) in [
                (date, first - date - gap, c.t("Дата", "Date")),
                (second + indent, player - indent, p2),
                (
                    arena,
                    2. * ARENA_WIDTH as f32,
                    c.t("Тип матча / Арена", "Match type / Arena"),
                ),
                (duration, 2. * DURATION_WIDTH as f32, c.t("Время", "Time")),
            ] {
                c.text([x, y0, w, header], label, METADATA, false);
            }
            c.text(
                [score, y0, 2. * RESULT_WIDTH as f32, header],
                c.t("Счёт", "Score"),
                METADATA,
                true,
            );
        }
        for (line, (i, r)) in rows.iter().enumerate().skip(a).take(count).enumerate() {
            let y = y0 + header + line as f32 * height;
            let rect = [left, y, width, height];
            let target = if home { LatestRow(i) } else { Row(i) };
            c.hits.push((rect, target));
            if (!preview && Some(r.id) == self.selected)
                || (home && Some(r.id) == self.home_selected)
            {
                c.list.add_rect_filled_multicolor(
                    [left, y],
                    [left + width, y + height],
                    color(ROW_SELECTED),
                    color(ROW_SELECTED),
                    color(ROW_HOVER),
                    color(ROW_HOVER),
                );
                c.rect(
                    [
                        left,
                        y + 2. * SELECTION_INSET as f32,
                        2. * SELECTION_WIDTH as f32,
                        height - 4. * SELECTION_INSET as f32,
                    ],
                    ACCENT,
                );
            } else if self.focus == Some(target) {
                c.rect(rect, ROW_HOVER);
            } else if line % 2 == 1 {
                c.rect(rect, ROW_ALT);
            }
            let center = y + height / 2.;
            let h = 2. * NICK_HEIGHT as f32;
            if !r.badge.is_empty() {
                c.list
                    .add_rect(
                        [left, y + 2.],
                        [left + width, y + height - 2.],
                        color(SET_OUTLINE),
                    )
                    .thickness(2.)
                    .build();
            }
            if r.playing {
                c.rect([left, y + height - 4., width, 4.], SEARCH_HIT);
            }
            if number_span > 0. {
                c.text(
                    [number, y, number_span, height],
                    &format!("#{}", r.number),
                    if r.found { SEARCH_HIT } else { METADATA },
                    false,
                );
                if r.found {
                    c.rect([number, center + 26., 64., 4.], SEARCH_HIT);
                }
            }
            let (day, time) = r.compact_date.split_once('\n').unwrap_or((&r.date, ""));
            let top = if r.status.is_empty() {
                center - h
            } else {
                center - 1.5 * h
            };
            c.text([date, top, first - date - gap, h], day, METADATA, false);
            {
                let _small = c.ui.push_font(fonts[2]);
                c.text(
                    [date, top + h, first - date - gap, h],
                    time,
                    SECONDARY,
                    false,
                );
                if !r.status.is_empty() {
                    c.text(
                        [date, top + 2. * h, first - date - gap, h],
                        &r.status,
                        if !r.badge.is_empty() {
                            SEARCH_HIT
                        } else {
                            SECONDARY
                        },
                        false,
                    );
                }
            }
            let span = 2. * ARENA_WIDTH as f32;
            if r.arena.is_empty() {
                c.text([arena, y, span, height], &r.mode, METADATA, false);
            } else if r.mode.is_empty() {
                c.text([arena, y, span, height], &r.arena, METADATA, false);
            } else {
                c.text([arena, center - h, span, h], &r.mode, METADATA, false);
                let _small = c.ui.push_font(fonts[2]);
                c.text([arena, center, span, h], &r.arena, SECONDARY, false);
            }
            c.result(r, [score, y, 2. * RESULT_WIDTH as f32, height]);
            {
                let _semi = c.ui.push_font(fonts[0]);
                c.player(&r.players[0], first, y + 4., player, height - 8.);
                c.player(&r.players[1], second, y + 4., player, height - 8.);
            }
            c.text(
                [duration, y, 2. * DURATION_WIDTH as f32, height],
                &r.duration,
                METADATA,
                false,
            );
            if !self.passive {
                c.row_actions(
                    r,
                    i,
                    [left + width - actions, y, actions, height],
                    self.page.waiting,
                    self.online,
                );
            }
            if !r.badge.is_empty() {
                c.text([left, y, number - left, height], ">", TEXT, true);
                continue;
            }
            if !r.status.is_empty() {
                continue;
            }
            if !self.passive {
                c.hits.push(([left, y, number - left, height], Star(i)));
            }
            let active = self.focus == Some(Star(i));
            let x = (left + number) / 2.;
            c.star(x, y + height / 2., r.favorite, active);
        }
        drop(body);
    }
    // The title describes the original selection, even after refining its filters.
    fn history_caption(&self, key: u8) -> String {
        if key == 240 {
            return if self.page.english {
                "Matchups"
            } else {
                "Матчапы"
            }
            .into();
        }
        if self.roster.is_some()
            && let Some(data) = &self.profile.roster
            && let Some(row) = data.rows.iter().find(|r| r.key == key)
        {
            return format!("{} · {}", row.fighter.name, row.score.played);
        }
        self.profile
            .trend
            .metric(key)
            .map(|m| m.hint.clone())
            .unwrap_or_default()
    }

    fn history_inset(&self) -> f32 {
        if self.page.detail.is_none()
            && (self.page.summary.is_some() || self.query.segment.is_some())
        {
            HISTORY_INSET as f32
        } else {
            0.
        }
    }

    fn history_header(&self, c: &mut Canvas) {
        use Target::*;
        let segment = self.query.segment.is_some();
        let show = self.page.summary.is_some();
        let active = show && self.summary;
        let x = if segment {
            c.button(
                [36., 132., 256., 60.],
                ReturnStats,
                c.t("‹ К статистике", "‹ Back to stats"),
                false,
            );
            312.
        } else {
            36.
        };
        let fonts = c.ui.fonts().fonts();
        let _small = c.ui.push_font(fonts[2]);
        let heading = c.t("История матчей", "Match history");
        if segment {
            c.text(
                [x, 132., 382., 60.],
                &format!("{heading} · {}", self.page.matches_found),
                TEXT,
                false,
            );
            c.button(
                [1528., 132., 208., 60.],
                History,
                c.t("Вся история", "Full history"),
                false,
            );
        } else {
            c.text([x, 132., 382., 60.], heading, TEXT, false);
        }
        let caption = if segment {
            self.previous.as_ref().map_or("", |s| s.caption.as_str())
        } else if active {
            c.t("Личные онлайн-матчи", "Your online matches")
        } else {
            ""
        };
        let w = if segment { 1508. } else { 1728. } - x - 390.;
        c.text(
            [
                x + 390. + (w - c.ui.calc_text_size(caption)[0]).max(0.),
                132.,
                w,
                60.,
            ],
            caption,
            SECONDARY,
            false,
        );
        if show {
            c.panel_toggle(
                [1756., 132., 208., 60.],
                HistoryPanel,
                !active,
                !self.feedback.invalid_date(),
            );
        }
    }
    fn match_kinds(c: &Canvas) -> [&'static str; 8] {
        if c.english {
            [
                "All types",
                "All online",
                "King of the Hill",
                "Online 1v1",
                "Private",
                "Local",
                "Unknown type",
                "Survivor",
            ]
        } else {
            [
                "Все типы",
                "Все онлайн",
                "Царь горы",
                "Онлайн 1 на 1",
                "Приватные",
                "Локальные",
                "Без типа",
                "Последний герой",
            ]
        }
    }
    fn match_kinds_layout(&self, c: &mut Canvas) {
        c.hits.clear();
        let top = if self.history_inset() > 0. {
            348.
        } else {
            292.
        };
        let popup = [
            692.,
            top,
            374.,
            14. + Self::match_kinds(c).len() as f32 * 74.,
        ];
        c.rect(popup, PANEL);
        c.frame(popup, STAT_DIVIDER);
        for (i, label) in Self::match_kinds(c).iter().enumerate() {
            c.button(
                [702., top + 10. + i as f32 * 74., 354., 68.],
                Target::PickKind(i),
                label,
                i == self.query.kind as usize,
            );
        }
    }
    fn table(&self, c: &mut Canvas) {
        use Target::*;
        let q = &self.query;
        let dy = self.history_inset();
        let (fields_top, field_height, flags_top, flag_height) = if dy > 0. {
            (204., 62., 278., 62.)
        } else {
            (132., 72., 216., 68.)
        };
        if dy > 0. {
            self.history_header(c);
        }
        if let Some(detail) = &self.page.detail {
            c.hits.clear();
            self.set_header(c, detail);
        } else if self.summary
            && let Some(score) = &self.page.summary
        {
            c.score_panel(score, 204., 136.);
        } else {
            let (from, until) = self
                .date_draft
                .as_ref()
                .map_or((&q.from, &q.until), |dates| (&dates[0], &dates[1]));
            let fields = [
                (
                    &q.player,
                    c.t("Игрок / Steam ID", "Player / Steam ID"),
                    36.,
                    554.,
                ),
                (
                    &q.fighter,
                    c.t("Боец / вариация", "Fighter / variation"),
                    602.,
                    554.,
                ),
                (from, c.t("С ДД.ММ.ГГГГ", "From DD.MM.YYYY"), 1168., 392.),
                (until, c.t("По ДД.ММ.ГГГГ", "To DD.MM.YYYY"), 1572., 392.),
            ];
            for (i, (value, label, x, w)) in fields.iter().enumerate() {
                let active = self.edit == Some(i as u8);
                let text = if active {
                    format!("{value}|")
                } else if value.is_empty() {
                    label.to_string()
                } else {
                    value.to_string()
                };
                c.button(
                    [*x, fields_top, *w, field_height],
                    Edit(i as u8),
                    &text,
                    active,
                );
            }
            c.button(
                [
                    36.,
                    flags_top,
                    if q.segment.is_some() || self.passive {
                        402.
                    } else {
                        236.
                    },
                    flag_height,
                ],
                Favorites,
                c.t("Избранное", "Favorites"),
                q.favorites,
            );
            if q.segment.is_none() && !self.passive {
                c.button(
                    [284., flags_top, 154., flag_height],
                    Groups,
                    c.t("Сеты", "Sets"),
                    self.page.grouped,
                );
            }
            c.button(
                [450., flags_top, 230., flag_height],
                Recorded,
                c.t("С записью", "Recorded"),
                q.recorded,
            );
            let kinds = Self::match_kinds(c);
            c.button(
                [692., flags_top, 310., flag_height],
                MatchKind,
                kinds[q.kind as usize],
                q.kind != 0,
            );
            c.button(
                [1014., flags_top, 174., flag_height],
                Sort,
                if q.oldest_first {
                    c.t("Старые", "Oldest")
                } else {
                    c.t("Новые", "Newest")
                },
                false,
            );
            let outcomes = if c.english {
                [
                    "All results",
                    "Win",
                    "Loss",
                    "Draw",
                    "Interrupted",
                    "Unknown",
                ]
            } else {
                [
                    "Все исходы",
                    "Победа",
                    "Поражение",
                    "Ничья",
                    "Прерван",
                    "Неизвестно",
                ]
            };
            let sides = if c.english {
                ["My side", "Player 1", "Player 2", "Searched player"]
            } else {
                ["Моя сторона", "Игрок 1", "Игрок 2", "Игрок из поиска"]
            };
            c.button(
                [1200., flags_top, 242., flag_height],
                Outcome,
                outcomes[q.outcome as usize],
                q.outcome != 0,
            );
            c.button(
                [
                    1454.,
                    flags_top,
                    1964. - RESET_WIDTH - 12. - 1454.,
                    flag_height,
                ],
                Perspective,
                sides[q.perspective as usize],
                q.perspective != 0,
            );
            c.filter_reset(
                1964.,
                flags_top,
                flag_height,
                Clear,
                self.has_match_filters()
                    || q.favorites
                    || q.perspective != 0
                    || q.oldest_first
                    || self.date_draft.is_some(),
            );
        }
        self.list_rows(c, false);
        if self.page.total == 0 {
            let filtered =
                self.has_match_filters() || !q.hill_player.is_empty() || !q.hill_fighter.is_empty();
            c.text(
                [36., 568., 1928., 160.],
                if filtered {
                    c.t(
                        "Совпадений нет. Измените запрос или сбросьте фильтры.",
                        "No matches. Change your search or clear filters.",
                    )
                } else if q.favorites {
                    c.t(
                        "В избранном пока нет записей. Снимите фильтр.",
                        "No favorites yet. Clear the filter.",
                    )
                } else {
                    c.t(
                        "История матчей пока пуста",
                        "No matches in your history yet",
                    )
                },
                SECONDARY,
                true,
            );
        } else {
            c.text(
                [36., 1110., 760., 66.],
                &format!(
                    "{}–{} / {}",
                    self.first + 1,
                    (self.first + ROWS).min(self.page.total),
                    self.page.total
                ),
                SECONDARY,
                false,
            );
            if self.page.detail.is_some() && self.page.total > 9 {
                let left = 580.;
                let w = 740.;
                c.rect([left, 1138., w, 8.], STEEL);
                let ratio = self.first as f32 / self.page.total.saturating_sub(ROWS).max(1) as f32;
                c.rect([left + ratio * (w - 22.), 1128., 22., 28.], GOLD);
                c.hits.push(([left, 1110., w, 66.], Track));
                if !self.query.all
                    && self
                        .page
                        .detail
                        .as_ref()
                        .is_some_and(|d| !d.header.status.is_empty())
                {
                    c.text(
                        [340., 1110., 210., 66.],
                        c.t("Найденные", "Found"),
                        ACCENT,
                        true,
                    );
                } else {
                    let label = self.jump.as_ref().map_or_else(
                        || c.t("К матчу №", "Go to #").to_owned(),
                        |s| format!("#{s}|"),
                    );
                    c.button([340., 1110., 210., 66.], Jump, &label, self.jump.is_some());
                }
            } else if q.segment.is_some() {
                let _small = c.ui.push_font(c.ui.fonts().fonts()[2]);
                c.text(
                    [510., 1110., 822., 66.],
                    &self.page.breakdown,
                    SECONDARY,
                    true,
                );
            } else if self.page.detail.is_none()
                && self.page.grouped
                && self.page.matches_found > self.page.total
            {
                c.text(
                    [800., 1110., 520., 66.],
                    &format!("{} {}", c.t("Матчей:", "Matches:"), self.page.matches_found),
                    SECONDARY,
                    true,
                );
            }
            if self.first > 0 {
                c.button(
                    [1364., 1110., 294., 66.],
                    Scroll(false),
                    c.t("Выше", "Up"),
                    false,
                );
            }
            if self.first + ROWS < self.page.total {
                c.button(
                    [1670., 1110., 294., 66.],
                    Scroll(true),
                    c.t("Ниже", "Down"),
                    false,
                );
            }
        }
        if q.hints != HintKind::None && q.group.is_none() {
            let player = q.hints == HintKind::Players;
            let x = if player { 36. } else { 602. };
            let w = suggestion_width(player);
            let top = fields_top + field_height + 8.;
            let area = [x, top, w, 12. + 104. * self.page.hints.len() as f32];
            if !self.page.hints.is_empty() {
                c.rect(area, PANEL);
            }
            for (i, h) in self.page.hints.iter().enumerate() {
                c.suggestion(
                    [x + 6., top + 6. + i as f32 * 104., w - 12., 104.],
                    Hint(i),
                    h,
                );
            }
            if !self.page.hints.is_empty() {
                c.frame(area, GOLD);
            }
        }
    }

    fn controls(&self, c: &mut Canvas) {
        c.text(
            [36., 272., 1928., 96.],
            c.t("СКОРОСТЬ ПРОСМОТРА", "PLAYBACK SPEED"),
            SECONDARY,
            true,
        );
        for (i, label) in ["×0.25", "×0.5", "×1", "×2", "×4"].iter().enumerate() {
            c.button(
                [226. + 312. * i as f32, 408., 300., 96.],
                Target::Control(i as u8 + 1),
                label,
                self.speed == i as u8,
            );
        }
        c.button(
            [522., 602., 472., 88.],
            Target::Control(PAUSE),
            if self.paused {
                c.t("Продолжить", "Resume")
            } else {
                c.t("Пауза", "Pause")
            },
            self.paused,
        );
        if self.paused {
            c.button(
                [1006., 602., 472., 88.],
                Target::Control(STEP),
                c.t("Один кадр", "One frame"),
                false,
            );
        } else {
            c.text(
                [1006., 602., 472., 88.],
                c.t("Шаг доступен на паузе", "Pause to step"),
                METADATA,
                true,
            );
        }
        c.button(
            [678., 872., 644., 84.],
            Target::NextReplay,
            c.t("Выбрать следующую запись", "Choose next recording"),
            false,
        );
    }
    fn settings(&self, c: &mut Canvas) {
        use Target::*;
        let alternate = crate::speed::original();
        let key_button = |c: &mut Canvas, box_: [f32; 4], target: Target, label: &str| {
            if alternate.is_some() {
                c.rect(box_, CONTROL);
                c.text(box_, label, GOLD, true);
            } else {
                c.button(box_, target, label, false);
            }
        };
        c.text(
            [60., 148., 560., 72.],
            c.t("Сохранение повторов", "Save replays"),
            TEXT,
            false,
        );
        for (i, name) in [
            c.t("Выкл.", "Off"),
            c.t("Все", "All"),
            c.t("Только онлайн", "Online only"),
        ]
        .iter()
        .enumerate()
        {
            c.button(
                [656. + 432. * i as f32, 148., 420., 72.],
                Record(i as u8),
                name,
                self.page.recording == i as u8,
            );
        }
        c.text(
            [60., 228., 1880., 52.],
            c.t(
                "Лаунчер ведёт историю матчей даже без файлов повторов.",
                "The launcher keeps match history even if saving is off.",
            ),
            SECONDARY,
            false,
        );
        c.text(
            [60., 296., 560., 72.],
            c.t("Оверлей · RS / R3", "Overlay · RS / R3"),
            TEXT,
            false,
        );
        let shortcut_width = if alternate.is_some() { 636. } else { 420. };
        key_button(
            c,
            [656., 296., shortcut_width, 72.],
            Shortcut,
            &format!("Ctrl + {}", self.page.overlay.digit),
        );
        key_button(
            c,
            [668. + shortcut_width, 296., shortcut_width, 72.],
            Key(false, 5),
            &format!("{}   F{}", c.t("Справка", "Help"), self.page.overlay.help),
        );
        if alternate.is_none() {
            c.button(
                [1520., 296., 420., 72.],
                Reset,
                c.t("Вернуть Ctrl + 1", "Reset Ctrl + 1"),
                false,
            );
        }
        c.text(
            [
                60.,
                if alternate.is_some() { 424. } else { 392. },
                1400.,
                64.,
            ],
            if alternate.is_some() {
                c.t(
                    "Управление повтором · временные клавиши с Frame Lab",
                    "Replay controls · temporary shortcuts with Frame Lab",
                )
            } else {
                c.t(
                    "Клавиши просмотра · занятые клавиши меняются местами.",
                    "Replay controls · assigned keys swap places.",
                )
            },
            SECONDARY,
            false,
        );
        let keys = mkx_ipc::PlaybackKeys::new(self.page.speed, self.page.pause).numbers();
        let names = if c.english {
            ["Slower", "Normal speed", "Faster", "Pause", "One frame"]
        } else {
            ["Медленнее", "Скорость ×1", "Быстрее", "Пауза", "Один кадр"]
        };
        for (i, key) in keys.iter().enumerate() {
            let x = 60. + 378.4 * i as f32;
            c.text([x, 490., 366.4, 68.], names[i], SECONDARY, true);
            key_button(
                c,
                [x, 564., 366.4, 76.],
                Key(false, i as i32),
                &alternate.map_or_else(
                    || format!("F{key}"),
                    |a| mkx_ipc::LabKeys::label(a.playback[i]),
                ),
            );
        }
        if alternate.is_none() {
            c.button(
                [1480., 386., 460., 76.],
                Key(false, -1),
                c.t("Сбросить 5 клавиш", "Reset 5 keys"),
                false,
            );
        }
        if self.page.hud_enabled {
            c.text(
                [60., 665., 1250., 64.],
                c.t("Фреймдата", "Frame data"),
                SECONDARY,
                false,
            );
            let names = mkx_ipc::frame_labels(c.english);
            for (i, key) in self.page.hud.numbers().iter().enumerate() {
                let x = 60. + 473. * i as f32;
                c.text([x, 735., 461., 54.], names[i], SECONDARY, true);
                key_button(
                    c,
                    [x, 792., 461., 76.],
                    Key(true, i as i32),
                    &alternate.map_or_else(
                        || format!("Ctrl + F{key}"),
                        |a| mkx_ipc::LabKeys::label(a.hud[i]),
                    ),
                );
            }
            if alternate.is_none() {
                c.button(
                    [1480., 663., 460., 70.],
                    Key(true, -1),
                    c.t("Сбросить 4 сочетания", "Reset 4 shortcuts"),
                    false,
                );
            }
            for (i, hint) in mkx_ipc::frame_hints(c.english).iter().take(3).enumerate() {
                let y = 880. + i as f32 * 60.;
                c.text([60., y, 230., 60.], names[i], GOLD, false);
                c.text([290., y, 1650., 60.], hint, SECONDARY, false);
            }
        }
        c.button(
            [60., 1080., 560., 72.],
            Smooth,
            c.t("60 FPS в меню и роликах", "60 FPS in menus and scenes"),
            !self.page.overlay.native_fps,
        );
        c.text(
            [650., 1080., 1290., 72.],
            if self.page.overlay.native_fps {
                c.t(
                    "Выкл. · со следующего запуска игры",
                    "Off · next game launch",
                )
            } else {
                c.t("Вкл. · со следующего запуска игры", "On · next game launch")
            },
            SECONDARY,
            false,
        );
        #[cfg(windows)]
        {
            c.text(
                [60., 1160., 560., 52.],
                crate::relay::status(c.english),
                SECONDARY,
                false,
            );
            c.text(
                [650., 1160., 1290., 52.],
                c.t(
                    "Подключение и моды меняются в хабе после выхода из MKX.",
                    "Change connection settings and mods in the hub after closing MKX.",
                ),
                SECONDARY,
                false,
            );
        }
    }
}

// ImGui has one active context per process. Acquire this guard before
// creating a test composer so the composer is dropped before the lock.
#[cfg(test)]
fn lock_imgui() -> std::sync::MutexGuard<'static, ()> {
    static LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());
    LOCK.lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

#[cfg(test)]
mod tests {
    use super::*;
    use mkx_ipc::overlay::Row;

    #[test]
    fn passive_browse_preserves_selection_but_disarms_stale_actions() {
        use Target::*;
        let _imgui = lock_imgui();
        let mut composer = Composer::new().unwrap();
        for scene in [Scene::Demo, Scene::Fight] {
            let mut view = View::default();
            view.open(Scene::Menu);
            view.update(Page {
                total: 1,
                rows: vec![mkx_ipc::overlay::Row {
                    id: 42,
                    ..Default::default()
                }],
                ..Default::default()
            });
            view.query.player = "Test".into();
            view.selected = Some(42);
            view.focus = Some(Star(0));
            if scene == Scene::Demo {
                view.transition(scene);
            } else {
                view.open(scene);
            }
            assert!(view.passive);
            assert_eq!(view.query.player, "Test");
            assert_eq!(view.selected, Some(42));
            view.draw(&mut composer, &[]).unwrap();
            assert!(view.hits.iter().any(|(_, t)| *t == Tab(3)));
            assert!(!view.hits.iter().any(|(_, t)| !view.accepts(*t)));
            view.focus = Some(Row(0));
            view.input(Input::Key(Action::Accept));
            assert_eq!(view.card, Some(42));
            assert_eq!(view.focus, Some(Back));
            view.draw(&mut composer, &[]).unwrap();
            assert!(view.hits.iter().all(|(_, t)| *t == Back));
            for target in [
                Watch(0),
                Star(0),
                Restore(0),
                Cancel,
                Groups,
                MineLeft,
                Tab(2),
                NextReplay,
                Control(PAUSE),
                Record(1),
                ProfileStep(2),
                Smooth,
                Reset,
            ] {
                view.hits = vec![([0., 0., 40., 40.], target)];
                view.focus = Some(target);
                assert!(matches!(
                    view.input(Input::Key(Action::Accept)),
                    Effect::None
                ));
                assert!(matches!(
                    view.input(Input::Pointer(10., 10., true)),
                    Effect::None
                ));
            }
            if scene == Scene::Demo {
                view.transition(Scene::Menu);
                assert!(!view.passive && view.hits.is_empty());
                assert_eq!(view.card, Some(42));
                view.draw(&mut composer, &[]).unwrap();
                assert!(view.hits.iter().any(|(_, t)| *t == Watch(0)));
            }
        }
    }

    #[test]
    fn single_account_opens_without_a_second_action() {
        let mut v = View::default();
        v.open(Scene::Menu);
        v.page.account_avatar = Some(1);
        v.page.account_label = "Test".into();
        v.hits = vec![([0.; 4], Target::Account)];
        v.focus = Some(Target::Account);
        assert!(matches!(
            v.input(Input::Key(Action::Accept)),
            Effect::Request(Command::Profile { step: 0, .. })
        ));
        v.update(Page {
            profile: Some(Box::new(mkx_ipc::profile::Profile {
                position: 1,
                count: 1,
                ..Default::default()
            })),
            ..Default::default()
        });
        assert!(!v.account_menu && v.profile_visible());
    }

    #[test]
    fn cold_unselected_account_is_selected_once_without_opening_a_picker() {
        let mut v = View::default();
        v.open(Scene::Menu);
        v.page.account_label = "Choose profile".into();
        v.hits = vec![([0.; 4], Target::Account)];
        v.focus = Some(Target::Account);
        assert!(matches!(
            v.input(Input::Key(Action::Accept)),
            Effect::Request(Command::Profile { step: 0, .. })
        ));
        v.update(Page {
            profile: Some(Box::new(mkx_ipc::profile::Profile {
                generation: 15,
                position: 0,
                count: 1,
                accounts: vec![Default::default()],
                ..Default::default()
            })),
            ..Default::default()
        });
        assert!(matches!(
            v.single_account(),
            Some(Command::Profile {
                step: 2,
                generation: 15
            })
        ));
        assert!(v.single_account().is_none() && v.profile_visible());
    }

    #[test]
    fn opening_the_picker_and_confirming_keeps_the_selected_account() {
        let mut v = View::default();
        v.open(Scene::Menu);
        v.page.account_label = "Second".into();
        v.focus = Some(Target::Account);
        v.hits = vec![([0.; 4], Target::Account)];
        v.input(Input::Key(Action::Accept));
        let profile = mkx_ipc::profile::Profile {
            count: 2,
            position: 2,
            accounts: vec![
                Default::default(),
                mkx_ipc::profile::AccountChoice {
                    selected: true,
                    ..Default::default()
                },
            ],
            ..Default::default()
        };
        v.update(Page {
            profile: Some(Box::new(profile)),
            ..Default::default()
        });
        assert_eq!(v.focus, Some(Target::ProfileStep(3)));
        v.hits = vec![([0.; 4], Target::ProfileStep(3))];
        assert!(matches!(
            v.input(Input::Key(Action::Accept)),
            Effect::Request(Command::Profile { step: 0, .. })
        ));
    }

    #[test]
    fn demo_leaves_a_recent_card_for_history() {
        let mut view = View::default();
        view.open(Scene::Menu);
        view.recent_card = Some((1, Target::Recent(0), Box::default()));
        view.transition(Scene::Demo);
        view.update(Page {
            rows: vec![Row {
                id: 1,
                ..Default::default()
            }],
            total: 1,
            ..Default::default()
        });
        assert_eq!(view.focus, Some(Target::Back));
        assert!(matches!(
            view.input(Input::Key(Action::Dismiss)),
            Effect::Request(Command::Browse)
        ));
        assert_eq!(view.tab, 0);
        assert_eq!(view.focus, Some(Target::Tab(0)));
        assert!(view.passive && view.card.is_none());
    }

    #[test]
    fn account_without_selection_goes_to_profile_instead_of_an_empty_menu() {
        for count in [0, 2] {
            let mut view = View::default();
            view.open(Scene::Replay);
            view.profile.count = count;
            view.hits = vec![([0.; 4], Target::Account)];
            view.focus = Some(Target::Account);
            assert!(matches!(
                view.input(Input::Key(Action::Accept)),
                Effect::Request(_)
            ));
            assert_eq!(view.tab, 3);
            assert!(!view.account_menu);
        }
    }

    #[test]
    fn named_accounts_and_featured_fighters_use_the_visible_profile_generation() {
        let mut v = View::default();
        v.open(Scene::Menu);
        v.profile.generation = 73;
        v.page.account_label = "Choose profile".into();
        let press = |v: &mut View, target| {
            v.focus = Some(target);
            v.hits = vec![([0.; 4], target)];
            v.input(Input::Key(Action::Accept))
        };
        press(&mut v, Target::Account);
        assert!(v.account_menu);
        assert!(matches!(
            press(&mut v, Target::ProfileStep(3)),
            Effect::Request(Command::Profile {
                generation: 73,
                step: 3
            })
        ));
        assert!(!v.account_menu && v.profile_visible());
        v.profile.featured = vec![30, 0];
        v.profile.trend.preset = 3;
        v.tab = 4;
        assert!(matches!(
            press(&mut v, Target::Featured(0)),
            Effect::Request(Command::Period {
                generation: 73,
                preset: 0,
                ..
            })
        ));
        assert_eq!(v.roster.unwrap().expanded, Some(30));
        assert_eq!(v.focus, Some(Target::RosterCmd(RosterAction::Expand(30))));
        assert!(matches!(
            press(&mut v, Target::Featured(1)),
            Effect::Request(Command::Profile { .. })
        ));
        assert_eq!(v.roster.unwrap().source, 1);
        assert!(matches!(press(&mut v, Target::Featured(2)), Effect::None));
    }

    #[test]
    fn last_visible_opponent_and_fighter_open_the_correct_matchup() {
        use mkx_ipc::profile::{OPPONENTS, RIVAL_ROW, ROSTER_ROWS, RosterPage, RosterRow};
        let last = ROSTER_ROWS - 1;
        for (target, people) in [
            (Target::DuelName(last), true),
            (Target::DuelOpen(last), true),
            (Target::DuelOpen(last), false),
        ] {
            let mut view = View::default();
            view.open(Scene::Menu);
            view.tab = 3;
            view.select_section(if people { 2 } else { 1 });
            view.profile.roster = Some(Box::new(RosterPage {
                query: RosterQuery {
                    source: if people { OPPONENTS } else { 0 },
                    ..Default::default()
                },
                rows: (0..ROSTER_ROWS)
                    .map(|i| RosterRow {
                        key: if people {
                            RIVAL_ROW + i as u8
                        } else {
                            30 + 5 * i as u8
                        },
                        opponent: people.then_some(11 + i as i64),
                        ..Default::default()
                    })
                    .collect(),
                total: ROSTER_ROWS,
                ..Default::default()
            }));
            view.focus = Some(target);
            view.hits = vec![([0.; 4], target)];
            assert!(matches!(
                view.input(Input::Key(Action::Accept)),
                Effect::Request(Command::Profile { .. })
            ));
            let query = view.request_query().duel.unwrap();
            assert_eq!(query.against, people.then_some(11 + last as i64));
            assert_eq!(
                query.picks,
                [if people { 0 } else { 30 + 5 * last as u8 }, 0]
            );
        }
    }

    #[test]
    fn history_kind_popup_is_keyboard_accessible_and_clears() {
        let _imgui = lock_imgui();
        let mut composer = Composer::new().unwrap();
        for kind in [2, 7] {
            let mut v = View::default();
            v.open(Scene::Menu);
            v.draw(&mut composer, &[]).unwrap();
            v.focus = Some(Target::MatchKind);
            v.input(Input::Key(Action::Accept));
            v.draw(&mut composer, &[]).unwrap();
            assert_eq!(v.hits.len(), 8);
            assert!(v.hits.iter().all(|(_, t)| matches!(t, Target::PickKind(_))));
            for _ in 0..kind {
                v.input(Input::Key(Action::Down));
            }
            v.input(Input::Key(Action::Accept));
            assert_eq!(v.query.kind, kind);
            assert!(v.has_match_filters() && !v.mode_menu);
            v.draw(&mut composer, &[]).unwrap();
            v.focus = Some(Target::Clear);
            v.input(Input::Key(Action::Accept));
            assert!(!v.has_match_filters());
        }
    }

    #[test]
    fn mkx_mode_popup_traps_input_and_returns_to_the_selector() {
        use Target::*;
        let mut v = View::default();
        v.open(Scene::Menu);
        v.tab = 3;
        v.profile.position = 1;
        v.profile.count = 1;
        v.select_section(6);
        let _imgui = lock_imgui();
        let mut composer = Composer::new().unwrap();
        v.draw(&mut composer, &[]).unwrap();
        assert!(v.hits.iter().any(|(_, t)| *t == ChooseMode));
        v.focus = Some(ChooseMode);
        for cancel in [true, false] {
            v.input(Input::Key(Action::Accept));
            v.draw(&mut composer, &[]).unwrap();
            assert!(
                v.mode_menu
                    && v.hits.len() == 3
                    && v.hits.iter().all(|(_, t)| matches!(t, ProfileMode(_)))
            );
            v.input(Input::Key(Action::Down));
            assert_eq!(v.focus, Some(ProfileMode(1)));
            if cancel {
                v.input(Input::Key(Action::Dismiss));
                assert_eq!(v.profile_mode, 0);
            } else {
                assert!(matches!(
                    v.input(Input::Key(Action::Accept)),
                    Effect::Request(Command::Profile { .. })
                ));
                assert_eq!(v.roster.unwrap().source, 2);
            }
            assert!(!v.mode_menu);
            assert_eq!(v.focus, Some(ChooseMode));
            v.draw(&mut composer, &[]).unwrap();
        }
        v.select_section(7);
        v.draw(&mut composer, &[]).unwrap();
        assert!(!v.hits.iter().any(|(_, t)| *t == ChooseMode));
    }

    #[test]
    fn home_row_actions_use_personal_matches_not_the_previous_archive_page() {
        let mut v = View::default();
        v.open(Scene::Replay);
        v.tab = 4;
        v.page.rows.push(mkx_ipc::overlay::Row {
            id: 42,
            ..Default::default()
        });
        v.samples.push(mkx_ipc::overlay::Row {
            id: 81,
            ..Default::default()
        });
        assert!(v.request_query().preview_home);
        v.focus = Some(Target::Star(0));
        v.hits = vec![([0.; 4], Target::Star(0))];
        assert!(matches!(
            v.input(Input::Key(Action::Accept)),
            Effect::Request(Command::Favorite {
                id: 81,
                value: true
            })
        ));
        v.focus = Some(Target::Watch(0));
        v.hits = vec![([0.; 4], Target::Watch(0))];
        assert!(matches!(
            v.input(Input::Key(Action::Accept)),
            Effect::Request(Command::Watch(81))
        ));
    }

    #[test]
    fn home_scroll_follows_visible_rows_without_changing_archive_selection() {
        use Target::*;
        let mut v = View::default();
        v.open(Scene::Menu);
        v.tab = 4;
        v.selected = Some(77);
        v.profile.recent = (0..10)
            .map(|id| mkx_ipc::profile::Recent {
                id,
                ..Default::default()
            })
            .collect();
        v.samples = (91..101)
            .map(|id| mkx_ipc::overlay::Row {
                id,
                ..Default::default()
            })
            .collect();
        v.hits = vec![([0.; 4], Recent(9))];
        assert!(matches!(v.focus_latest(9), Effect::Draw));
        assert_eq!(v.home_start, 10 - HOME_ROWS);
        for i in (0..9).rev() {
            v.navigate(Action::Up);
            assert_eq!(v.focus, Some(LatestRow(i)));
            assert!((v.home_start..v.home_start + HOME_ROWS).contains(&i));
        }
        for i in 1..10 {
            v.navigate(Action::Down);
            assert_eq!(v.focus, Some(LatestRow(i)));
            assert!((v.home_start..v.home_start + HOME_ROWS).contains(&i));
        }
        for _ in 0..15 {
            v.input(Input::Scroll(false));
        }
        assert_eq!(v.home_start, 0);
        assert!(matches!(v.focus_latest(9), Effect::Draw));
        assert_eq!(v.home_start, 10 - HOME_ROWS);
        assert_eq!(v.selected, Some(77));
        assert!(matches!(v.focus_latest(10), Effect::None));
    }

    #[test]
    fn quitality_strip_reserves_full_labels_and_navigates_both_rows() {
        use Target::*;
        use mkx_ipc::overlay::QUITALITY;
        let mut v = View::default();
        v.open(Scene::Menu);
        v.tab = 4;
        for mask in 0..1024 {
            v.profile.recent = (0..10)
                .map(|i| mkx_ipc::profile::Recent {
                    score: if mask & (1 << i) != 0 {
                        QUITALITY
                    } else {
                        "1:2"
                    }
                    .into(),
                    ..Default::default()
                })
                .collect();
            v.hits = profile::recent_rects(&v.profile.recent, 0.)
                .enumerate()
                .map(|(i, rect)| (rect, Recent(i)))
                .collect();
            for (i, &([x, y, w, h], _)) in v.hits.iter().enumerate() {
                let min = if mask & (1 << i) != 0 {
                    RESULT_LONG
                } else {
                    RESULT_SHORT
                };
                assert!(w >= 2. * min as f32);
                assert!(x >= 94. && x + w <= 1017.01 && y >= 338. && y + h <= 406.);
                if i > 0 {
                    let [a, b, width, height] = v.hits[i - 1].0;
                    assert!(x > a + width || y > b + height);
                }
            }
        }
        v.focus = Some(Recent(4));
        v.navigate(Action::Down);
        assert_eq!(v.focus, Some(Recent(9)));
        v.navigate(Action::Up);
        assert_eq!(v.focus, Some(Recent(4)));
    }

    #[test]
    fn recent_match_focuses_table_then_card_returns_to_the_row_and_preserves_filters() {
        let mut v = View::default();
        v.open(Scene::Replay);
        v.tab = 4;
        v.query.favorites = true;
        v.profile.recent = (1..=10)
            .rev()
            .map(|id| mkx_ipc::profile::Recent {
                id,
                ..Default::default()
            })
            .collect();
        v.samples = (91..101)
            .map(|id| mkx_ipc::overlay::Row {
                id,
                ..Default::default()
            })
            .collect();
        v.page.total = 70;
        v.page.offset = 38;
        for i in 0..10 {
            let focus = Target::LatestRow(i);
            v.hits = vec![([0.; 4], Target::Recent(i))];
            v.focus = Some(Target::Recent(i));
            assert!(matches!(v.input(Input::Key(Action::Accept)), Effect::Draw));
            assert!(v.home() && v.card.is_none() && v.request_query().favorites);
            assert_eq!(v.home_selected, Some(v.samples[i].id));
            assert!((v.home_start..v.home_start + HOME_ROWS).contains(&i));
            assert_eq!(v.focus, Some(focus));
            v.hits = vec![([0.; 4], focus)];
            assert!(matches!(
                v.input(Input::Key(Action::Accept)),
                Effect::Request(Command::Browse)
            ));
            assert_eq!(v.request_query().recent, Some(10 - i as i64));
            assert!(!v.request_query().favorites);
            v.update(Page {
                total: 1,
                rows: vec![Row {
                    id: 93,
                    ..Default::default()
                }],
                ..Default::default()
            });
            assert_eq!(v.card, Some(93));
            assert!(matches!(
                v.input(Input::Key(Action::Dismiss)),
                Effect::Request(Command::Profile { step: 0, .. })
            ));
            assert!(v.home() && v.card.is_none() && v.request_query().favorites);
            assert_eq!(v.page.offset, 38);
            assert_eq!(v.focus, Some(focus));
        }
    }

    #[test]
    fn opponent_search_drill_and_back_do_not_change_archive_search() {
        use Target::*;
        use mkx_ipc::profile::{RIVAL_ROW, RosterPage, RosterRow};
        let mut v = View::default();
        v.open(Scene::Replay);
        v.tab = 3;
        v.profile.generation = 55;
        v.profile.position = 1;
        v.query.player = "original".into();
        let click = |v: &mut View, t| {
            v.hits = vec![([0., 0., 60., 52.], t)];
            v.input(Input::Pointer(35., 34., true))
        };
        assert!(matches!(
            click(&mut v, Section(2)),
            Effect::Request(Command::Profile { .. })
        ));
        click(&mut v, Edit(6));
        for c in "Игрок".chars() {
            assert!(matches!(
                v.input(Input::Char(c)),
                Effect::Request(Command::Profile { .. })
            ))
        }
        assert_eq!(v.request_query().player, "Игрок");
        v.profile.roster = Some(Box::new(RosterPage {
            query: v.roster.unwrap(),
            rows: vec![RosterRow {
                key: RIVAL_ROW,
                opponent: Some(47),
                ..Default::default()
            }],
            total: 1,
            ..Default::default()
        }));
        assert!(matches!(
            click(&mut v, Metric(RIVAL_ROW)),
            Effect::Request(Command::Browse)
        ));
        assert_eq!(v.request_query().against, Some(47));
        assert_eq!(v.request_query().segment, Some((55, 0)));
        v.query.player = "nested".into();
        click(&mut v, Clear);
        assert_eq!(v.request_query().against, Some(47));
        assert_eq!(v.request_query().segment, Some((55, 0)));
        assert!(v.request_query().player.is_empty());
        v.input(Input::Key(Action::Dismiss));
        assert_eq!(v.request_query().player, "Игрок");
        click(&mut v, RosterCmd(RosterAction::Compare(0)));
        assert_eq!(v.request_query().roster.unwrap().against, Some(47));
        v.input(Input::Key(Action::Dismiss));
        assert_eq!(v.request_query().roster.unwrap().source, 5);
        v.input(Input::Key(Action::Dismiss));
        assert_eq!(v.request_query().player, "original");
    }

    #[test]
    fn roster_scroll_tracks_the_current_column_from_the_first_to_last_row() {
        use Target::*;
        use mkx_ipc::profile::{OPPONENTS, Profile, RIVAL_ROW, RosterPage, RosterRow};
        let mut v = View::default();
        v.open(Scene::Menu);
        v.tab = 3;
        let _imgui = lock_imgui();
        let mut c = Composer::new().unwrap();
        let reply = |v: &mut View| {
            let query = v.roster.unwrap();
            let rows = (0..query.page_size())
                .map(|i| {
                    let j = query.offset + i;
                    if query.source == OPPONENTS {
                        RosterRow {
                            key: RIVAL_ROW + i as u8,
                            opponent: Some(10 + j as i64),
                            ..Default::default()
                        }
                    } else {
                        RosterRow {
                            key: (30 + 5 * j) as u8,
                            ..Default::default()
                        }
                    }
                })
                .collect();
            v.update(Page {
                profile: Some(Box::new(Profile {
                    generation: 12,
                    position: 1,
                    count: 1,
                    roster: Some(Box::new(RosterPage {
                        query,
                        rows,
                        total: 19,
                        ..Default::default()
                    })),
                    ..Default::default()
                })),
                ..Default::default()
            });
        };
        for source in [0, 1, 2, 3, 4, OPPONENTS] {
            v.roster = Some(RosterQuery {
                source,
                ..Default::default()
            });
            reply(&mut v);
            let n = v.roster.unwrap().page_size();
            v.focus = Some(match source {
                OPPONENTS => DuelOpen(n - 1),
                0 => Metric(30 + 5 * (n - 1) as u8),
                _ => ReadRow(n - 1),
            });
            for start in 1..=19 - n {
                v.draw(&mut c, &[]).unwrap();
                let input = if start % 2 == 0 {
                    Input::Scroll(true)
                } else {
                    Input::Key(Action::Down)
                };
                assert!(matches!(
                    v.input(input),
                    Effect::Request(Command::Profile { .. })
                ));
                assert_eq!(v.request_query().roster.unwrap().offset, start);
                reply(&mut v);
                let focused = v.focus.unwrap();
                assert_eq!(
                    View::roster_index(v.profile.roster.as_ref().unwrap(), focused),
                    Some(n - 1)
                );
            }
            assert!(matches!(v.input(Input::Scroll(true)), Effect::None));
            if source == OPPONENTS {
                v.draw(&mut c, &[]).unwrap();
                assert!(matches!(
                    v.input(Input::Key(Action::Accept)),
                    Effect::Request(_)
                ));
                assert_eq!(v.request_query().duel.unwrap().against, Some(28));
                v.duel = None;
            }
            v.focus = Some(
                View::roster_target(v.profile.roster.as_ref().unwrap(), 0, ReadRow(0)).unwrap(),
            );
            assert!(matches!(
                v.input(Input::Key(Action::Up)),
                Effect::Request(_)
            ));
            assert_eq!(v.roster.unwrap().offset, 18 - n);
        }
    }

    #[test]
    fn matchup_tab_remembers_criteria_without_reopening_a_picker_or_matrix() {
        let mut v = View::default();
        v.select_section(3);
        let chosen = DuelQuery {
            picks: [30, 36],
            against: Some(21),
            field: 3,
            search: "draft".into(),
            ..Default::default()
        };
        v.duel = Some(chosen.clone());
        v.select_section(5);
        v.set_search = "Player".into();
        v.set_key = "76561197960265730".into();
        v.select_section(4);
        v.select_section(5);
        assert_eq!(v.set_search, "Player");
        assert_eq!(v.set_key, "76561197960265730");
        v.select_section(3);
        assert_eq!(v.duel, Some(chosen.criteria()));
        v.duel = Some(Default::default());
        v.select_section(1);
        v.select_section(3);
        assert_eq!(v.duel, Some(Default::default()));
    }

    #[test]
    fn display_name_and_exact_selection_are_independent_in_all_search_fields() {
        use Target::*;
        for field in [0, 8, 9] {
            let mut v = View::default();
            v.open(Scene::Menu);
            if field == 8 {
                v.tab = 3;
                v.select_section(5);
            }
            const ID: &str = "76561197960265730";
            v.page.hints = vec![mkx_ipc::overlay::Hint {
                key: ID.into(),
                latest: "New · Nick".into(),
                label: "New · Nick · Previous".into(),
                ..Default::default()
            }];
            v.hits = vec![([0.; 4], Edit(field)), ([0.; 4], Hint(0))];
            v.focus = Some(Edit(field));
            v.input(Input::Key(Action::Accept));
            v.focus = Some(Hint(0));
            v.input(Input::Key(Action::Accept));
            let display = match field {
                0 => &v.query.player,
                8 => &v.set_search,
                _ => &v.query.hill_player,
            };
            assert_eq!(display, "New · Nick");
            let query = |v: &View| {
                if field == 9 {
                    v.request_query().hill_player
                } else {
                    v.request_query().player
                }
            };
            assert_eq!(query(&v), ID);
            v.edit = Some(field);
            v.edit_char('!');
            assert_eq!(query(&v), "New · Nick!");
        }
    }

    #[test]
    fn history_suggestions_scroll_separately_and_restart_on_edit() {
        use Target::*;
        let mut v = View::default();
        v.open(Scene::Menu);
        v.edit = Some(0);
        v.focus = Some(Edit(0));
        v.query.hints = HintKind::Players;
        v.page.more_hints = true;
        v.page.hints = vec![Default::default(); mkx_ipc::overlay::HINTS];
        v.first = 42;
        v.hits = vec![([0.; 4], Edit(0)), ([0.; 4], Hint(0))];
        assert!(matches!(
            v.input(Input::Scroll(true)),
            Effect::Request(Command::Browse)
        ));
        assert_eq!((v.first, v.query.hint_offset), (42, 1));
        v.focus = Some(Hint(0));
        v.input(Input::Key(Action::Up));
        assert_eq!(v.query.hint_offset, 0);
        v.focus = Some(Hint(mkx_ipc::overlay::HINTS - 1));
        v.input(Input::Key(Action::Down));
        assert_eq!(v.query.hint_offset, 1);
        v.input(Input::Char('v'));
        assert_eq!(v.query.hint_offset, 0);
        assert_eq!(v.query.player, "v");
        assert_eq!(v.focus, Some(Edit(0)));
        assert!(matches!(
            v.input(Input::Pointer(400., 200., true)),
            Effect::Draw
        ));
        assert_eq!(v.edit, None);
        assert_eq!(v.query.hints, HintKind::None);
        assert_eq!(v.focus, Some(Edit(0)));
    }

    #[test]
    fn opponent_hint_selects_one_handle_and_typing_releases_it() {
        use Target::*;
        use mkx_ipc::profile::{RIVAL_ROW, RosterPage, RosterRow};
        let _imgui = lock_imgui();
        let mut c = Composer::new().unwrap();
        let mut v = View::default();
        v.open(Scene::Menu);
        v.tab = 3;
        v.select_section(2);
        v.profile.position = 1;
        v.profile.count = 1;
        v.profile.roster = Some(Box::new(RosterPage {
            query: v.roster.unwrap(),
            total: 2,
            rows: (0..2)
                .map(|i| RosterRow {
                    key: RIVAL_ROW + i as u8,
                    opponent: Some(i + 1),
                    fighter: mkx_ipc::profile::Fighter {
                        name: "Alias".into(),
                        ..Default::default()
                    },
                    ..Default::default()
                })
                .collect(),
            ..Default::default()
        }));
        v.edit = Some(6);
        v.input(Input::Char('A'));
        v.draw(&mut c, &[]).unwrap();
        assert!(
            v.hits
                .iter()
                .all(|(_, t)| matches!(t, Edit(6) | ClearRival | RivalHint(_)))
        );
        for _ in 0..2 {
            v.input(Input::Key(Action::Down));
        }
        assert_eq!(v.focus, Some(RivalHint(1)));
        assert!(matches!(
            v.input(Input::Key(Action::Accept)),
            Effect::Request(_)
        ));
        assert_eq!(v.roster.unwrap().selected, Some(2));
        assert_eq!(v.opponent_search, "Alias");
        v.edit = Some(6);
        v.input(Input::Char('b'));
        assert!(v.roster.unwrap().selected.is_none());
    }

    #[test]
    fn matrix_arrows_cross_column_groups_and_wheel_keeps_a_visible_cell() {
        use Target::*;
        use mkx_ipc::profile::{Axis, Cell, DuelPage, MatrixPage};
        let mut v = View::default();
        v.open(Scene::Menu);
        v.tab = 3;
        v.select_section(4);
        let _imgui = lock_imgui();
        let mut c = Composer::new().unwrap();
        let mut pads = crate::overlay::Devices::default();
        let mut press = |v: &mut View, bits| {
            pads.route(0, 0, true);
            let (rest, action) = pads.route(0, bits, true);
            assert_eq!(rest, 0);
            v.input(Input::Key(action.unwrap()))
        };
        let reply = |v: &mut View| {
            let q = v.duel.clone().unwrap();
            let start = usize::from(q.matrix_page().unwrap()) * 7;
            let col = (33 - start).min(7);
            let p = DuelPage {
                query: q,
                matrix: Some(Box::new(MatrixPage {
                    rows: vec![Axis::default(); 33],
                    total: 33,
                    columns: vec![Axis::default(); col],
                    cells: vec![
                        Cell {
                            tone: 1,
                            ..Default::default()
                        };
                        33 * col
                    ],
                })),
                ..Default::default()
            };
            v.update(Page {
                profile: Some(Box::new(mkx_ipc::profile::Profile {
                    duel: Some(Box::new(p)),
                    position: 1,
                    count: 1,
                    ..Default::default()
                })),
                ..Default::default()
            });
        };
        reply(&mut v);
        v.draw(&mut c, &[]).unwrap();
        assert_eq!(v.focus, Some(MatrixCell(0, 0)));
        for _ in 0..32 {
            press(&mut v, 2);
        }
        assert_eq!(v.matrix_pos, [28, 32, 0]);
        for i in 1..=32 {
            if matches!(press(&mut v, 8), Effect::Request(_)) {
                reply(&mut v);
            }
            assert_eq!(v.duel.as_ref().unwrap().matrix_page(), Some((i / 7) as u8));
            assert_eq!(v.focus, Some(MatrixCell(32, i % 7)));
        }
        for i in (0..32).rev() {
            if matches!(press(&mut v, 4), Effect::Request(_)) {
                reply(&mut v);
            }
            assert_eq!(v.focus, Some(MatrixCell(32, i % 7)));
        }
        v.input(Input::Scroll(false));
        assert_eq!(v.matrix_pos, [27, 31, 0]);
    }

    #[test]
    fn matrix_last_pair_returns_to_same_row_and_partial_page() {
        use Target::*;
        use mkx_ipc::profile::{Axis, Cell, DuelPage, MatrixPage};
        let mut v = View::default();
        v.open(Scene::Replay);
        v.tab = 3;

        v.profile.generation = 3;
        v.profile.position = 1;
        v.duel = Some(DuelQuery::matrix());
        v.duel_origin = Some(Section(4));
        let mut q = v.duel.clone().unwrap();
        q.grid.as_mut().unwrap().page = 3;
        let mut p = DuelPage {
            query: q.clone(),
            matrix: Some(Box::new(MatrixPage {
                total: 33,
                ..Default::default()
            })),
            ..Default::default()
        };
        v.duel = Some(q);
        v.profile.duel = Some(Box::new(p.clone()));
        v.matrix_pos = [27, 32, 6];
        v.focus = Some(MatrixCell(32, 6));
        assert!(matches!(
            v.input(Input::Key(Action::Columns(true))),
            Effect::Request(_)
        ));
        p.query = v.duel.clone().unwrap();
        let grid = p.matrix.as_mut().unwrap();
        let axis = |i: u8| Axis {
            key: 30 + 5 * i,
            ..Default::default()
        };
        grid.rows = (0..33).map(axis).collect();
        grid.columns = (28..33).map(axis).collect();
        grid.cells = vec![
            Cell {
                tone: 1,
                tenths: 1000,
                wins: 1,
                ..Default::default()
            };
            165
        ];
        v.profile.duel = Some(Box::new(p));
        v.update(Page {
            profile: Some(Box::new(v.profile.clone())),
            ..Default::default()
        });
        assert_eq!(v.matrix_pos, [28, 32, 4]);
        v.hits = vec![([0., 0., 42., 42.], MatrixCell(32, 4))];
        assert!(matches!(
            v.input(Input::Key(Action::Accept)),
            Effect::Request(_)
        ));
        let query = v.duel.clone().unwrap();
        assert_eq!(query.picks, [190, 190]);
        v.profile.duel = Some(Box::new(DuelPage {
            query,
            ..Default::default()
        }));
        v.input(Input::Key(Action::Dismiss));
        assert_eq!(v.duel.as_ref().unwrap().matrix_page(), Some(4));
        assert_eq!(v.focus, Some(MatrixCell(32, 4)));
        assert_eq!(v.matrix_pos, [28, 32, 4]);
    }

    #[test]
    fn matchup_drill_preserves_both_picks_and_returns_to_the_rival_list() {
        use Target::*;
        use mkx_ipc::profile::{DuelPage, RIVAL_ROW, RosterPage, RosterRow};
        let mut v = View::default();
        v.open(Scene::Replay);
        v.tab = 3;
        v.profile.generation = 55;
        v.profile.position = 1;
        v.query.favorites = true;
        let click = |v: &mut View, t| {
            v.hits = vec![([0., 0., 60., 52.], t)];
            v.input(Input::Pointer(35., 34., true))
        };
        click(&mut v, Section(2));
        v.profile.roster = Some(Box::new(RosterPage {
            query: v.roster.unwrap(),
            total: 1,
            rows: vec![RosterRow {
                key: RIVAL_ROW,
                opponent: Some(47),
                ..Default::default()
            }],
            ..Default::default()
        }));
        click(&mut v, DuelOpen(0));
        assert!(v.request_query().roster.is_none());
        let mut query = v.request_query().duel.unwrap();
        assert_eq!(query.against, Some(47));
        query.picks = [32, 36];
        query.outcome = 2;
        v.duel = Some(query.clone());
        v.profile.duel = Some(Box::new(DuelPage {
            query: query.clone(),
            enabled: true,
            ..Default::default()
        }));
        assert!(matches!(
            click(&mut v, Metric(240)),
            Effect::Request(Command::Browse)
        ));
        assert_eq!(v.request_query().segment, Some((55, 2)));
        click(&mut v, Clear);
        assert_eq!(v.request_query().picks, [32, 36]);
        assert_eq!(v.request_query().against, Some(47));
        v.input(Input::Key(Action::Dismiss));
        assert_eq!(v.request_query().duel, Some(query));
        v.input(Input::Key(Action::Dismiss));
        assert_eq!(v.request_query().roster.unwrap().source, 5);
        assert!(v.query.favorites);
    }

    #[test]
    fn roster_drill_restores_the_expanded_fighter_and_archive_query() {
        use Target::*;
        use mkx_ipc::profile::{RosterPage, RosterRow};
        let mut v = View::default();
        v.open(Scene::Replay);
        v.tab = 3;
        v.profile.generation = 55;
        v.profile.position = 1;
        v.query.favorites = true;
        let click = |v: &mut View, t| {
            v.hits = vec![([0., 0., 60., 52.], t)];
            v.input(Input::Pointer(35., 34., true))
        };
        assert!(matches!(
            click(&mut v, Section(1)),
            Effect::Request(Command::Profile { .. })
        ));
        assert_eq!(v.request_query().roster, Some(RosterQuery::default()));
        v.profile.roster = Some(Box::new(RosterPage {
            rows: vec![RosterRow {
                key: 30,
                ..Default::default()
            }],
            total: 1,
            ..Default::default()
        }));
        assert!(matches!(
            click(&mut v, RosterCmd(RosterAction::Expand(30))),
            Effect::Request(Command::Profile { .. })
        ));
        let query = v.request_query().roster.unwrap();
        assert_eq!(query.expanded, Some(30));
        v.profile.roster = Some(Box::new(RosterPage {
            query,
            rows: [30, 31]
                .map(|key| RosterRow {
                    key,
                    ..Default::default()
                })
                .to_vec(),
            total: 2,
            ..Default::default()
        }));
        assert!(matches!(click(&mut v, Metric(32)), Effect::None));
        assert!(matches!(
            click(&mut v, Metric(31)),
            Effect::Request(Command::Browse)
        ));
        assert_eq!(v.request_query().segment, Some((55, 31)));
        assert!(v.request_query().roster.is_none() && !v.query.favorites);
        assert!(matches!(
            v.input(Input::Key(Action::Dismiss)),
            Effect::Request(Command::Profile { .. })
        ));
        assert!(v.query.favorites && v.tab == 3 && v.focus == Some(Metric(31)));
        assert_eq!(v.request_query().roster, Some(query));
        v.input(Input::Key(Action::Dismiss));
        assert!(v.roster.is_none() && v.focus == Some(Section(0)));
    }

    #[test]
    fn inline_matchup_picker_keeps_the_context_and_owns_input() {
        use Target::*;
        use mkx_ipc::profile::{DuelPage, RosterRow};
        let mut v = View::default();
        let _imgui = lock_imgui();
        let mut c = Composer::new().unwrap();
        v.open(Scene::Menu);
        v.tab = 3;
        v.select_section(3);
        v.profile.generation = 42;
        v.profile.position = 1;
        v.profile.count = 1;
        v.profile.duel = Some(Box::new(DuelPage {
            enabled: true,
            ..Default::default()
        }));
        v.samples = vec![Default::default(); 10];
        v.sample_start = 2;
        for field in [1u8, 2, 3] {
            v.draw(&mut c, &[]).unwrap();
            v.focus = Some(DuelCmd(field));
            assert!(matches!(
                v.input(Input::Key(Action::Accept)),
                Effect::Request(Command::Profile { .. })
            ));
            let q = v.request_query().duel.unwrap();
            assert_eq!(q.field, field);
            let mut profile = v.profile.clone();
            profile.duel = Some(Box::new(DuelPage {
                enabled: true,
                query: q,
                total: 7,
                choices: (0..5)
                    .map(|i| RosterRow {
                        key: 30 + i,
                        opponent: (field == 3).then_some(46),
                        ..Default::default()
                    })
                    .collect(),
                ..Default::default()
            }));
            v.update(Page {
                profile: Some(Box::new(profile)),
                ..Default::default()
            });
            v.draw(&mut c, &[]).unwrap();
            assert!(
                v.hits
                    .iter()
                    .all(|(_, t)| matches!(t, Edit(7)|DuelCmd(11..=13 | 20..=24)))
            );
            assert_eq!((v.samples.len(), v.sample_start), (10, 2));
            v.input(Input::Key(Action::Down));
            assert_eq!(v.focus, Some(DuelCmd(20)));
            v.input(Input::Char('a'));
            assert_eq!(v.focus, Some(Edit(7)));
            assert_eq!(v.request_query().duel.unwrap().search, "a");
            let cancel = if field == 1 {
                Input::Pointer(42., 714., true)
            } else {
                Input::Key(Action::Dismiss)
            };
            assert!(matches!(
                v.input(cancel),
                Effect::Request(Command::Profile { .. })
            ));
            let q = v.request_query().duel.unwrap();
            assert_eq!(q, DuelQuery::default());
            assert_eq!(v.focus, Some(DuelCmd(field)));
            assert!(v.edit.is_none());
            assert_eq!(v.sample_start, 2);
            v.profile.duel.as_mut().unwrap().query = q;
        }
        v.draw(&mut c, &[]).unwrap();
        assert!(!v.hits.iter().any(|(_, t)| matches!(t, DuelCmd(7..=10))));
    }

    #[test]
    fn previews_keep_their_own_scroll_and_restore_the_full_history_query() {
        use Target::*;
        let mut v = View::default();
        v.open(Scene::Replay);
        v.tab = 3;
        v.profile.generation = 42;
        v.profile.position = 1;
        v.query.favorites = true;
        v.query.player = "original".into();
        v.first = 33;
        let old = v.query.clone();
        let click = |v: &mut View, t| {
            v.hits = vec![([0., 0., 60., 52.], t)];
            v.input(Input::Pointer(35., 34., true))
        };
        for grouped in [false, true] {
            assert!(matches!(
                click(&mut v, Section(if grouped { 5 } else { 3 })),
                Effect::Request(Command::Profile { .. })
            ));
            let q = v.request_query();
            assert_eq!(q.preview_sets, grouped);
            assert_eq!(q.duel.is_some(), !grouped);
            let page = Page {
                profile: Some(Box::new(v.profile.clone())),
                total: 10,
                rows: (10..20)
                    .map(|id| mkx_ipc::overlay::Row {
                        id,
                        badge: if grouped { "FT5" } else { "" }.into(),
                        ..Default::default()
                    })
                    .collect(),
                ..Default::default()
            };
            v.update(page.clone());
            for _ in 0..15 {
                v.input(Input::Scroll(true));
            }
            assert_eq!(v.sample_start + v.sample_count(), 10);
            let start = v.sample_start;
            assert!(matches!(
                click(&mut v, MineLeft),
                Effect::Request(Command::MineLeft(true))
            ));
            v.update(Page {
                mine_left: true,
                ..page
            });
            assert!(v.page.mine_left);
            assert_eq!(v.sample_start, start);
            assert!(matches!(
                click(&mut v, MineLeft),
                Effect::Request(Command::MineLeft(false))
            ));
            v.page.mine_left = false;
            if !grouped {
                assert!(matches!(
                    click(&mut v, Star(9)),
                    Effect::Request(Command::Favorite {
                        id: 19,
                        value: true
                    })
                ));
            }
            click(&mut v, Row(9));
            assert_eq!(v.tab, 0);
            assert!(!v.query.favorites);
            if grouped {
                assert_eq!(v.query.group, Some(19));
                assert_eq!(v.query.segment, Some((42, mkx_ipc::profile::SETS)));
                v.page.detail = Some(Default::default());
                click(&mut v, LeaveSet);
                assert!(v.page.detail.is_none());
            } else {
                assert_eq!(v.card, Some(19));
                click(&mut v, Back);
            }
            assert_eq!(v.query, old);
            assert_eq!((v.tab, v.first, v.focus), (3, 33, Some(Row(9))));
        }
    }

    #[test]
    fn trend_filter_and_date_input_are_isolated_from_archive() {
        use Target::*;
        let mut v = View::default();
        v.open(Scene::Replay);
        v.tab = 3;
        v.profile.generation = 44;
        v.profile.position = 1;
        v.query.player = "previous".into();
        v.query.favorites = true;
        v.query.offset = 14;
        v.first = 15;
        v.selected = Some(1234);
        let old = v.query.clone();
        let click = |v: &mut View, t| {
            v.hits = vec![([0., 0., 60., 52.], t)];
            v.input(Input::Pointer(35., 34., true))
        };
        assert!(matches!(
            click(&mut v, Section(0)),
            Effect::Request(Command::Profile { .. })
        ));
        click(&mut v, Period(6));
        click(&mut v, Edit(4));
        for ch in "27.02.2024xx".chars() {
            v.input(Input::Char(ch));
        }
        click(&mut v, Edit(5));
        for ch in "01.03.2024".chars() {
            v.input(Input::Char(ch));
        }
        assert!(
            matches!(click(&mut v,ApplyDates),Effect::Request(Command::Period{from,until,..}) if from=="27.02.2024" && until=="01.03.2024")
        );
        assert_eq!(v.query, old);
        v.profile.trend.points.push(Default::default());
        v.profile.trend.points[0][1].enabled = true;
        v.custom = false;
        assert!(matches!(
            click(&mut v, Metric(11)),
            Effect::Request(Command::Browse)
        ));
        assert_eq!(v.query.segment, Some((44, 11)));
        assert!(!v.query.favorites && v.query.player.is_empty());
        click(&mut v, Clear);
        assert_eq!(v.query.segment, Some((44, 11)));
        v.input(Input::Key(Action::Dismiss));
        assert_eq!(v.query, old);
        assert_eq!(
            (v.first, v.selected, v.focus),
            (15, Some(1234), Some(Metric(11)))
        );
        let sets = Metric(mkx_ipc::profile::SETS);
        click(&mut v, Section(5));
        assert!(v.sets_open);
        assert!(matches!(click(&mut v, sets), Effect::None));
        v.profile.trend.sets = vec![Default::default(); 6];
        v.profile.trend.sets[0].enabled = true;
        assert!(matches!(
            click(&mut v, sets),
            Effect::Request(Command::Browse)
        ));
        assert_eq!(v.query.segment, Some((44, mkx_ipc::profile::SETS)));
        click(&mut v, Clear);
        assert_eq!(v.query.segment, Some((44, mkx_ipc::profile::SETS)));
        v.input(Input::Key(Action::Dismiss));
        assert_eq!(v.query, old);
        assert_eq!(v.focus, Some(sets));
        v.input(Input::Key(Action::Dismiss));
        assert!(!v.sets_open);
        assert_eq!(v.focus, Some(Section(0)));
        click(&mut v, Section(5));
        click(&mut v, sets);
        v.page.rows = vec![mkx_ipc::overlay::Row {
            id: 42,
            badge: "FT3".into(),
            ..Default::default()
        }];
        click(&mut v, Target::Row(0));
        assert_eq!(v.query.group, Some(42));
        v.open(Scene::Menu);
        assert_eq!(v.query, old);
        assert_eq!((v.first, v.selected), (15, Some(1234)));
    }

    #[test]
    fn profile_navigation_preserves_history_and_uses_current_generation() {
        use Target::*;
        let mut v = View::default();
        v.open(Scene::Replay);
        v.query.favorites = true;
        v.page.rows.push(mkx_ipc::overlay::Row {
            id: 45,
            ..Default::default()
        });
        v.selected = Some(45);
        v.hits = [
            Tab(3),
            Tab(0),
            ProfileStep(-1),
            ProfileStep(1),
            ProfileMode(0),
            ProfileMode(1),
            ProfileMode(2),
        ]
        .map(|t| ([0.; 4], t))
        .into();
        v.focus = Some(Tab(3));
        assert!(matches!(
            v.input(Input::Key(Action::Accept)),
            Effect::Request(Command::Profile { step: 0, .. })
        ));
        v.update(Page {
            profile: Some(Box::new(mkx_ipc::profile::Profile {
                position: 1,
                count: 2,
                generation: 37,
                ..Default::default()
            })),
            ..Default::default()
        });
        v.input(Input::Key(Action::Down));
        assert!(matches!(
            v.input(Input::Key(Action::Accept)),
            Effect::Request(Command::Profile {
                generation: 37,
                step: -1
            })
        ));
        v.input(Input::Key(Action::Down));
        v.input(Input::Key(Action::Right));
        v.input(Input::Key(Action::Accept));
        assert_eq!(v.profile_mode, 1);
        v.focus = Some(Tab(0));
        assert!(matches!(
            v.input(Input::Key(Action::Accept)),
            Effect::Request(Command::Browse)
        ));
        assert_eq!(v.page.rows[0].id, 45);
        assert_eq!(v.selected, Some(45));
        assert!(v.query.favorites);
    }

    #[test]
    fn player_grid_matches_the_desktop_with_partial_or_missing_art() {
        let desktop = include_str!("../../../../ui/theme.slint");
        let px = |name| {
            let prefix = format!("out property <length> {name}: ");
            desktop
                .lines()
                .find_map(|line| line.trim().strip_prefix(&prefix))
                .unwrap()
                .strip_suffix("px;")
                .unwrap()
                .parse::<f32>()
                .unwrap()
        };
        let full = px("portrait-size") + px("column-gap");
        let fallback = px("icon-size") + px("tight-gap");
        for slots in [&[0, 1][..], &[1, 0], &[1, 2]] {
            assert_eq!(row_indent(slots) / 2., full);
        }
        assert_eq!(row_indent(&[]) / 2., fallback);
        assert_eq!(player_indent(None) / 2., fallback);
        assert_eq!(player_indent(Some(256.)), 256. + 2. * px("column-gap"));
    }

    #[test]
    fn history_panels_share_the_viewport_and_allow_returning_to_the_same_match() {
        let mut v = View::default();
        v.open(Scene::Menu);
        v.query.fighter = "Cassie".into();
        v.query.segment = Some((1, 1));
        v.page.summary = Some(Default::default());
        v.page.total = 12;
        v.page.rows = (1..=12)
            .map(|id| Row {
                id,
                ..Default::default()
            })
            .collect();
        v.first = 4;
        v.selected = Some(7);
        let _imgui = lock_imgui();
        let mut composer = Composer::new().unwrap();
        let geometry =
            |view: &View, t: Target| view.hits.iter().find(|(_, id)| *id == t).map(|(r, _)| *r);
        v.focus = Some(Target::ReturnStats);
        v.draw(&mut composer, &[]).unwrap();
        let last = geometry(&v, Target::Row(4 + ROWS - 1)).unwrap();
        assert!(last[1] + last[3] <= 1110. - 12.);
        let first = geometry(&v, Target::Row(4)).unwrap();
        v.input(Input::Key(Action::Right));
        assert_eq!(v.focus, Some(Target::History));
        v.input(Input::Key(Action::Right));
        for show in [false, true, false] {
            assert_eq!(v.focus, Some(Target::HistoryPanel));
            v.input(Input::Key(Action::Accept));
            v.draw(&mut composer, &[]).unwrap();
            assert_eq!(geometry(&v, Target::Row(4)), Some(first));
            assert_eq!(geometry(&v, Target::Edit(0)).is_none(), show);
            assert!(geometry(&v, Target::ReturnStats).is_some());
            assert_eq!(v.query.fighter, "Cassie");
            assert_eq!(v.query.segment, Some((1, 1)));
            assert_eq!((v.selected, v.first), (Some(7), 4));
        }
        v.input(Input::Key(Action::Down));
        assert_eq!(v.focus, Some(Target::Edit(0)));
        v.input(Input::Key(Action::Up));
        assert_eq!(v.focus, Some(Target::HistoryPanel));
        v.page.summary = None;
        v.draw(&mut composer, &[]).unwrap();
        assert!(geometry(&v, Target::HistoryPanel).is_none());
        assert!(geometry(&v, Target::ReturnStats).is_some());
    }

    #[test]
    fn reopening_preserves_archive_filters_scroll_and_selected_match() {
        let mut v = View::default();
        v.open(Scene::Menu);
        v.query = Query {
            player: "Player".into(),
            fighter: "Кэсси".into(),
            oldest_first: true,
            favorites: true,
            offset: 75,
            ..Default::default()
        };
        let page = |q: &Query, total: usize| {
            let offset = q.page_offset(total);
            Page {
                total,
                offset,
                rows: (offset..total)
                    .take(mkx_ipc::overlay::PAGE)
                    .map(|id| Row {
                        id: id as u64,
                        favorite: true,
                        ..Default::default()
                    })
                    .collect(),
                ..Default::default()
            }
        };
        v.first = 80;
        v.update(page(&v.query, 120));
        v.focus = Some(Target::Row(6));
        v.hits.push(([0.; 4], Target::Row(6)));
        v.input(Input::Key(Action::Accept));
        assert_eq!(v.card, Some(81));
        let query = v.query.clone();
        v.open(Scene::Replay);
        v.update(page(&v.query, 120));
        v.focus = Some(Target::Tab(0));
        v.hits = vec![([0.; 4], Target::Tab(0))];
        v.input(Input::Key(Action::Accept));
        assert_eq!(v.tab, 0);
        assert_eq!(v.query, query);
        assert_eq!(v.selected, Some(81));
        assert_eq!(v.first, 80);
        v.page.summary = Some(Default::default());
        for _ in 0..4 {
            let show = !v.summary;
            v.focus = Some(Target::HistoryPanel);
            v.hits = vec![([0., 0., 42., 42.], Target::HistoryPanel)];
            assert!(matches!(v.input(Input::Key(Action::Accept)), Effect::Draw));
            assert_eq!(v.summary, show);
            assert_eq!(v.query, query);
            assert_eq!((v.selected, v.first), (Some(81), 80));
        }
        // Removing the final favorite while its card is open must not leave
        // a stale action targeting a different row at that position.
        v.card = Some(81);
        v.focus = Some(Target::Star(6));
        v.update(page(&v.query, 81));
        assert_eq!(v.first, 81 - ROWS);
        assert_eq!(v.page.rows[v.first - v.page.offset..].len(), ROWS);
        assert!(v.card.is_none() && v.focus.is_none());
        assert!(matches!(v.input(Input::Key(Action::Accept)), Effect::None));
    }

    #[test]
    fn archive_keyboard_suggestions_and_queue_return_to_visible_targets() {
        use Target::*;
        use mkx_ipc::overlay::Hint as Suggestion;
        let mut v = View::default();
        v.open(Scene::Menu);
        v.page.hints = vec![Suggestion {
            label: "Scorpion".into(),
            key: "sc".into(),
            ..Default::default()
        }];
        v.hits = vec![([0.; 4], Edit(1)), ([0.; 4], Hint(0))];
        v.focus = Some(Edit(1));
        v.input(Input::Key(Action::Accept));
        for key in [Action::Dismiss, Action::Accept] {
            v.input(Input::Key(Action::Down));
            assert_eq!(v.focus, Some(Hint(0)));
            v.input(Input::Key(key));
            assert_eq!(v.focus, Some(Edit(1)));
            if key == Action::Dismiss {
                v.input(Input::Key(Action::Accept));
            }
        }
        assert_eq!(v.query.fighter_key, "sc");
        v.selected = Some(7);
        v.card = v.selected;
        v.focus = Some(Watch(0));
        v.update(Page {
            total: 1,
            rows: vec![mkx_ipc::overlay::Row {
                id: 7,
                ..Default::default()
            }],
            waiting: true,
            ..Default::default()
        });
        assert_eq!(v.focus, Some(Back));
        let _imgui = lock_imgui();
        let mut composer = Composer::new().unwrap();
        v.draw(&mut composer, &[]).unwrap();
        assert_eq!(v.hits.iter().filter(|(_, t)| *t == Cancel).count(), 1);
        assert!(!v.hits.iter().any(|(_, t)| matches!(t, Watch(_))));
        assert!(matches!(
            v.input(Input::Pointer(1150., 994., true)),
            Effect::Request(Command::Cancel { profile: false })
        ));
        v.focus = Some(Cancel);
        v.update(Page {
            waiting: false,
            ..v.page.clone()
        });
        assert_eq!(v.focus, Some(Back));
    }

    #[test]
    fn online_card_has_one_action_and_manual_return_can_be_cancelled() {
        let _imgui = lock_imgui();
        let mut composer = Composer::new().unwrap();
        for english in [false, true] {
            let mut view = View::default();
            view.open(Scene::OnlineMenu);
            view.update(Page {
                english,
                total: 1,
                rows: vec![Row {
                    id: 12,
                    ..Default::default()
                }],
                ..Default::default()
            });
            view.card = Some(12);
            view.focus = Some(Target::Watch(0));
            view.draw(&mut composer, &[]).unwrap();
            assert!(matches!(
                view.input(Input::Key(Action::Accept)),
                Effect::Request(Command::Watch(12))
            ));
            for manual_return in [false, true] {
                view.update(Page {
                    waiting: true,
                    manual_return,
                    ..view.page.clone()
                });
                view.draw(&mut composer, &[]).unwrap();
                assert!(!view.hits.iter().any(|(_, t)| matches!(t, Target::Watch(_))));
                assert!(matches!(
                    view.input(Input::Pointer(1110., 994., true)),
                    Effect::Request(Command::Cancel { profile: false })
                ));
            }
            view.open(Scene::Menu);
            assert!(!view.online);
        }
    }

    #[test]
    fn row_action_hits_do_not_open_the_card_or_bypass_online_confirmation() {
        let _imgui = lock_imgui();
        let mut composer = Composer::new().unwrap();
        for (restorable, available) in [(true, false), (false, true), (false, false)] {
            let mut view = View::default();
            view.open(Scene::Menu);
            view.update(Page {
                total: 1,
                rows: vec![mkx_ipc::overlay::Row {
                    id: 42,
                    status: if available { "" } else { "Unavailable" }.into(),
                    restorable,
                    ..Default::default()
                }],
                ..Default::default()
            });
            view.draw(&mut composer, &[]).unwrap();
            let rect = view
                .hits
                .iter()
                .find(|(_, t)| matches!(t, Target::Watch(0) | Target::Restore(0)))
                .map(|(r, _)| *r);
            assert_eq!(rect.is_some(), available || restorable);
            if let Some([x, y, w, h]) = rect {
                let click = || Input::Pointer(x + w / 2., y + h / 2., true);
                let effect = view.input(click());
                assert!(matches!(
                    (effect, restorable),
                    (Effect::Request(Command::Watch(42)), false)
                        | (Effect::Request(Command::Restore(42)), true)
                ));
                assert!(view.card.is_none());
                view.page.waiting = true;
                view.draw(&mut composer, &[]).unwrap();
                assert!(
                    !view
                        .hits
                        .iter()
                        .any(|(_, t)| matches!(t, Target::Watch(_) | Target::Restore(_)))
                );
                if available {
                    view.page.waiting = false;
                    view.online = true;
                    view.draw(&mut composer, &[]).unwrap();
                    assert!(!matches!(
                        view.input(click()),
                        Effect::Request(Command::Watch(_))
                    ));
                    assert_eq!(view.card, Some(42));
                }
            }
        }
    }

    #[test]
    fn unavailable_match_has_no_watch_or_star_action() {
        let _imgui = lock_imgui();
        let mut composer = Composer::new().unwrap();
        for restorable in [false, true] {
            let mut view = View::default();
            view.open(Scene::Menu);
            view.update(Page {
                total: 1,
                rows: vec![Row {
                    id: 22,
                    status: "Unavailable".into(),
                    restorable,
                    ..Default::default()
                }],
                ..Default::default()
            });
            view.draw(&mut composer, &[]).unwrap();
            assert!(!view.hits.iter().any(|(_, t)| matches!(t, Target::Star(_))));
            view.focus = Some(Target::Row(0));
            view.input(Input::Key(Action::Accept));
            view.draw(&mut composer, &[]).unwrap();
            assert_eq!(
                view.focus,
                Some(if restorable {
                    Target::Restore(0)
                } else {
                    Target::Back
                })
            );
            assert!(
                !view
                    .hits
                    .iter()
                    .any(|(_, t)| matches!(t, Target::Watch(_) | Target::Star(_)))
            );
            if restorable {
                assert!(matches!(
                    view.input(Input::Key(Action::Accept)),
                    Effect::Request(Command::Restore(22))
                ));
            }
            for target in [Target::Watch(0), Target::Star(0)] {
                view.focus = Some(target);
                assert!(matches!(
                    view.input(Input::Key(Action::Accept)),
                    Effect::None
                ));
            }
        }
    }

    #[test]
    fn last_favorite_returns_to_a_visible_filter_action() {
        let _imgui = lock_imgui();
        let mut composer = Composer::new().unwrap();
        for combined in [false, true] {
            let mut v = View::default();
            v.open(Scene::Menu);
            v.query.favorites = true;
            if combined {
                v.query.player = "A".into();
            }
            v.selected = Some(7);
            v.card = v.selected;
            v.focus = Some(Target::Star(0));
            v.update(Page::default());
            assert_eq!(v.selected, None);
            assert_eq!(v.card, None);
            assert_eq!(
                v.focus,
                Some(if combined {
                    Target::Clear
                } else {
                    Target::Favorites
                })
            );
            v.draw(&mut composer, &[]).unwrap();
            assert!(matches!(
                v.input(Input::Key(Action::Accept)),
                Effect::Request(Command::Browse)
            ));
            assert!(!v.query.favorites && !v.has_match_filters());
        }
    }

    #[test]
    fn favorite_hit_wins_over_the_underlying_row() {
        let _imgui = lock_imgui();
        let mut composer = Composer::new().unwrap();
        let mut v = View::default();
        v.open(Scene::Menu);
        for favorite in [false, true] {
            v.update(Page {
                total: 1,
                rows: vec![Row {
                    id: 15,
                    favorite,
                    ..Default::default()
                }],
                ..Default::default()
            });
            v.draw(&mut composer, &[]).unwrap();
            let ([x, y, w, h], _) = *v.hits.iter().find(|(_, t)| *t == Target::Star(0)).unwrap();
            assert!(matches!(
                v.input(Input::Pointer(x+w/2., y+h/2., true)),
                Effect::Request(Command::Favorite { id: 15, value }) if value != favorite
            ));
            assert!(v.card.is_none());
        }
    }

    #[test]
    fn hill_filters_switch_without_losing_the_rival() {
        let mut v = View::default();
        v.open(Scene::Menu);
        v.query.player = "original".into();
        v.hill_filters = true;
        v.edit = Some(9);
        v.edit_char('A');
        v.edit = Some(10);
        v.edit_char('K');
        assert_eq!(v.query.player, "original");
        assert_eq!(v.query.hill_player, "A");
        assert_eq!(v.query.hill_fighter, "K");
    }

    #[test]
    fn reset_keeps_the_outer_history_and_closes_suggestions() {
        use Target::*;
        let _imgui = lock_imgui();
        let mut c = Composer::new().unwrap();
        let mut v = View::default();
        v.open(Scene::Menu);
        v.query.player = "outer".into();
        v.query.favorites = true;
        v.query.group = Some(42);
        v.query.all = true;
        v.hill_filters = true;
        v.hill_key = "id".into();
        v.query.hill_player = "rival".into();
        v.query.hill_fighter = "fighter".into();
        v.page.detail = Some(mkx_ipc::overlay::Detail {
            hill: Some(Default::default()),
            ..Default::default()
        });
        v.edit = Some(9);
        v.query.hints = HintKind::Players;
        v.page.hints.push(Default::default());
        v.draw(&mut c, &[]).unwrap();
        let ([x, y, w, h], _) = *v.hits.iter().find(|(_, t)| *t == ResetHill).unwrap();
        assert!(matches!(
            v.input(Input::Pointer(x + w / 2., y + h / 2., true)),
            Effect::Request(Command::Browse)
        ));
        assert!(v.hill_filters && v.query.all && v.query.favorites);
        assert_eq!(v.query.group, Some(42));
        assert_eq!(v.query.player, "outer");
        assert!(v.request_query().hill_player.is_empty() && v.query.hill_fighter.is_empty());
        assert!(v.edit.is_none() && v.query.hints == HintKind::None);
        assert_eq!(v.focus, Some(Edit(9)));
        v.draw(&mut c, &[]).unwrap();
        assert!(!v.hits.iter().any(|(_, t)| *t == ResetHill));
    }

    #[test]
    fn profile_reset_clears_the_current_tab_and_its_preview_only() {
        use Target::*;
        let _imgui = lock_imgui();
        let mut c = Composer::new().unwrap();
        let mut v = View::default();
        v.open(Scene::Menu);
        v.tab = 3;
        v.profile.generation = 1;
        v.profile.position = 1;
        v.profile.count = 1;
        v.query.player = "outer".into();
        v.select_section(5);
        v.profile_filters = true;
        v.set_search = "name".into();
        v.set_key = "id".into();
        v.sample_start = 2;
        v.samples.push(Default::default());
        v.draw(&mut c, &[]).unwrap();
        v.focus = Some(ResetSets);
        assert!(matches!(
            v.input(Input::Key(Action::Accept)),
            Effect::Request(Command::Profile { .. })
        ));
        assert!(v.request_query().player.is_empty());
        assert!(v.set_search.is_empty() && v.samples.is_empty() && v.profile_filters);
        assert_eq!(v.sample_start, 0);
        assert_eq!(v.focus, Some(Edit(8)));
        assert_eq!(v.query.player, "outer");

        v.select_section(3);
        v.profile_filters = true;
        let picked = DuelQuery {
            picks: [1, 6],
            against: Some(7),
            ..Default::default()
        };
        v.duel = Some(picked.clone());
        v.profile.duel = Some(Box::new(mkx_ipc::profile::DuelPage {
            query: picked,
            ..Default::default()
        }));
        v.sample_start = 2;
        v.samples.push(Default::default());
        v.draw(&mut c, &[]).unwrap();
        v.focus = Some(DuelCmd(10));
        assert!(matches!(
            v.input(Input::Key(Action::Accept)),
            Effect::Request(Command::Profile { .. })
        ));
        assert_eq!(v.duel, Some(DuelQuery::default()));
        assert_eq!(v.focus, Some(DuelCmd(1)));
        assert!(v.samples.is_empty() && v.profile_filters);
        assert_eq!(v.sample_start, 0);
        assert_eq!(v.query.player, "outer");
    }

    #[test]
    fn background_refresh_preserves_the_open_card_and_closes_an_empty_set() {
        let mut v = View::default();
        v.open(Scene::Menu);
        v.library = Some((2, 0, 40));
        v.query.group = Some(40);
        v.query.all = true;
        v.query.favorites = true;
        let page = |head, start| Page {
            total: 40,
            grouped: true,
            detail: Some(mkx_ipc::overlay::Detail {
                header: Row {
                    id: head,
                    ..Default::default()
                },
                ..Default::default()
            }),
            rows: (start..start + 18)
                .map(|id| Row {
                    id,
                    ..Default::default()
                })
                .collect(),
            ..Default::default()
        };
        v.update(page(40, 40));
        v.first = 3;
        v.card = Some(45);
        v.selected = v.card;
        v.focus = Some(Target::Watch(5));
        let query = v.refresh_query();
        assert_eq!((query.group, query.anchor), (Some(45), Some(45)));
        let mut shifted = page(18, 41);
        shifted.offset = 21;
        shifted.anchor = Some(25);
        v.update(shifted);
        assert_eq!(v.query.group, Some(18));
        assert_eq!(v.library, Some((2, 0, 18)));
        assert_eq!(v.card, Some(45));
        assert_eq!((v.first, v.focus), (23, Some(Target::Watch(4))));
        let mut removed = page(18, 41);
        removed.offset = 21;
        removed.anchor = Some(25);
        removed.rows[4].status = "unavailable".into();
        removed.rows[4].restorable = true;
        v.update(removed);
        assert_eq!(v.focus, Some(Target::Restore(4)));
        v.update(Page::default());
        assert_eq!(v.focus, Some(Target::Favorites));
        assert!(v.card.is_none() && v.library.is_none() && v.selected.is_none());
        assert!(!v.query.all && v.query.group.is_none());
        assert!(v.refresh_query().anchor.is_none());
    }

    #[test]
    fn set_navigation_is_bounded_and_back_closes_only_one_layer() {
        let _imgui = lock_imgui();
        let mut c = Composer::new().unwrap();
        let mut v = View::default();
        v.open(Scene::Menu);
        let header = Row {
            id: 42,
            badge: "FT100".into(),
            ..Default::default()
        };
        v.update(Page {
            total: 1,
            grouped: true,
            rows: vec![header.clone()],
            ..Default::default()
        });
        v.draw(&mut c, &[]).unwrap();
        assert!(!v.hits.iter().any(|(_, t)| matches!(t, Target::Star(_))));
        v.input(Input::Key(Action::Down));
        assert!(matches!(
            v.input(Input::Key(Action::Accept)),
            Effect::Request(Command::Browse)
        ));
        assert_eq!(v.query.group, Some(42));
        let page = |offset| Page {
            total: 199,
            offset,
            grouped: true,
            detail: Some(mkx_ipc::overlay::Detail {
                header: header.clone(),
                ..Default::default()
            }),
            rows: (offset..offset + 18)
                .map(|i| Row {
                    id: 1000 + i as u64,
                    number: i + 1,
                    ..Default::default()
                })
                .collect(),
            ..Default::default()
        };
        v.update(page(0));
        v.draw(&mut c, &[]).unwrap();
        assert_eq!(v.focus, Some(Target::Row(0)));
        v.focus = Some(Target::StepSet(true));
        v.input(Input::Key(Action::Accept));
        assert_eq!(v.selected, Some(1001));
        v.draw(&mut c, &[]).unwrap();
        v.focus = Some(Target::StepSet(false));
        v.input(Input::Key(Action::Accept));
        assert_eq!(v.selected, Some(1000));
        v.draw(&mut c, &[]).unwrap();
        assert_eq!(
            v.hits
                .iter()
                .filter(|(_, t)| matches!(t, Target::ToGame(_)))
                .count(),
            9
        );
        v.input(Input::Key(Action::Accept));
        assert_eq!(v.card, Some(1000));
        v.draw(&mut c, &[]).unwrap();
        assert!(
            !v.hits
                .iter()
                .any(|(_, t)| matches!(t, Target::Row(_) | Target::Tab(_)))
        );
        v.input(Input::Key(Action::Dismiss));
        assert!(v.card.is_none() && v.page.detail.is_some());
        assert!(matches!(v.seek(198), Effect::Request(Command::Browse)));
        v.update(page(181));
        assert_eq!(v.selected, Some(1198));
        for x in [362., 1638.] {
            v.draw(&mut c, &[]).unwrap();
            v.input(Input::Pointer(x, 160., true));
            v.draw(&mut c, &[]).unwrap();
            assert_eq!(v.stats, Some(0));
            v.input(Input::Key(Action::Dismiss));
            assert!(v.stats.is_none() && v.page.detail.is_some());
            assert_eq!(v.selected, Some(1198));
            assert_eq!(v.focus, Some(Target::Fighters(x > 1000.)));
        }
        assert!(matches!(
            v.input(Input::Key(Action::Dismiss)),
            Effect::Request(Command::Browse)
        ));
        assert_eq!(v.query.group, None);
        assert_eq!(v.selected, Some(42));
        v.update(Page {
            total: 1,
            grouped: true,
            rows: vec![header.clone()],
            ..Default::default()
        });
        v.draw(&mut c, &[]).unwrap();
        assert!(matches!(
            v.input(Input::Key(Action::Accept)),
            Effect::Request(Command::Browse)
        ));
        assert_eq!(v.query.anchor, None);
        assert_eq!(v.query.offset, 0);
        v.update(page(0));
        assert_eq!(v.selected, Some(1000));
    }

    #[test]
    fn archive_selection_and_replay_bindings() {
        let _imgui = lock_imgui();
        let mut composer = Composer::new().unwrap();
        let mut v = View::default();
        v.open(Scene::Menu);
        v.update(Page {
            total: 40,
            rows: (0..18)
                .map(|id| Row {
                    id,
                    ..Default::default()
                })
                .collect(),
            ..Default::default()
        });
        let draw = |v: &mut View, c: &mut Composer| {
            v.draw(c, &[]).unwrap();
        };
        draw(&mut v, &mut composer);
        for (key, t) in [
            (Action::Down, Target::Row(0)),
            (Action::Right, Target::Star(0)),
            (Action::Left, Target::Row(0)),
            (Action::Down, Target::Row(1)),
            (Action::Up, Target::Row(0)),
            (Action::Up, Target::MineLeft),
            (Action::Up, Target::Tab(0)),
            (Action::Up, Target::Edit(0)),
        ] {
            v.input(Input::Key(key));
            assert_eq!(v.focus, Some(t));
        }
        let click = |v: &mut View, x, y| v.input(Input::Pointer(x, y, true));
        click(&mut v, 500., 420.);
        draw(&mut v, &mut composer);
        v.input(Input::Pointer(510., 430., false));
        draw(&mut v, &mut composer);
        assert!(matches!(
            v.input(Input::Key(Action::Accept)),
            Effect::Request(Command::Watch(0))
        ));
        v.input(Input::Key(Action::Dismiss));
        draw(&mut v, &mut composer);
        assert!(matches!(v.input(Input::Key(Action::Accept)), Effect::Draw));
        assert_eq!(v.card, Some(0));
        v.open(Scene::Menu);
        let last_loaded = v.page.rows.len() - ROWS;
        for _ in 0..last_loaded {
            assert!(matches!(v.input(Input::Scroll(true)), Effect::Draw));
        }
        assert!(matches!(
            v.input(Input::Scroll(true)),
            Effect::Request(Command::Browse)
        ));
        assert_eq!(v.query.offset, last_loaded + 1 - 5);
        v.open(Scene::Replay);
        v.paused = true;
        v.speed = 3;
        draw(&mut v, &mut composer);
        assert!(matches!(click(&mut v, 1200., 630.), Effect::Control(STEP)));
        let ([x, y, w, h], _) = v
            .hits
            .iter()
            .copied()
            .find(|(_, t)| *t == Target::Tab(2))
            .unwrap();
        click(&mut v, x + w / 2., y + h / 2.);
        assert_eq!(v.tab, 2);
        draw(&mut v, &mut composer);
        click(&mut v, 100., 580.);
        draw(&mut v, &mut composer);
        assert!(matches!(
            click(&mut v, 700., 570.),
            Effect::Request(Command::Bind {
                hud: false,
                action: 0,
                key: 2
            })
        ));
        assert_eq!(v.first, last_loaded + 1);
        assert!(v.paused && v.speed == 3);

        v.open(Scene::Practice);
        draw(&mut v, &mut composer);
        assert!(v.help && v.hits.iter().all(|(_, t)| *t == Target::Close));
        assert!(matches!(
            v.input(Input::Key(Action::Dismiss)),
            Effect::Control(EXIT)
        ));
        v.open(Scene::Replay);
        v.tab = 2;
        v.focus = Some(Target::Key(true, 3));
        assert!(matches!(v.input(Input::Help), Effect::Draw));
        draw(&mut v, &mut composer);
        assert!(matches!(v.input(Input::Key(Action::Dismiss)), Effect::Draw));
        assert!(!v.help && v.tab == 2 && v.paused && v.speed == 3);
        assert_eq!(v.focus, Some(Target::Key(true, 3)));
        // Exercise the same button edges as the game, including release
        // between presses. Reopen with the binding supplied by the launcher.
        for english in [false, true] {
            let mut pads = crate::overlay::Devices::default();
            let mut press = |v: &mut View, bits| {
                pads.route(0, 0, true);
                let (forwarded, action) = pads.route(0, bits, true);
                assert_eq!(forwarded, 0);
                v.input(Input::Key(action.unwrap()))
            };
            let mut page = Page {
                english,
                hud_enabled: true,
                ..Default::default()
            };
            for key in [4, 5] {
                v.open(Scene::Replay);
                v.update(page.clone());
                draw(&mut v, &mut composer);
                press(&mut v, 8);
                press(&mut v, 32);
                draw(&mut v, &mut composer);
                assert_eq!(v.tab, 2);
                for _ in 0..v.hits.len() {
                    if v.focus == Some(Target::Key(true, 3)) {
                        break;
                    }
                    press(&mut v, 2);
                }
                press(&mut v, 32);
                draw(&mut v, &mut composer);
                assert_eq!(v.focus, Some(Target::Choice(key)));
                press(&mut v, 8);
                assert!(matches!(
                    press(&mut v, 32),
                    Effect::Request(Command::Bind { hud: true, action: 3, key: n }) if n == key+1
                ));
                page.hud = page.hud.assign(3, key + 1);
                assert!(v.paused && v.speed == 3);
            }
        }
    }
}
