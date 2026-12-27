//! The UI and overlay share one display snapshot. The background worker is
//! the only reader of profile data and keeps at most one history in memory.
use super::*;
mod roster;
mod trend;
use mkx_archive::statistics::Trend;
use mkx_archive::{
    career, profiles,
    search::timestamp_label,
    statistics::{Cache, Match, Outcome, Pick, Record},
};
use mkx_ipc::profile::{DuelPage, DuelQuery, RosterAction, RosterQuery};
use mkx_ipc::profile::{Fighter, Mode, Profile, Recent, Score};
use mkx_record::{
    career::boards::Board,
    history::{GameProfile, SteamId},
    names,
};
use std::sync::{Arc, atomic::AtomicU64, mpsc};
pub(super) use trend::set_metrics;

#[derive(Default)]
struct Desk {
    saved_duel: DuelQuery,
    players: Option<Arc<mkx_archive::search::PlayerList>>,
    sources: roster::Sources,
    personal: Option<Arc<mkx_archive::statistics::PersonalResults>>,
    rival_search: String,
    rivals: Arc<[i64]>,
    period: Option<trend::Range>,
    trend: Option<Arc<Trend>>,
    opened: Option<(u64, u8, Arc<Trend>)>,
    generation: Arc<AtomicU64>,
    revision: u64,
    inputs: Option<(Option<SteamId>, Option<SteamId>, u64, bool)>,
    manual: Option<SteamId>,
    choices: Vec<SteamId>,
    neighbors: [Option<SteamId>; 2],
    page: Profile,
    tx: Option<mpsc::Sender<Job>>,
}

thread_local! { static DESK: RefCell<Desk> = RefCell::new(Desk::default()); }

struct Job {
    players: Option<Arc<mkx_archive::search::PlayerList>>,
    period: Option<trend::Range>,
    generation: u64,
    revision: u64,
    game: Option<SteamId>,
    steam: Option<SteamId>,
    manual: Option<SteamId>,
    ui: Weak<MainWindow>,
}

#[derive(Default)]
struct Display {
    choices: Vec<SteamId>,
    sources: roster::Sources,
    personal: Option<Arc<mkx_archive::statistics::PersonalResults>>,
    trend: Option<Arc<Trend>>,
    page: Profile,
    neighbors: [Option<SteamId>; 2],
}

pub(super) fn score(value: Option<Record>) -> Score {
    let Some(record) = value else {
        return Score {
            played: "—".into(),
            wins: "—".into(),
            losses: "—".into(),
            rate: "—".into(),
        };
    };
    let rate = record.win_rate().map_or_else(
        || "—".into(),
        |n| format!("{}{}{}%", n / 10, tr!(",", "."), n % 10),
    );
    Score {
        played: record.played().to_string(),
        wins: record.wins.to_string(),
        losses: record.losses.to_string(),
        rate,
    }
}

fn display_name(p: &GameProfile) -> String {
    let nick = mkx_ui::display_nickname(p.name.as_deref().unwrap_or_default());
    if nick.trim().is_empty() {
        format!(
            "{} · {:04}",
            tr!("Игрок", "Player"),
            (p.id.get() as u32) % 10000
        )
    } else {
        nick.chars().take(64).collect()
    }
}

fn mode_name(b: Board) -> &'static str {
    match b {
        Board::Ranked1v1 => tr!("Рейтинговый 1 на 1", "Ranked 1v1"),
        Board::Player1v1 => tr!("Матч 1 на 1", "Player 1v1"),
        Board::KOTH => tr!("Царь горы", "King of the Hill"),
        Board::Survivor => tr!("Последний герой", "Survivor"),
        Board::PlayerTeam => tr!("Командный матч", "Player Team"),
        Board::RankedTeam => tr!("Рейтинговый командный", "Ranked Team"),
        Board::CompetitiveLadder => tr!("Соревновательная башня", "Competitive Ladder"),
    }
}

fn fighter(pick: Pick) -> Fighter {
    let (portrait, variation) =
        art::fighter_slots(pick.fighter, pick.variation.unwrap_or_default());
    let name = names::ROSTER
        .iter()
        .find(|f| f.script == pick.fighter)
        .map_or("—", |f| {
            if mkx_locale::english() {
                f.en[0]
            } else {
                f.ru[0]
            }
        });
    Fighter {
        name: name.into(),
        portrait,
        variation,
    }
}

fn variation(p: Pick) -> String {
    let Some(v @ 1..=3) = p.variation else {
        return String::new();
    };
    names::ROSTER
        .iter()
        .find(|f| f.script == p.fighter)
        .map(|f| {
            if mkx_locale::english() {
                f.en[v]
            } else {
                f.ru[v]
            }
        })
        .unwrap_or_default()
        .into()
}

fn insights(t: &Trend) -> Vec<mkx_ipc::profile::Insight> {
    use mkx_ipc::profile::Insight;
    let mut list = Vec::with_capacity(4);
    for (i, o) in t.featured_opponents().into_iter().enumerate() {
        let mut v = Insight {
            title: if i == 0 {
                tr!("Частый соперник", "Frequent opponent")
            } else {
                tr!("Сложный соперник", "Toughest opponent")
            }
            .into(),
            ..Default::default()
        };
        if let Some((&token, r)) = o {
            v.rival = Some(token);
            v.name = roster::opponent_name(r);
            v.opponent_id = roster::duplicate_id(r);
            v.score = score(Some(r.results));
        }
        list.push(v);
    }
    for (i, pair) in t.highlights.iter().enumerate() {
        let mut v = Insight {
            title: if i == 0 {
                tr!("Лучший матчап", "Best matchup")
            } else {
                tr!("Худший матчап", "Worst matchup")
            }
            .into(),
            ..Default::default()
        };
        if let Some((picks, r)) = *pair {
            let [a, b] = picks.map(roster::Sources::picked_fighter);
            v.name = format!("{} vs {}", a.name, b.name);
            v.portraits = [a.portrait, b.portrait];
            v.picks = picks;
            v.score = score(Some(r));
        }
        list.push(v);
    }
    list
}

fn recent(m: &Match) -> Recent {
    let (result, outcome) = match m.result {
        Outcome::Win => (1, tr!("Победа", "Win")),
        Outcome::Loss => (-1, tr!("Поражение", "Loss")),
        Outcome::Draw => (0, tr!("Ничья", "Draw")),
        Outcome::Interrupted => (0, tr!("Матч прерван", "Interrupted")),
        Outcome::Unknown => (0, tr!("Итог неизвестен", "Unknown result")),
    };
    let opponent = m
        .name
        .as_deref()
        .map(mkx_ui::display_nickname)
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| tr!("Соперник", "Opponent").into())
        .chars()
        .take(64)
        .collect::<String>();
    let score = if m.quitality {
        mkx_ipc::overlay::QUITALITY.into()
    } else {
        m.score
            .map_or_else(|| "—".into(), |[a, b]| format!("{a}:{b}"))
    };
    let label = format!("{outcome}  {score}   ·   {opponent}");
    let caption = |p| {
        let mut f = fighter(p);
        let style = variation(p);
        if !style.is_empty() {
            f.name = format!("{} ({style})", f.name);
        }
        f
    };
    Recent {
        id: m.id,
        result,
        score,
        label,
        opponent,
        date: timestamp_label(m.saved),
        mine: m.mine.map(caption).unwrap_or_default(),
        theirs: m.theirs.map(caption).unwrap_or_default(),
        mode: online_mode(m.mode.as_deref())
            .unwrap_or(tr!("Онлайн", "Online"))
            .into(),
    }
}

fn load(home: &Path, job: &Job, cache: &mut Cache, active: impl Fn() -> bool) -> Option<Display> {
    let users = profiles::list(home).ok()?;
    let mut selection = profiles::Selection::default();
    selection.confirm(job.game);
    selection.choose(job.manual);
    let mut out = Display::default();
    let page = &mut out.page;
    page.count = users.len();
    let viewed = selection.view(job.steam, &users);
    let pos = users.iter().position(|p| Some(p.id) == viewed).unwrap_or(0);
    let start = pos
        .saturating_sub(2)
        .min(users.len().saturating_sub(mkx_ipc::profile::ACCOUNT_ROWS));
    for user in users
        .iter()
        .skip(start)
        .take(mkx_ipc::profile::ACCOUNT_ROWS)
    {
        out.choices.push(user.id);
        page.accounts.push(mkx_ipc::profile::AccountChoice {
            name: display_name(user),
            status: if Some(user.id) == job.game {
                tr!("В игре", "In game")
            } else if job.game.is_none() && Some(user.id) == job.steam {
                tr!("Активен в Steam", "Active in Steam")
            } else {
                tr!("Сохранённый профиль", "Saved profile")
            }
            .into(),
            selected: Some(user.id) == viewed,
        });
    }
    let Some(id) = viewed else {
        page.message = if users.is_empty() {
            tr!("Запустите MKX с открытым лаунчером. Профиль появится, когда игра подтвердит аккаунт Steam.",
            "Start MKX with the launcher open. Your profile will appear when the game confirms your Steam account.")
        } else {
            tr!("Для этого аккаунта пока нет профиля. Запустите MKX или выберите сохранённый профиль.",
            "No profile for this account yet. Start MKX or select a saved profile.")
        }.into();
        out.neighbors = [users.last().map(|p| p.id), users.first().map(|p| p.id)];
        return Some(out);
    };
    page.position = pos + 1;
    page.name = display_name(&users[pos]);
    out.neighbors = [
        Some(users[(pos + users.len() - 1) % users.len()].id),
        Some(users[(pos + 1) % users.len()].id),
    ];
    page.playing = job.game == Some(id);
    page.other = job.game.is_some() && !page.playing;
    page.steam_active = job.game.is_none() && job.steam == Some(id);
    page.status = if page.playing {
        tr!("В игре", "In game").into()
    } else if page.steam_active {
        tr!("Активен в Steam", "Active in Steam").into()
    } else if let Some(p) = users.iter().find(|p| Some(p.id) == job.game) {
        format!("{} — {}", tr!("В игре", "In game"), display_name(p))
    } else {
        tr!("Сохранённый профиль", "Saved profile").into()
    };
    if !active() {
        return None;
    }
    let snapshot = career::cached(home, id).ok().flatten();
    let overview = cache
        .query(home, id, job.revision, Default::default(), &active)
        .ok()
        .flatten();
    let totals = snapshot.as_ref().map(|s| s.career.totals);
    page.mkx = [
        totals.map(|s| s.online),
        totals.map(|s| s.offline),
        totals.and_then(|s| s.combined()),
    ]
    .map(|t| score(t.map(Record::from)));
    page.mkx_note = snapshot.as_ref().map_or_else(
        || tr!("Нет данных сохранения", "No save data").into(),
        |s| timestamp_label(s.updated),
    );
    page.local = score(overview.as_ref().map(|p| p.results));
    page.local_note = match overview.as_deref() {
        None => tr!("История недоступна", "History unavailable").into(),
        Some(p) if p.results.played() == 0 => tr!(
            "Сыграйте онлайн с открытым лаунчером",
            "Play online with the launcher open"
        )
        .into(),
        Some(p) => format!(
            "{}  {}     /     {}  {}",
            tr!("Серия побед", "Win streak"),
            p.current,
            tr!("Лучшая", "Best"),
            p.best
        ),
    };
    {
        let default_range = (0, String::new(), String::new());
        let range = job.period.as_ref().unwrap_or(&default_range);
        if let Some(p) = &overview {
            (page.trend, out.trend) = trend::build(p.history(), range, job.players.as_deref());
        } else {
            page.trend.note = page.local_note.clone();
        }
    }
    if let Some(p) = overview {
        out.personal = Some(p.history().personal());
        page.recent = p.recent.iter().take(10).map(recent).collect();
        let roster = p.history().profile_roster(snapshot.as_ref());
        page.featured = roster
            .top()
            .iter()
            .map(|f| {
                names::ROSTER
                    .iter()
                    .position(|n| n.script == f.pick.fighter)
                    .filter(|_| f.registered > 0)
                    .map_or(0, |i| Trend::fighter_key(i, 0))
            })
            .collect();
        page.variations = roster.top().iter().map(|f| variation(f.pick)).collect();
        page.top = roster.top().iter().map(|f| fighter(f.pick)).collect();
        out.sources.usage = Some(roster.fighters);
    }
    out.sources.game = snapshot.map(|s| s.career);
    if let Some(t) = out.trend.as_deref() {
        page.insights = insights(t);
    }
    page.avatar = page
        .top
        .first()
        .map_or_else(art::random_slot, |p| p.portrait);
    let boards = career::boards::cached(home, id).unwrap_or_default();
    for b in Board::ALL {
        let row = boards.get(&b);
        page.modes.push(Mode {
            name: mode_name(b).into(),
            score: score(row.map(|s| Record::from(s.standing.totals))),
            best: row.map_or_else(|| "—".into(), |s| s.standing.best_streak.to_string()),
            rank: row.map_or_else(|| "—".into(), |s| format!("#{}", s.standing.global_rank)),
            updated: row.map_or_else(|| "—".into(), |s| timestamp_label(s.updated)),
        });
    }
    Some(out)
}

fn worker(rx: mpsc::Receiver<Job>, generation: Arc<AtomicU64>) {
    let mut cache = Cache::system();
    let home = settings::history_dir();
    while let Ok(mut job) = rx.recv() {
        for latest in rx.try_iter() {
            job = latest
        }
        let n = job.generation;
        let active = || generation.load(Ordering::Acquire) == n;
        if !active() {
            continue;
        }
        let mut data = load(&home, &job, &mut cache, active).unwrap_or_else(|| {
            let mut out = Display::default();
            out.page.unavailable = true;
            out.page.message = tr!(
                "Не удалось открыть профили. Проверьте доступ к истории матчей.",
                "Could not open profiles. Check access to match history."
            )
            .into();
            out
        });
        if !active() {
            continue;
        }
        data.page.generation = n;
        let _ = job.ui.upgrade_in_event_loop(move |ui| {
            DESK.with_borrow_mut(|state| {
                if state.generation.load(Ordering::Acquire) != n {
                    return;
                }
                state.personal = data.personal;
                ui.set_prefer_versus(
                    state
                        .personal
                        .as_ref()
                        .is_some_and(|p| mkx_archive::art::about::versus(p.alien_predator)),
                );
                state.trend = data.trend;
                state.neighbors = data.neighbors;
                state.choices = data.choices;
                state.sources = data.sources;
                let query = state
                    .page
                    .roster
                    .as_ref()
                    .map(|r| r.query)
                    .unwrap_or_default();
                let duel = state.page.duel.take();
                state.page = data.page;
                if let Some(d) = duel {
                    state.page.duel = Some(state.duel(d.query));
                }
                if ui.get_roster_open() {
                    state.show_roster(query);
                }
                apply(&ui, &state.page);
                state.sources.apply_picker(&ui, state.trend.as_ref());
                if ui.get_roster_open() {
                    state.apply_rivals(&ui);
                }
            });
            ui.invoke_sync_history_score();
            overlay::changed();
        });
    }
}

// Only the first completed archive scan may start the profile worker.
// Opening either UI or polling Steam before then must not initialize SQLite.
pub(super) fn refresh_if_used(ui: &MainWindow) {
    if DESK.with_borrow(|st| st.tx.is_some()) {
        schedule(ui, false, false);
    }
}

pub(super) fn archive_ready(ui: &MainWindow, index: Option<&SearchIndex>) {
    DESK.with_borrow_mut(|st| st.players = index.map(|s| Arc::new(s.player_list(""))));
    schedule(ui, true, false);
}

fn schedule(ui: &MainWindow, changed: bool, force: bool) {
    let game = ipc::game_account()
        .and_then(|n| SteamId::try_from(0x0110_0001_0000_0000 | u64::from(n)).ok());
    let steam = ui
        .get_viewer()
        .parse::<u64>()
        .ok()
        .and_then(|id| SteamId::try_from(id).ok());
    let inputs = (game, steam, ipc::profile_revision(), mkx_locale::english());
    DESK.with_borrow_mut(|st| {
        if changed {
            st.revision = st.revision.wrapping_add(1)
        }
        if !force && !changed && st.inputs == Some(inputs) {
            return;
        }
        let switched = st.inputs.is_none_or(|(g, s, _, _)| (g, s) != (game, steam));
        if switched && game.is_some() {
            st.manual = None
        }
        st.inputs = Some(inputs);
        let generation = st.generation.fetch_add(1, Ordering::AcqRel) + 1;
        if switched || st.page.position == 0 {
            ui.set_duel_open(false);
            st.saved_duel = Default::default();
            ui.set_set_player(Default::default());
            ui.set_set_player_key(Default::default());
            ui.set_date_editor(false);
            st.sources = Default::default();
            st.rivals = Arc::default();
            st.personal = None;
            ui.set_prefer_versus(false);
            if !ui.get_from_trend() {
                ui.set_archive_score(Default::default());
            }
            st.trend = None;
            st.opened = None;
            st.page = Profile {
                loading: true,
                message: tr!("Загружаем профиль…", "Loading profile…").into(),
                ..Default::default()
            };
            apply(ui, &st.page);
        }
        if force {
            st.page.loading = true;
            apply(ui, &st.page);
        }
        let tx = st.tx.get_or_insert_with(|| {
            let (tx, rx) = mpsc::channel();
            let stamp = st.generation.clone();
            std::thread::spawn(move || worker(rx, stamp));
            tx
        });
        let _ = tx.send(Job {
            players: st.players.clone(),
            period: st.period.clone(),
            generation,
            game,
            steam,
            manual: st.manual,
            revision: st.revision,
            ui: ui.as_weak(),
        });
    });
}

pub(super) fn change(ui: &MainWindow, key: u64, step: i8) {
    if DESK.with_borrow_mut(|st| {
        if key != st.page.generation || step == 0 || st.page.loading {
            return false;
        }
        let choice = match step {
            -1 | 1 => st.neighbors[usize::from(step > 0)],
            2.. => st.choices.get((step - 2) as usize).copied(),
            _ => None,
        };
        let Some(id) = choice else {
            return false;
        };
        st.period = None;
        st.manual = Some(id);
        st.page.position = 0;
        true
    }) {
        schedule(ui, true, false);
    }
}

pub(super) fn period(ui: &MainWindow, generation: u64, preset: u8, from: String, until: String) {
    if from.len() > 10 || until.len() > 10 || preset > 6 {
        return;
    }
    if DESK.with_borrow_mut(|s| {
        if generation != s.page.generation || s.page.position == 0 {
            return false;
        }
        if let Some(r) = &mut s.page.roster
            && matches!(r.query.source, 0 | 5)
        {
            r.query.offset = 0;
            r.query.expanded = None;
        }
        // A new period ranks both axes again. Match the overlay's first page.
        if let Some(matrix) = s.page.duel.as_mut().and_then(|d| d.query.grid.as_mut())
            && !matrix.detail
        {
            matrix.page = 0;
        }
        s.period = Some((preset, from, until));
        true
    }) {
        schedule(ui, false, true)
    }
}

pub(super) fn segment(generation: u64, k: u8) -> Option<Arc<Trend>> {
    DESK.with_borrow_mut(|s| {
        if s.page.generation == generation && !s.page.loading && s.metric(k).is_some() {
            s.opened = Some((generation, k, s.trend.clone()?));
        }
        s.opened
            .as_ref()
            .filter(|(g, metric, _)| *g == generation && *metric == k)
            .map(|(_, _, t)| t.clone())
    })
}

fn viewed_owner() -> Option<SteamId> {
    DESK.with_borrow(|s| s.personal.as_ref().map(|p| p.owner))
}

// This affects presentation only. Account discovery still reads the game and Steam.
pub(super) fn viewer(ui: &MainWindow) -> SharedString {
    viewed_owner().map_or_else(|| ui.get_viewer(), |id| id.get().to_string().into())
}

pub(super) fn history_score(t: Option<&Trend>, ids: impl Iterator<Item = i64>) -> Option<Score> {
    let source = if let Some(t) = t {
        t.personal.clone()
    } else {
        DESK.with_borrow(|s| s.personal.clone())?
    };
    Some(score(Some(source.record(ids))))
}

pub(super) fn show_score(
    ui: &MainWindow,
    trend: Option<&Trend>,
    entries: &[Entry],
    indices: impl Iterator<Item = usize>,
) {
    let value = history_score(trend, indices.filter_map(|i| entries[i].match_id));
    ui.set_archive_score(value.as_ref().map(convert).unwrap_or_default());
}

pub(super) enum Projection {
    One(i64),
    Selected(Arc<Trend>, u8, Option<i64>, [u8; 2]),
}
impl Projection {
    pub(super) fn contains(&self, id: i64) -> bool {
        match self {
            Self::One(key) => *key == id,
            Self::Selected(t, k, rival, picks) => t.includes_pair(id, *k, *rival, *picks),
        }
    }
}

pub(super) fn account_header() -> (Option<i32>, String) {
    DESK.with_borrow(|st| {
        if st.page.position > 0 {
            (Some(st.page.avatar), st.page.name.clone())
        } else if st.page.count > 0 {
            (None, tr!("Выбрать профиль", "Choose profile").into())
        } else {
            (None, String::new())
        }
    })
}

pub(super) fn has_recent(id: i64) -> bool {
    DESK.with_borrow(|st| st.page.recent.iter().any(|r| r.id == id))
}

impl Desk {
    fn metric(&self, key: u8) -> Option<String> {
        if key >= 30 && key != mkx_ipc::profile::SETS {
            return roster::metric(self.trend.as_deref()?, key);
        }
        let m = self.page.trend.metric(key)?;
        m.enabled.then(|| m.hint.clone())
    }
    fn roster(
        &self,
        q: RosterQuery,
        search: &str,
        desktop: bool,
    ) -> Box<mkx_ipc::profile::RosterPage> {
        let mut page = self.sources.table(
            q,
            self.trend.as_deref(),
            &self.page.trend.note,
            search,
            desktop,
        );
        // Keep the requested fighter while the all-time query replaces a narrower period.
        if self.page.loading && q.source == 0 && q.expanded.is_some() {
            page.query = q;
        }
        Box::new(page)
    }
    fn duel(&self, q: DuelQuery) -> Box<DuelPage> {
        Box::new(
            self.sources
                .duel(q, self.trend.as_deref(), &self.page.trend.note),
        )
    }
    fn show_roster(&mut self, q: RosterQuery) {
        let page = self.roster(q, &self.rival_search, true);
        self.rivals = if page.query.source == mkx_ipc::profile::OPPONENTS {
            self.sources
                .rival_order(page.query, self.trend.as_deref(), &self.rival_search)
        } else {
            Arc::default()
        };
        self.page.roster = Some(page);
    }
}

pub(super) fn page(query: Option<RosterQuery>, search: &str, duel: Option<&DuelQuery>) -> Profile {
    DESK.with_borrow(|st| {
        let mut p = st.page.clone();
        p.duel = duel.map(|q| st.duel(q.clone()));
        p.roster = query.map(|q| st.roster(q, search, false));
        p
    })
}

/// Resolve the same personal matches as the score strip, independently of
/// archive filters and side order. Never shift a missing row onto another ID.
pub(super) fn latest(ui: &MainWindow, st: &State) -> Vec<(u64, MatchItem)> {
    let viewer = viewer(ui);
    let entries = st.entries.borrow();
    DESK.with_borrow(|s| {
        if s.page.loading {
            return Vec::new();
        }
        s.page
            .recent
            .iter()
            .take(mkx_ipc::profile::PREVIEW)
            .map_while(|r| {
                let entry = entries.iter().find(|e| e.match_id == Some(r.id))?;
                Some((
                    overlay::id(entry),
                    series::orient(row(entry, &viewer), st.settings.mine_left).0,
                ))
            })
            .collect()
    })
}

/// Limit preview rows after filtering and grouping,
/// never games within a set. Entries follow the same newest-first order as SearchIndex.
pub(super) fn preview(
    st: &State,
    grouped: bool,
    duel: Option<&DuelQuery>,
    name: &str,
    filtered: &mut Option<Record>,
) -> Vec<(u64, MatchItem)> {
    use mkx_ipc::profile::PREVIEW;
    let entries = st.entries.borrow();
    DESK.with_borrow(|s| {
        let Some(t) = s.trend.as_ref().filter(|_| !s.page.loading) else {
            return vec![];
        };
        let viewer = t.owner.get().to_string();
        if !grouped {
            let Some(q) =
                duel.filter(|q| q.picked() && q.field == 0 && q.grid.is_none_or(|g| g.detail))
            else {
                return vec![];
            };
            return entries
                .iter()
                .filter(|e| {
                    e.match_id
                        .is_some_and(|id| t.includes_pair(id, q.outcome, q.against, q.picks))
                })
                .take(PREVIEW)
                .map(|e| {
                    (
                        overlay::id(e),
                        series::orient(row(e, &viewer), st.settings.mine_left).0,
                    )
                })
                .collect();
        }
        let mut cached = st.overlay_sets.borrow_mut();
        let g = s.page.generation;
        if cached.as_ref().is_some_and(|(key, _)| *key != g) {
            *cached = None;
        }
        let sets = &cached
            .get_or_insert_with(|| (g, t.project_sets(&entries)))
            .1;
        let selected = series::scope(st, &viewer, name, "");
        let ids = (0..entries.len())
            .filter(|&i| {
                sets.get(i).is_some() && selected.as_ref().is_none_or(|ids| ids.contains(&i))
            })
            .collect();
        let r = sets.project(ids, false, true);
        if selected.is_some() {
            let mut record = Record::default();
            for &i in &r.rows {
                let Some(g) = sets.get(i) else { continue };
                let first = &entries[g.games[0]];
                match g.winner() {
                    Some(side) if first.meta.players[side].steam_id.as_deref() == Some(&viewer) => {
                        record.wins += 1
                    }
                    Some(_) => record.losses += 1,
                    None if g.missing > 0 => record.unknown += 1,
                    None => record.draws += 1,
                }
            }
            *filtered = Some(record);
        }
        r.rows
            .iter()
            .take(PREVIEW)
            .map(|&i| {
                let first = sets.get(i).unwrap().games[0];
                (
                    overlay::id(&entries[first]),
                    series::orient(
                        series::display(&entries, sets, &r, i, &viewer),
                        st.settings.mine_left,
                    )
                    .0,
                )
            })
            .collect()
    })
}

pub(super) fn install(ui: &MainWindow, state: &Rc<RefCell<State>>) {
    let pending = Profile {
        loading: true,
        message: tr!("Загружаем профиль…", "Loading profile…").into(),
        ..Default::default()
    };
    apply(ui, &pending);
    DESK.with_borrow_mut(|s| s.page = pending);
    let weak = ui.as_weak();
    let history = state.clone();
    let last_owner = std::cell::Cell::new(None);
    let keys = Rc::new(RefCell::new(Vec::<u64>::new()));
    let saved = keys.clone();
    let w = ui.as_weak();
    let model = state.clone();
    ui.on_prepare_profile_row(move |index, grouped| {
        let Some(ui) = w.upgrade() else { return false };
        let Some(key) = saved.borrow().get(index as usize).copied() else {
            return false;
        };
        if model.borrow().recent.is_some() {
            return false;
        }
        let home = ui.get_section() == Section::Game;
        if home && grouped {
            return false;
        }
        ui.invoke_recent_match(if home {
            index
        } else if grouped {
            251
        } else {
            250
        });
        let valid = {
            let st = model.borrow();
            st.recent.is_some()
                && st.grouped() == grouped
                && st
                    .results
                    .rows
                    .get(if home { 0 } else { index as usize })
                    .is_some_and(|&i| {
                        let anchor = if grouped {
                            st.visible_sets().get(i).map_or(i, |g| g.games[0])
                        } else {
                            i
                        };
                        overlay::id(&st.entries.borrow()[anchor]) == key
                    })
        };
        ui.set_section(if home {
            Section::Game
        } else {
            Section::Profile
        });
        if !valid {
            ui.invoke_recent_match(-1);
            ui.invoke_refresh_profile_rows();
        }
        valid
    });
    let pending = state.clone();
    let w = ui.as_weak();
    ui.on_refresh_profile_rows(move || {
        let Some(ui) = w.upgrade() else { return };
        let rows = match ui.get_section() {
            Section::Game => latest(&ui, &pending.borrow()),
            Section::Profile => {
                let q = DESK.with_borrow(|s| s.page.duel.as_deref().map(|p| p.query.clone()));
                let mut filtered = None;
                let rows = preview(
                    &pending.borrow(),
                    !ui.get_duel_open() && ui.get_sets_open(),
                    q.as_ref(),
                    &ui.get_set_player_query(),
                    &mut filtered,
                );
                ui.set_set_metrics(ModelRc::new(VecModel::from(
                    filtered.map_or_else(Vec::new, |record| {
                        trend::set_metrics(record).iter().map(metric_item).collect()
                    }),
                )));
                rows
            }
            _ => return,
        };
        *keys.borrow_mut() = rows.iter().map(|(id, _)| *id).collect();
        ui.set_profile_rows(ModelRc::new(VecModel::from(
            rows.into_iter().map(|(_, m)| m).collect::<Vec<_>>(),
        )));
    });
    ui.on_sync_history_score(move || {
        let Some(ui) = weak.upgrade() else { return };
        if ui.get_section() == Section::Game
            || ui.get_section() == Section::Profile && (ui.get_duel_open() || ui.get_sets_open())
        {
            ui.invoke_refresh_profile_rows();
        }
        let mut st = history.borrow_mut();
        // An open drill-down keeps its original owner until Back.
        if st.recent.is_some() {
            return;
        }
        let owner = viewed_owner();
        if last_owner.replace(owner) != owner {
            if !ui.get_edit_file().is_empty() || !ui.get_preview_title().is_empty() {
                ui.invoke_refresh_card();
            }
            if st.sets.needs_viewer(&viewer(&ui))
                || (matches!(ui.get_outcome(), 1 | 2) && ui.get_perspective() == 0)
            {
                ui.set_selected(refilter(&ui, &mut st));
                return;
            }
            render_rows(&ui, &st);
            series::restore(&ui, &mut st);
        }
        show_score(
            &ui,
            None,
            &st.entries.borrow(),
            (0..st.entries.borrow().len()).filter(|&i| st.results.hit(i)),
        );
    });
    let weak = ui.as_weak();
    ui.on_duel_change(move |kind, search| {
        let Some(ui) = weak.upgrade() else { return };
        DESK.with_borrow_mut(|s| -> Option<()> {
            let q = match kind {
                98 => {
                    s.page.duel = None;
                    return None;
                }
                90..=93 => {
                    let v = s.page.insights.get((kind - 90) as usize)?;
                    if v.name.is_empty() {
                        return None;
                    }
                    DuelQuery {
                        picks: v.picks,
                        against: v.rival,
                        ..Default::default()
                    }
                }
                // Desktop indices refer to the full virtual list. Resolve
                // the row against this snapshot, not a later overlay's page.
                17 => {
                    let index = search.parse::<usize>().ok()?;
                    let p = s.page.duel.as_deref()?;
                    if index >= p.total || p.query.field == 0 || s.page.loading {
                        return None;
                    }
                    let mut q = p.query.clone();
                    q.offset = index;
                    s.duel(q).changed(20)?
                }
                97 => DuelQuery::matrix(),
                200..=430 => {
                    let index = (kind - 200) as usize;
                    s.page.duel.as_ref()?.select_pair(index / 7, index % 7)?
                }
                99 => s.saved_duel.clone(),
                n if n >= LOCAL_RIVAL + 100 => DuelQuery {
                    against: Some(s.local_rival(n - 100)?),
                    ..Default::default()
                },
                100..=136 => DuelQuery::from_row(s.page.roster.as_deref()?, (kind - 100) as usize)?,
                14 => {
                    let mut q = s.page.duel.as_ref()?.query.clone();
                    q.search = search.chars().take(64).collect();
                    q.offset = 0;
                    q
                }
                _ => s.page.duel.as_ref()?.changed(kind.try_into().ok()?)?,
            };
            if q.grid.is_none() && q.field == 0 {
                s.saved_duel = q.criteria();
            }
            s.page.duel = Some(s.duel(q));
            apply_duel(&ui, s.page.duel.as_deref());
            s.sources.apply_picker(&ui, s.trend.as_ref());
            Some(())
        });
        // The text and cursor in an open picker have no effect on applied filters.
        if !matches!(kind, 1..=3 | 12..=16) {
            ui.invoke_refresh_profile_rows();
        }
    });
    let weak = ui.as_weak();
    let state = state.clone();
    ui.on_roster_change(move |kind, value| {
        let Some(ui) = weak.upgrade() else { return };
        let action = match kind {
            0 if (0..=5).contains(&value) => RosterAction::Source(value as u8),
            1 if (0..=3).contains(&value) => RosterAction::Sort(value as u8),
            2 if (30..i32::from(mkx_ipc::profile::METRICS)).contains(&value) && value % 5 == 0 => {
                RosterAction::Expand(value as u8)
            }
            7 if value >= 0 => RosterAction::Pick(value as usize),
            4 if (0..mkx_ipc::profile::ROSTER_ROWS as i32).contains(&value) => {
                RosterAction::Compare(value as usize)
            }
            5 => RosterAction::BackToList,
            6 => RosterAction::Search,
            _ => return,
        };
        DESK.with_borrow_mut(|s| {
            if matches!(kind, 0 | 6) {
                s.rival_search = ui.get_opponent_search().chars().take(64).collect();
            }
            let empty = Default::default();
            let page = s.page.roster.as_deref().unwrap_or(&empty);
            let mut q = page.next_query(action);
            if kind == 7 {
                let Some(&token) = s.rivals.get(value as usize) else {
                    return;
                };
                let Some(opponent) = s.trend.as_ref().and_then(|t| t.opponents.get(&token)) else {
                    return;
                };
                if s.page.loading || q.source != mkx_ipc::profile::OPPONENTS {
                    return;
                }
                q.selected = Some(token);
                q.offset = 0;
                let name = roster::opponent_name(opponent);
                s.rival_search = name.clone();
                ui.set_opponent_search(name.into());
            }
            s.show_roster(q);
            apply_roster(&ui, s.page.roster.as_deref());
            s.apply_rivals(&ui);
        })
    });
    let weak = ui.as_weak();
    ui.on_select_period(move |preset, from, until| {
        let Some(ui) = weak.upgrade() else { return };
        let generation = DESK.with_borrow(|s| s.page.generation);
        if from.len() > 10
            || until.len() > 10
            || Trend::period(preset as u8, &from, &until, mkx_archive::search::today()).is_none()
        {
            ui.invoke_notify(
                NoticeKind::Warning,
                tr!(
                    "Проверьте обе даты. Формат ДД.ММ.ГГГГ. Начало периода должно быть не позже конца.",
                    "Check the date order and use DD.MM.YYYY for both dates."
                )
                .into(),
            );
            return;
        }
        ui.set_date_editor(false);
        period(
            &ui,
            generation,
            preset as u8,
            from.to_string(),
            until.to_string(),
        );
    });
    let weak = ui.as_weak();
    ui.on_recent_match(move |index| {
        let Some(ui) = weak.upgrade() else { return };
        let mut st = state.borrow_mut();
        if index < 0 {
            let Some((_, previous)) = st.recent.take() else {
                return;
            };
            // The profile projection and the archive can have different sets
            // and different filters, even for the same entries.
            st.profile_sets = None;
            st.results = Default::default();
            st.drill_dates = Default::default();
            if ui.get_from_trend() {
                ui.invoke_restore_history();
            }
            ui.set_history_summary(true);
            ui.set_from_trend(false);
            ui.set_recent_caption(SharedString::default());
            refresh_rows(&ui, &mut st);
            let restored = previous
                .and_then(|key| {
                    st.entries
                        .borrow()
                        .iter()
                        .position(|e| overlay::id(e) == key)
                })
                .and_then(|i| series::position(&st, i));
            ui.set_selected(restored.map_or(-1, |i| i as i32));
            return;
        }
        if index >= 10 {
            let Some((trend, key, against, picks, hint)) = DESK.with_borrow(|s| {
                if s.page.loading {
                    return None;
                }
                let trend = s.trend.clone()?;
                if index >= LOCAL_RIVAL + 10 {
                    let token = s.local_rival(index - 10)?;
                    let hint = roster::against(&trend, token, 0)?;
                    return Some((trend, 0, Some(token), [0; 2], hint));
                }
                let key = u8::try_from(index - 10).ok()?;
                if index == 250 && ui.get_duel_open() {
                    let p = s.page.duel.as_ref().filter(|d| d.enabled)?;
                    let q = &p.query;
                    let hint = format!("{}  ·  {}", tr!("Матчапы", "Matchups"), p.score.played);
                    return Some((trend, q.outcome, q.against, q.picks, hint));
                }
                let (key, against) = if index != 251 && ui.get_roster_open() {
                    let r = s.page.roster.as_deref()?;
                    if r.query.source == mkx_ipc::profile::OPPONENTS {
                        let i = key.checked_sub(mkx_ipc::profile::RIVAL_ROW)?;
                        (0, Some(r.rows.get(i as usize)?.opponent?))
                    } else {
                        (key, r.query.against)
                    }
                } else {
                    (key, None)
                };
                let hint = if let Some(token) = against {
                    roster::against(&trend, token, key)?
                } else {
                    s.metric(key)?
                };
                Some((trend, key, against, [0; 2], hint))
            }) else {
                return;
            };
            let previous = series::current(&ui, &st).map(|i| overlay::id(&st.entries.borrow()[i]));
            st.recent = Some((Projection::Selected(trend, key, against, picks), previous));
            ui.invoke_begin_segment();
            if key == mkx_ipc::profile::SETS {
                ui.set_player_filter(ui.get_set_player());
                ui.set_player_key(ui.get_set_player_key());
            }
            ui.set_from_trend(true);
            ui.set_history_summary(true);
            ui.set_recent_caption(hint.into());
            refresh_rows(&ui, &mut st);
            if !st.results.rows.is_empty() {
                ui.set_selected(0);
            }
            ui.set_section(Section::Archive);
            return;
        }
        let Some(item) = DESK.with_borrow(|s| s.page.recent.get(index as usize).cloned()) else {
            return;
        };
        if !st
            .entries
            .borrow()
            .iter()
            .any(|e| e.match_id == Some(item.id))
        {
            ui.invoke_notify(
                NoticeKind::Warning,
                tr!(
                    "Матч пока не найден. Обновите историю матчей.",
                    "Match unavailable. Refresh Match History."
                )
                .into(),
            );
            return;
        }
        let previous = series::current(&ui, &st).map(|i| overlay::id(&st.entries.borrow()[i]));
        st.recent = Some((Projection::One(item.id), previous));
        ui.set_recent_caption(item.label.into());
        refresh_rows(&ui, &mut st);
        ui.set_section(Section::Archive);
        ui.set_selected(0);
    });
    let weak = ui.as_weak();
    ui.on_open_profile(move || {
        if let Some(ui) = weak.upgrade() {
            refresh_if_used(&ui);
            if ui.get_section() == Section::Game || ui.get_sets_open() || ui.get_duel_open() {
                ui.invoke_refresh_profile_rows();
            }
        }
    });
    let weak = ui.as_weak();
    ui.on_cycle_profile(move |step| {
        if let Some(ui) = weak.upgrade() {
            change(&ui, DESK.with_borrow(|s| s.page.generation), step as i8)
        }
    });
}

// Desktop rows carry a local positional key outside the metric and IPC ranges.
// Only the ordered token vector stays in memory; Slint requests visible rows.
const LOCAL_RIVAL: i32 = 1000;
#[derive(Clone)]
struct RivalModel {
    trend: Arc<Trend>,
    keys: Arc<[i64]>,
}
impl slint::Model for RivalModel {
    type Data = crate::ui::FighterLine;
    fn row_count(&self) -> usize {
        self.keys.len()
    }
    fn row_data(&self, index: usize) -> Option<Self::Data> {
        let token = *self.keys.get(index)?;
        let rival = self.trend.opponents.get(&token)?;
        let mut line = fighter_line(&roster::rival_row(0, token, rival));
        if rival.same_name {
            line.steam_id = rival.id.get().to_string().into();
        }
        line.key = LOCAL_RIVAL.checked_add(i32::try_from(index).ok()?)?;
        Some(line)
    }
    fn model_tracker(&self) -> &dyn slint::ModelTracker {
        &()
    }
}

struct RivalHints(RivalModel);
impl slint::Model for RivalHints {
    type Data = crate::ui::Suggestion;
    fn row_count(&self) -> usize {
        self.0.keys.len()
    }
    fn row_data(&self, i: usize) -> Option<Self::Data> {
        let o = self.0.trend.opponents.get(self.0.keys.get(i)?)?;
        Some(suggestion(roster::rival_hint(o, roster::activity(o))))
    }
    fn model_tracker(&self) -> &dyn slint::ModelTracker {
        &()
    }
}

impl Desk {
    fn local_rival(&self, index: i32) -> Option<i64> {
        if self.page.loading
            || self.page.roster.as_ref()?.query.source != mkx_ipc::profile::OPPONENTS
        {
            return None;
        }
        let position = usize::try_from(index.checked_sub(LOCAL_RIVAL)?).ok()?;
        self.rivals.get(position).copied()
    }
    fn apply_rivals(&self, ui: &MainWindow) {
        if let Some(trend) = &self.trend
            && !self.rivals.is_empty()
        {
            let mut table = ui.get_roster();
            let model = RivalModel {
                trend: trend.clone(),
                keys: self.rivals.clone(),
            };
            table.hints = ModelRc::new(RivalHints(model.clone()));
            table.rows = ModelRc::new(model);
            ui.set_roster(table);
        }
    }
}

fn metric_item(v: &mkx_ipc::profile::Metric) -> crate::ui::ProfileMetric {
    crate::ui::ProfileMetric {
        next_index: -1,
        title: v.title.as_str().into(),
        value: v.value.as_str().into(),
        hint: v.hint.as_str().into(),
        available: v.enabled,
        level: f32::from(v.height) / 1000.,
    }
}

fn apply(ui: &MainWindow, p: &Profile) {
    apply_roster(ui, p.roster.as_deref());
    apply_duel(ui, p.duel.as_deref());
    use crate::ui::{ProfileData, ProfileFighter, ProfileMode, ProfileRecent};
    let person = |f: &mkx_ipc::profile::Fighter| ProfileFighter {
        name: f.name.as_str().into(),
        portrait: f.portrait,
        variation: f.variation,
    };
    let m = metric_item;
    let list = |values: Vec<_>| ModelRc::new(VecModel::from(values));
    let t = &p.trend;
    // Bridge unavailable intervals visually, without inventing results or targets.
    let points = |column: usize| {
        if !t.can_plot(column) {
            return list(Vec::new());
        }
        let mut next = -1;
        let mut data = t
            .points
            .iter()
            .map(|pair| m(&pair[column]))
            .collect::<Vec<_>>();
        for (i, point) in data.iter_mut().enumerate().rev() {
            if point.available {
                point.next_index = next;
                next = i as i32;
            }
        }
        list(data)
    };
    ui.set_trend(crate::ui::ProfileTrend {
        peak: t
            .points
            .iter()
            .filter_map(|m| m[0].value.parse::<i32>().ok())
            .max()
            .unwrap_or(0),
        sets: list(t.sets.iter().map(m).collect()),
        preset: t.preset.into(),
        start: t.from.as_str().into(),
        end: t.until.as_str().into(),
        note: t.note.as_str().into(),
        loading: p.loading,
        counts: points(0),
        rates: points(1),
        totals: list(t.totals.iter().take(7).map(m).collect()),
        extra: list(t.totals.iter().skip(7).map(m).collect()),
    });
    let mut wide = 0;
    ui.set_profile_data(ProfileData {
        name: p.name.as_str().into(),
        message: p.message.as_str().into(),
        status: p.status.as_str().into(),
        accounts: ModelRc::new(VecModel::from(
            p.accounts
                .iter()
                .map(|a| crate::ui::AccountChoice {
                    name: a.name.as_str().into(),
                    status: a.status.as_str().into(),
                    selected: a.selected,
                })
                .collect::<Vec<_>>(),
        )),
        featured: ModelRc::new(VecModel::from(
            p.featured.iter().map(|&v| i32::from(v)).collect::<Vec<_>>(),
        )),
        steam_active: p.steam_active,
        unavailable: p.unavailable,
        loading: p.loading,
        playing: p.playing,
        other: p.other,
        count: p.count as i32,
        position: p.position as i32,
        avatar: p.avatar,
        recent: ModelRc::new(VecModel::from(
            p.recent
                .iter()
                .map(|r| {
                    let before = wide;
                    let long = r.score == mkx_ipc::overlay::QUITALITY;
                    wide += i32::from(long);
                    ProfileRecent {
                        long,
                        before,
                        date: r.date.as_str().into(),
                        score: r.score.as_str().into(),
                        label: r.label.as_str().into(),
                        result: r.result.into(),
                        opponent: r.opponent.as_str().into(),
                        mode: r.mode.as_str().into(),
                        mine: person(&r.mine),
                        theirs: person(&r.theirs),
                    }
                })
                .collect::<Vec<_>>(),
        )),
        long_results: wide,
        variations: ModelRc::new(VecModel::from(
            p.variations
                .iter()
                .map(|s| SharedString::from(s.as_str()))
                .collect::<Vec<_>>(),
        )),
        insights: ModelRc::new(VecModel::from(
            p.insights
                .iter()
                .map(|v| crate::ui::ProfileInsight {
                    steam_id: v.opponent_id.as_str().into(),
                    title: v.title.as_str().into(),
                    name: v.name.as_str().into(),
                    first: v.portraits[0],
                    second: v.portraits[1],
                    score: convert(&v.score),
                })
                .collect::<Vec<_>>(),
        )),
        top: ModelRc::new(VecModel::from(p.top.iter().map(person).collect::<Vec<_>>())),
        local: convert(&p.local),
        local_note: p.local_note.as_str().into(),
        mkx_note: p.mkx_note.as_str().into(),
        mkx: ModelRc::new(VecModel::from(
            p.mkx.iter().map(convert).collect::<Vec<_>>(),
        )),
        modes: ModelRc::new(VecModel::from(
            p.modes
                .iter()
                .map(|m| ProfileMode {
                    name: m.name.as_str().into(),
                    score: convert(&m.score),
                    rank: m.rank.as_str().into(),
                    best: m.best.as_str().into(),
                    updated: m.updated.as_str().into(),
                })
                .collect::<Vec<_>>(),
        )),
    })
}

pub(super) fn convert(s: &Score) -> crate::ui::ProfileScore {
    crate::ui::ProfileScore {
        played: s.played.as_str().into(),
        wins: s.wins.as_str().into(),
        losses: s.losses.as_str().into(),
        rate: s.rate.as_str().into(),
        rate_compact: s
            .short_rate_caption(mkx_locale::english())
            .map(Into::into)
            .unwrap_or_default(),
        rate_caption: s
            .rate_caption(mkx_locale::english())
            .map(Into::into)
            .unwrap_or_default(),
    }
}

fn fighter_line(r: &mkx_ipc::profile::RosterRow) -> crate::ui::FighterLine {
    crate::ui::FighterLine {
        key: r.key.into(),
        name: r.fighter.name.as_str().into(),
        steam_id: r.opponent_id().into(),
        portrait: r.fighter.portrait,
        variation: r.fighter.variation,
        values: ModelRc::new(VecModel::from(
            [
                &r.score.played,
                &r.score.wins,
                &r.score.losses,
                &r.score.rate,
            ]
            .map(|s| slint::SharedString::from(s.as_str()))
            .to_vec(),
        )),
    }
}

fn apply_roster(ui: &MainWindow, page: Option<&mkx_ipc::profile::RosterPage>) {
    let Some(page) = page else {
        ui.set_roster(Default::default());
        return;
    };
    let q = page.query;
    ui.set_roster(crate::ui::FighterTable {
        source: q.source.into(),
        against: q.against.is_some(),
        column: q.column.into(),
        ascending: q.ascending,
        expanded: q.expanded.unwrap_or_default().into(),
        offset: q.offset as i32,
        reveal: q
            .expanded
            .and_then(|key| page.rows.iter().position(|row| row.key == key))
            .map_or(-1, |i| i as i32),
        total: page.total as i32,
        note: page.note.as_str().into(),
        hints: ModelRc::new(VecModel::from(
            page.rows
                .iter()
                .filter(|r| r.opponent.is_some())
                .take(mkx_ipc::overlay::HINTS)
                .map(|r| suggestion(r.suggestion().into_owned()))
                .collect::<Vec<_>>(),
        )),
        rows: ModelRc::new(VecModel::from(
            page.rows.iter().map(fighter_line).collect::<Vec<_>>(),
        )),
    });
}

fn apply_duel(ui: &MainWindow, page: Option<&mkx_ipc::profile::DuelPage>) {
    use crate::ui::{DuelData, DuelPair, ProfileFighter};
    let Some(p) = page else {
        ui.set_duel(Default::default());
        return;
    };
    let fighter = |f: &mkx_ipc::profile::Fighter| ProfileFighter {
        name: f.name.as_str().into(),
        portrait: f.portrait,
        variation: f.variation,
    };
    let grid = p
        .matrix
        .as_ref()
        .map(|grid| {
            use crate::ui::{MatrixCell, MatrixData};
            let axis = |v: &[mkx_ipc::profile::Axis]| {
                ModelRc::new(VecModel::from(
                    v.iter().map(|a| fighter(&a.fighter)).collect::<Vec<_>>(),
                ))
            };
            let english = mkx_locale::english();
            MatrixData {
                open: true,
                start: i32::from(p.query.matrix_page().unwrap_or_default()) * 7,
                total: grid.total as i32,
                rows: axis(&grid.rows),
                columns: axis(&grid.columns),
                cells: ModelRc::new(VecModel::from(
                    grid.cells
                        .iter()
                        .map(|c| MatrixCell {
                            rate: c.rate(english).into(),
                            record: c.record().into(),
                            tone: c.tone.into(),
                        })
                        .collect::<Vec<_>>(),
                )),
            }
        })
        .unwrap_or_default();
    ui.set_duel(DuelData {
        picked: p.query.picked(),
        steam_id: p.opponent_id.as_str().into(),
        grid,
        nested: p.query.nested(),
        detail: p.query.grid.is_some_and(|g| g.detail),
        field: p.query.field.into(),
        search: p.query.search.as_str().into(),
        total: p.total as i32,
        available: p.enabled,
        note: p.note.as_str().into(),
        score: convert(&p.score),
        labels: ModelRc::new(VecModel::from(
            p.labels.iter().map(fighter).collect::<Vec<_>>(),
        )),
        choices: ModelRc::new(VecModel::from(
            p.choices
                .iter()
                .map(|r| suggestion(r.suggestion().into_owned()))
                .collect::<Vec<_>>(),
        )),
        pairs: ModelRc::new(VecModel::from(
            p.highlights
                .iter()
                .map(|pair| DuelPair {
                    mine: fighter(&pair.fighters[0]),
                    theirs: fighter(&pair.fighters[1]),
                    score: convert(&pair.score),
                })
                .collect::<Vec<_>>(),
        )),
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    mod large_sets;

    #[test]
    fn opening_either_profile_before_archive_ready_never_starts_a_database_worker() {
        let _window = super::super::install_test_window();
        let ui = MainWindow::new().unwrap();
        let state = Rc::new(RefCell::new(State::default()));
        install(&ui, &state);
        ui.set_section(Section::Profile);
        ui.invoke_open_profile();
        refresh_if_used(&ui);
        change(&ui, 0, 1);
        assert!(ui.get_profile_data().loading);
        assert!(page(None, "", None).loading);
        assert!(DESK.with_borrow(|st| st.tx.is_none() && st.inputs.is_none()));
    }

    fn history(ids: std::ops::RangeInclusive<i64>) -> State {
        let mut rounds = mkx_record::match_data::LiveRounds::default();
        rounds.observe(1, 1, [1, 0], false);
        rounds.observe(2, 1, [2, 0], true);
        let data = rounds
            .finish(Some(true), Some("GM_PLAYER_MATCH_ON_1V1"))
            .unwrap();
        let entries: Vec<_> = ids
            .rev()
            .map(|id| {
                let mut meta = mkx_record::Mkxr::from_bytes(include_bytes!(
                    "../../../crates/record/testdata/v1.0-result.mkxr"
                ))
                .unwrap()
                .meta;
                meta.saved_unix = 1_700_000_000 + id * 60;
                meta.favorite = id == 4;
                meta.info.frames = 2000;
                for (i, p) in meta.players.iter_mut().enumerate() {
                    p.steam_id = Some(mkx_ui::viewer_id(i as u32 + 1));
                    p.name = Some(format!("Player{i}"));
                }
                Entry {
                    match_id: Some(id),
                    recording: mkx_archive::Recording::NotSaved,
                    origin: mkx_archive::MatchOrigin::Observed,
                    hill_side: None,
                    meta,
                    match_data: Some(data.clone()),
                    aliases: vec![],
                    duplicates: vec![],
                    game_len: 0,
                }
            })
            .collect();
        State {
            sets: Rc::new(mkx_archive::sets::Sets::build(&entries)),
            search: Some(SearchIndex::build(&entries).unwrap()),
            entries: Rc::new(RefCell::new(entries)),
            ..Default::default()
        }
    }

    #[test]
    fn quitality_has_a_winner_without_round_digits_including_first_match_of_set() {
        use mkx_archive::sets::Sets;
        let _window = super::super::install_test_window();
        let ui = MainWindow::new().unwrap();
        let viewer = mkx_ui::viewer_id(1);
        let state = history(1..=2);
        let mut entries = state.entries.borrow_mut();
        let mut rounds = mkx_record::match_data::LiveRounds::default();
        rounds.observe_quitality(1, 2, [0, 1]);
        let first = &mut entries[1];
        first.match_data = rounds.finish(Some(true), Some("GM_PLAYER_MATCH_ON_1V1"));
        first.recording = mkx_archive::Recording::Available("test.mkxr".into());
        let item = row(first, &viewer);
        assert!(item.quitality && item.hint.is_empty());
        assert!(!item.p1.won && item.p2.won);
        assert!(item.p1.score.is_empty() && item.p2.score.is_empty());
        assert!(describe(&item, 2).contains(mkx_ipc::overlay::QUITALITY));
        show_card(
            &ui,
            first.meta.info.clone(),
            first.meta.players.clone(),
            first.match_data.clone(),
        );
        assert!(ui.get_card().quitality && ui.get_card().p2.won);
        let groups = Sets::build(&entries);
        let results = groups.project(vec![0, 1], false, true);
        let summary = series::display(&entries, &groups, &results, 0, &viewer);
        assert!(!summary.quitality && !summary.badge.is_empty());
        assert_eq!(summary.p1.score, "1");
        assert_eq!(summary.p2.score, "1");
    }

    #[test]
    fn profile_uses_history_labels_but_only_observed_results_and_distinguishes_names() {
        let home = tempfile::tempdir().unwrap();
        let data = history(1..=4);
        let mut entries = data.entries.borrow_mut();
        let owner = SteamId::try_from(mkx_ui::viewer_id(1).parse::<u64>().unwrap()).unwrap();
        for (i, e) in entries.iter_mut().enumerate() {
            e.meta.recorder = None;
            e.meta.favorite = false;
            e.meta.source = "RecentRecording1".into();
            e.meta.info.fighters = vec!["alien".into(), "aztec".into()];
            e.meta.info.variations = vec!["alien2".into(), "aztec1".into()];
            e.meta.players[1].steam_id = Some(mkx_ui::viewer_id([2, 3, 4, 2][i]));
            e.meta.players[1].name = Some(
                [
                    "Vesper",
                    "vesper",
                    "This nickname exceeds seventeen",
                    "OldAlias",
                ][i]
                    .into(),
            );
            if i == 3 {
                continue;
            }
            let obs = mkx_record::history::Observation {
                key: mkx_record::history::MatchKey {
                    session: [4; 16],
                    start: e.match_id.unwrap(),
                },
                meta: e.meta.clone(),
                owner: Some(owner),
                mtch: e.match_data.as_ref().unwrap().bytes().to_vec(),
                fingerprint: None,
            };
            assert!(mkx_archive::observe(home.path(), &obs, || true).unwrap());
        }
        let index = SearchIndex::build(&entries).unwrap();
        let snapshot = Cache::system()
            .query(home.path(), owner, 1, Default::default(), || true)
            .unwrap()
            .unwrap();
        let (_, t) = trend::build(
            snapshot.history(),
            &(0, String::new(), String::new()),
            Some(&index.player_list("")),
        );
        let t = t.unwrap();
        let sources = roster::Sources::default();
        let query = RosterQuery {
            source: mkx_ipc::profile::OPPONENTS,
            ..Default::default()
        };
        let rows = sources.table(query, Some(&t), "", "", true);
        assert_eq!(rows.total, 3);
        assert_eq!(rows.rows[0].fighter.name, "Vesper");
        assert_eq!(rows.rows[0].opponent_id(), mkx_ui::viewer_id(2));
        assert_eq!(rows.rows[1].opponent_id(), mkx_ui::viewer_id(3));
        assert_eq!(rows.rows[2].opponent_id(), "");
        assert_eq!(rows.rows[2].fighter.name, "This nickname exceeds seventeen");
        let filtered = sources.table(query, Some(&t), "", "oldalia", true);
        assert_eq!(filtered.total, 1);
        assert_eq!(filtered.rows[0].opponent_id(), mkx_ui::viewer_id(2));
        let hint = filtered.rows[0].hint.as_ref().unwrap();
        let full = history_hints(&index, false, "OldAlias", 0, 10);
        assert_eq!(hint.label, full[0].label);
        assert_eq!(hint.latest, "Vesper");
        assert_eq!(hint.latest, full[0].latest);
        assert_eq!(
            player_suggestion(
                "1",
                ["New · Nick", "Previous"].into_iter(),
                Default::default()
            )
            .latest,
            "New · Nick"
        );
        assert!(hint.label.contains("Vesper") && hint.label.contains("OldAlias"));
        assert_eq!(hint.subtitle, mkx_ui::viewer_id(2));
        assert_eq!(filtered.rows[0].score.played, "1");
        assert_ne!(hint.info, full[0].info);
        let alternatives = sources.duel(
            DuelQuery {
                field: 3,
                search: "OLDALIA".into(),
                ..Default::default()
            },
            Some(&t),
            "",
        );
        assert_eq!(alternatives.total, 1);
        let picked = sources.duel(
            DuelQuery {
                against: filtered.rows[0].opponent,
                ..Default::default()
            },
            Some(&t),
            "",
        );
        assert_eq!(picked.opponent_id, mkx_ui::viewer_id(2));
        let unique = sources.duel(
            DuelQuery {
                against: rows.rows[2].opponent,
                ..Default::default()
            },
            Some(&t),
            "",
        );
        assert!(unique.opponent_id.is_empty());
        assert_eq!(alternatives.choices[0].hint.as_ref(), Some(hint));
        for (field, search) in [(1, "alien"), (2, "kotal")] {
            let fighters = sources.duel(
                DuelQuery {
                    field,
                    search: search.into(),
                    ..Default::default()
                },
                Some(&t),
                "",
            );
            assert_eq!(fighters.total, 2);
            let archive = history_hints(&index, true, search, 0, 10);
            for row in fighters.choices {
                let item = row.hint.unwrap();
                let reference = archive.iter().find(|f| f.key == item.key).unwrap();
                assert_eq!(item.label, reference.label);
                assert_eq!(item.subtitle, reference.subtitle);
                assert!(!item.subtitle.is_empty());
                assert_eq!(item.portrait, reference.portrait);
                assert_eq!(item.variation, reference.variation);
                assert!(!item.info.is_empty());
            }
        }
    }

    fn check_history_model(ui: &MainWindow) {
        use slint::Model;
        let mut st = history(1..=140);
        st.settings.flat_history = true;
        refresh_rows(ui, &mut st);
        let full = ui.get_rows();
        assert_eq!(full.row_count(), 140);
        assert!(full.row_data(140).is_none());
        let viewer = history_viewer(ui, &st);
        for i in [139, 1, 65, 129, 1, 0, 64, 128, 0] {
            assert_eq!(
                full.row_data(i).unwrap(),
                row(&st.entries.borrow()[i], &viewer)
            );
        }
        let first = full.row_data(0).unwrap();
        assert!(!first.favorite);
        ui.set_selected(0);
        ui.set_from_date("2".into());
        st.search.as_ref().unwrap().set_favorite(0, true).unwrap();
        st.entries.borrow_mut()[0].meta.favorite = true;
        ui.set_selected(refilter(ui, &mut st));
        assert_eq!(ui.get_selected(), 0);
        assert!(ui.get_rows().row_data(0).unwrap().favorite);
        ui.set_from_date(Default::default());
        st.settings.flat_history = false;
        ui.set_favorites_only(true);
        refresh_rows(ui, &mut st);
        let grouped = ui.get_rows();
        assert_eq!(grouped.row_count(), 1);
        assert_eq!(
            grouped.row_data(0).unwrap(),
            series::display(&st.entries.borrow(), &st.sets, &st.results, 0, &viewer)
        );
        assert_eq!(grouped.row_data(0).unwrap().total, 140);
        assert_eq!(st.results.count, 2);
        // Old Slint clients can finish reading their original snapshot while
        // a smaller library replaces it. No borrowed index follows the swap.
        st = history(1..=2);
        ui.set_favorites_only(false);
        refresh_rows(ui, &mut st);
        assert_eq!(ui.get_rows().row_data(0).unwrap().total, 2);
        assert_eq!(grouped.row_data(0).unwrap().total, 140);
        assert!(full.row_data(136).unwrap().favorite);
        st = State::default();
        refresh_rows(ui, &mut st);
        assert_eq!(ui.get_rows().row_count(), 0);
        assert!(ui.get_rows().row_data(0).is_none());
    }

    #[test]
    fn mkx_fighter_list_returns_to_top_using_the_wheel_and_arrows() {
        use slint::platform::{self, Key, PointerEventButton, WindowEvent};
        let window = install_test_window();
        let ui = MainWindow::new().unwrap();
        ui.set_animations(false);
        ui.set_section(Section::Profile);
        let mut page = Profile {
            position: 1,
            count: 1,
            ..Default::default()
        };
        let mut table = mkx_ipc::profile::RosterPage::default();
        table.query.source = 1;
        table.rows = (0..33)
            .map(|i| mkx_ipc::profile::RosterRow {
                key: 30 + 5 * i,
                fighter: Fighter {
                    name: format!("Fighter {i:02}"),
                    ..Default::default()
                },
                ..Default::default()
            })
            .collect();
        table.total = table.rows.len();
        page.roster = Some(Box::new(table));
        ui.set_roster_open(true);
        apply(&ui, &page);
        ui.show().unwrap();
        window.set_size(slint::PhysicalSize::new(1180, 720));
        let position = slint::LogicalPosition::new(192., 550.);
        window.dispatch_event(WindowEvent::PointerMoved { position });
        let mut pixels = vec![slint::Rgb8Pixel::default(); 1180 * 720];
        let mut draw = || {
            for _ in 0..2 {
                platform::update_timers_and_animations();
                window.request_redraw();
                window.draw_if_needed(|r| {
                    r.render(&mut pixels, 1180);
                });
            }
            // Only compare the text column. The scroll thumb and time-based
            // controls outside the viewport need not be identical.
            pixels
                .as_chunks::<1180>()
                .0
                .iter()
                .skip(440)
                .take(218)
                .flat_map(|r| r[18..268].iter().copied())
                .collect::<Vec<_>>()
        };
        let keys = |k: Key| {
            window.dispatch_event(WindowEvent::KeyPressed { text: k.into() });
            window.dispatch_event(WindowEvent::KeyReleased { text: k.into() });
        };
        let before = draw();
        let mut step = |delta_y| {
            window.dispatch_event(WindowEvent::PointerScrolled {
                position,
                delta_x: 0.,
                delta_y,
            });
            draw()
        };
        for _ in 0..12 {
            step(-144.);
        }
        assert!(step(-144.) != before);
        for _ in 0..12 {
            step(144.);
        }
        assert!(step(144.) == before);
        window.dispatch_event(WindowEvent::PointerPressed {
            position,
            button: PointerEventButton::Left,
        });
        window.dispatch_event(WindowEvent::PointerReleased {
            position,
            button: PointerEventButton::Left,
        });
        keys(Key::Home);
        let top = draw();
        keys(Key::End);
        assert!(draw() != top);
        for _ in 0..32 {
            keys(Key::UpArrow);
            draw();
        }
        assert!(draw() == top);
    }

    #[test]
    fn history_list_pixels_match_materialized_rows() {
        use slint::Model;
        use slint::platform::{self, WindowEvent};
        for grouped in [false, true] {
            for filtered in [false, true] {
                for (w, h, z) in [(900usize, 520usize, 1usize), (1180, 720, 2)] {
                    // ListView estimates the scrollbar from prior measurements.
                    // Give both models identical first frames on fresh windows,
                    // without inheriting the other model's scroll/DPI history.
                    let draw = |eager: bool| {
                        std::thread::spawn(move || {
                            let window = install_test_window();
                            let ui = MainWindow::new().unwrap();
                            ui.set_animations(false);
                            ui.set_section(Section::Archive);
                            ui.set_asset_dir("test".into());
                            ui.set_session_owner(true);
                            ui.set_connected(true);
                            ui.set_can_record(true);
                            let mut st = history(1..=90);
                            for (i, e) in st.entries.borrow_mut().iter_mut().enumerate() {
                                e.meta.saved_unix -= (i / 5) as i64 * 3600;
                                e.meta.favorite = i.is_multiple_of(3);
                            }
                            st.sets = Rc::new(mkx_archive::sets::Sets::build(&st.entries.borrow()));
                            st.search = Some(SearchIndex::build(&st.entries.borrow()).unwrap());
                            st.settings.flat_history = !grouped;
                            ui.set_show_sets(grouped);
                            ui.set_favorites_only(filtered);
                            refresh_rows(&ui, &mut st);
                            ui.set_selected(1);
                            let entries = st.entries.borrow();
                            let viewer = history_viewer(&ui, &st);
                            let items = st
                                .results
                                .rows
                                .iter()
                                .map(|&i| {
                                    if grouped {
                                        series::display(&entries, &st.sets, &st.results, i, &viewer)
                                    } else {
                                        row(&entries[i], &viewer)
                                    }
                                })
                                .collect::<Vec<_>>();
                            if eager {
                                ui.set_rows(ModelRc::new(VecModel::from(items)));
                            } else {
                                let lazy = ui.get_rows();
                                assert_eq!(items.len(), lazy.row_count());
                                for (i, item) in items.iter().enumerate() {
                                    assert_eq!(&lazy.row_data(i).unwrap(), item);
                                }
                            }
                            ui.show().unwrap();
                            window.dispatch_event(WindowEvent::ScaleFactorChanged {
                                scale_factor: z as f32,
                            });
                            window
                                .set_size(slint::PhysicalSize::new((w * z) as u32, (h * z) as u32));
                            let mut pixels = vec![slint::Rgb8Pixel::default(); w * h * z * z];
                            for _ in 0..3 {
                                platform::update_timers_and_animations();
                                window.request_redraw();
                                window.draw_if_needed(|renderer| {
                                    renderer.render(&mut pixels, w * z);
                                });
                            }
                            pixels
                        })
                        .join()
                        .unwrap()
                    };
                    let reference = draw(true);
                    let actual = draw(false);
                    if let Some(dir) = std::env::var_os("MKX_HISTORY_FRAMES") {
                        use std::io::Write;
                        for (name, data) in [("materialized", &reference), ("lazy", &actual)] {
                            let filename =
                                format!("sets-{grouped}-filtered-{filtered}-{z}x-{name}.ppm");
                            let file =
                                std::fs::File::create_new(Path::new(&dir).join(filename)).unwrap();
                            let mut output = std::io::BufWriter::new(file);
                            writeln!(output, "P6\n{} {}\n255", w * z, h * z).unwrap();
                            for pixel in data {
                                output.write_all(&[pixel.r, pixel.g, pixel.b]).unwrap();
                            }
                            output.flush().unwrap();
                        }
                    }
                    assert!(reference.iter().any(|pixel| pixel.r > 128));
                    assert!(
                        reference == actual,
                        "grouped={grouped} filtered={filtered} scale={z}, first difference {:?}",
                        reference
                            .iter()
                            .zip(&actual)
                            .position(|(a, b)| a != b)
                            .map(|p| (p % (w * z), p / (w * z)))
                    );
                }
            }
        }
    }

    #[test]
    fn invalid_date_after_rescan_and_drilldown_never_reuses_foreign_indices() {
        use slint::Model;
        let _window = install_test_window();
        let ui = MainWindow::new().unwrap();
        let mut st = history(1..=10);
        let date = mkx_archive::search::timestamp_label(1_700_000_060);
        let day = date.split_once(' ').unwrap().0;
        ui.set_until_date(day.into());
        refresh_rows(&ui, &mut st);
        assert!(ui.get_filter_error().is_empty());
        ui.set_until_date("2".into());
        ui.set_set_open(true);
        st.series.remember(9, &st.entries.borrow()[9]);
        series::restore(&ui, &mut st);
        assert!(!ui.get_set_items().row_data(0).unwrap().favorite);
        st.entries.borrow_mut()[9].meta.favorite = true;
        st.search.as_ref().unwrap().set_favorite(9, true).unwrap();
        refresh_rows(&ui, &mut st);
        assert!(ui.get_set_items().row_data(0).unwrap().favorite);
        assert_eq!(st.series.active, Some(9));
        ui.set_set_open(false);
        // Temporary ungrouped rows belong to a profile selection. Returning
        // to an unfinished date must rebuild the original grouped history.
        st.results = Rc::new(st.sets.project(vec![1, 2, 3], true, false));
        refresh_rows(&ui, &mut st);
        assert_eq!(ui.get_rows().row_count(), 1);
        assert_eq!(ui.get_rows().row_data(0).unwrap().total, 10);
        let other = history(1..=3);
        other.entries.borrow_mut()[0].meta.saved_unix += 3 * 86400;
        st.entries = other.entries;
        st.sets = Rc::new(mkx_archive::sets::Sets::build(&st.entries.borrow()));
        st.search = Some(SearchIndex::build(&st.entries.borrow()).unwrap());
        st.results = Default::default();
        refresh_rows(&ui, &mut st);
        assert!(!ui.get_filter_error().is_empty());
        assert_eq!(ui.get_until_date(), "2");
        assert_eq!(st.results.count, 2);
        assert_eq!(ui.get_rows().row_count(), 1);
        assert_eq!(ui.get_rows().row_data(0).unwrap().total, 2);
    }

    fn check_open_set_refresh(ui: &MainWindow) {
        let mut state = history(4..=36);
        let mut req = mkx_ipc::overlay::Request::default();
        let before = overlay::page(ui, &state, &req);
        let first = before.rows[0].id;
        let member = overlay::id(&state.entries.borrow()[12]);
        req.query.group = Some(member);
        req.query.anchor = Some(member);
        let set = overlay::page(ui, &state, &req);
        assert_eq!(set.detail.unwrap().header.id, first);
        assert_eq!(set.anchor, Some(20));
        assert_eq!(set.rows[20 - set.offset].id, member);

        state = history(1..=36);
        state.entries.borrow_mut()[12].match_data = None;
        state.sets = Rc::new(mkx_archive::sets::Sets::build(&state.entries.borrow()));
        let changed = overlay::page(ui, &state, &req);
        let header = changed.detail.unwrap().header;
        assert_ne!(header.id, first);
        assert_eq!(changed.anchor, Some(23));
        let current = &changed.rows[23 - changed.offset];
        assert_eq!((current.id, current.number), (member, 24));
        assert_eq!(current.running, "—");
        assert!(!header.missing.is_empty());
        let restored = state.entries.borrow()[0].match_data.clone();
        state.entries.borrow_mut()[12].match_data = restored;
        state.sets = Rc::new(mkx_archive::sets::Sets::build(&state.entries.borrow()));
        let fixed = overlay::page(ui, &state, &req);
        assert!(fixed.detail.unwrap().header.missing.is_empty());
        assert_ne!(fixed.rows[23 - fixed.offset].running, "—");

        req.query.favorites = true;
        req.query.all = true;
        assert_eq!(overlay::page(ui, &state, &req).total, 36);
        assert!(
            state
                .search
                .as_ref()
                .unwrap()
                .set_favorite(32, false)
                .unwrap()
        );
        let gone = overlay::page(ui, &state, &req);
        assert!(gone.detail.is_none() && gone.rows.is_empty());
        req.query.favorites = false;
        let other = overlay::page(ui, &history(40..=45), &req);
        assert!(other.detail.is_none() && other.anchor.is_none());
    }

    #[test]
    fn result_opens_one_match_in_a_set_and_restores_the_original_filter() {
        use slint::Model;
        let _window = install_test_window();
        let ui = MainWindow::new().unwrap();
        check_history_model(&ui);
        check_open_set_refresh(&ui);
        let state = Rc::new(RefCell::new(history(1..=10)));
        let data = state.borrow().entries.borrow()[0]
            .match_data
            .clone()
            .unwrap();
        install(&ui, &state);
        DESK.with_borrow_mut(|s| {
            // Supply a completed worker snapshot after the initial loading state.
            s.page = Profile::default();
            s.page.recent = (1..=10)
                .rev()
                .map(|id| Recent {
                    id,
                    label: "match".into(),
                    ..Default::default()
                })
                .collect();
            apply(&ui, &s.page);
        });
        ui.set_favorites_only(true);
        refresh_rows(&ui, &mut state.borrow_mut());
        assert_eq!(state.borrow().results.count, 1);
        assert!(state.borrow().sets.get(1).is_some());
        ui.set_selected(0);
        let before = state.borrow().results.rows.clone();
        // Home actions address the actual personal match regardless of archive filters.
        ui.set_section(Section::Game);
        ui.invoke_refresh_profile_rows();
        assert_eq!(ui.get_profile_rows().row_count(), 10);
        assert!(!ui.invoke_prepare_profile_row(10, false));
        assert!(ui.invoke_prepare_profile_row(9, false));
        assert_eq!(ui.get_section(), Section::Game);
        assert_eq!(series::target(&state.borrow(), 0), Some(9));
        ui.invoke_recent_match(-1);
        assert_eq!(state.borrow().results.rows, before);
        for index in 0..10 {
            ui.invoke_recent_match(index);
            let st = state.borrow();
            assert_eq!(st.results.rows, [index as usize]);
            assert_eq!(series::target(&st, 0), Some(index as usize));
            assert_eq!(series::current(&ui, &st), Some(index as usize));
            drop(st);
            ui.invoke_recent_match(-1);
            assert!(ui.get_favorites_only());
            assert_eq!(state.borrow().results.rows, before);
            assert_eq!(ui.get_selected(), 0);
        }
        let temp = tempfile::tempdir().unwrap();
        let owner = SteamId::try_from(0x0110_0001_0000_0001u64).unwrap();
        for entry in state.borrow().entries.borrow().iter().rev() {
            let mut meta = entry.meta.clone();
            meta.source = "RecentRecording1".into();
            meta.favorite = false;
            meta.recorder = None;
            meta.info.fighters = vec!["alien".into(), "aztec".into()];
            meta.info.variations = vec!["alien2".into(), "aztec1".into()];
            let e = mkx_record::history::Observation {
                key: mkx_record::history::MatchKey {
                    session: [1; 16],
                    start: entry.match_id.unwrap(),
                },
                meta,
                owner: Some(owner),
                mtch: data.bytes().to_vec(),
                fingerprint: None,
            };
            assert!(mkx_archive::observe(temp.path(), &e, || true).unwrap());
        }
        let p = Cache::system()
            .query(temp.path(), owner, 1, Default::default(), || true)
            .unwrap()
            .unwrap();
        let (panel, trend) = trend::build(p.history(), &(0, String::new(), String::new()), None);
        assert_eq!(panel.sets[0].value, "1");
        assert_eq!(panel.sets[1].value, "1");
        assert_eq!(panel.totals[1].value, "10");
        assert!(!panel.totals[2].enabled);
        assert_eq!(panel.points.len(), 1);
        DESK.with_borrow_mut(|s| {
            s.page.generation = 55;
            s.page.trend = panel;
            s.trend = trend;
        });
        assert!(ui.get_archive_score().played.is_empty());
        ui.set_viewer(mkx_ui::viewer_id(2).into());
        ui.set_outcome(1);
        DESK.with_borrow_mut(|s| s.personal = Some(p.history().personal()));
        ui.invoke_sync_history_score();
        assert_eq!(viewer(&ui), mkx_ui::viewer_id(1).as_str());
        assert_eq!(ui.get_viewer(), mkx_ui::viewer_id(2).as_str());
        assert_eq!(state.borrow().results.count, 1);
        ui.set_outcome(0);
        assert_eq!(ui.get_archive_score().played, "1");
        assert_eq!(ui.get_archive_score().wins, "1");
        assert_eq!(
            history_score(None, [1, 2, 355].into_iter()).unwrap().played,
            "2"
        );
        series::install(&ui, &state, false);
        // Returning from an ungrouped drilldown cannot leak its membership
        // into the ordinary archive when a date is still incomplete.
        ui.set_from_date("2".into());
        ui.set_selected(refilter(&ui, &mut state.borrow_mut()));
        assert_eq!(state.borrow().results.count, 1);
        assert_eq!(ui.get_selected(), 0);
        ui.invoke_recent_match(10);
        assert!(ui.get_from_trend() && !state.borrow().grouped());
        assert_eq!(state.borrow().results.count, 10);
        ui.invoke_recent_match(-1);
        assert!(ui.get_favorites_only() && state.borrow().grouped());
        assert_eq!(ui.get_from_date(), "2");
        assert_eq!(state.borrow().results.count, 1);
        assert_eq!(ui.get_rows().row_count(), 1);
        assert_eq!(ui.get_rows().row_data(0).unwrap().total, 10);
        assert_eq!(ui.get_selected(), 0);
        ui.set_from_date(Default::default());
        ui.set_selected(refilter(&ui, &mut state.borrow_mut()));
        assert_eq!(ui.get_selected(), 0);
        state.borrow_mut().settings.flat_history = true;
        ui.invoke_recent_match(i32::from(mkx_ipc::profile::SETS) + 10);
        assert!(state.borrow().grouped() && ui.get_history_summary());
        assert_eq!(ui.get_archive_score().played, "10");
        assert_eq!(state.borrow().results.rows.len(), 1);
        assert_eq!(state.borrow().results.count, 10);
        assert_eq!(series::target(&state.borrow(), 0), None);
        ui.set_favorites_only(true);
        refresh_rows(&ui, &mut state.borrow_mut());
        assert_eq!(state.borrow().results.count, 1);
        ui.invoke_open_set(0);
        assert!(ui.get_set_open());
        assert_eq!(ui.get_set_len(), 1);
        ui.invoke_set_toggle();
        assert_eq!(ui.get_set_len(), 10);
        assert_eq!(ui.get_archive_score().played, "1");
        assert_eq!(ui.get_set_at(), 3);
        ui.set_set_open(false);
        let mut req = mkx_ipc::overlay::Request::default();
        assert!(!overlay::page(&ui, &state.borrow(), &req).grouped);
        req.query.segment = Some((55, mkx_ipc::profile::SETS));
        let page = overlay::page(&ui, &state.borrow(), &req);
        assert!(page.grouped);
        assert_eq!((page.total, page.matches_found), (1, 10));
        assert_eq!(page.summary.unwrap().played, "10");
        req.query.group = Some(page.rows[0].id);
        req.query.favorites = true;
        let page = overlay::page(&ui, &state.borrow(), &req);
        assert!(page.detail.is_some());
        assert_eq!((page.total, page.rows[0].number), (1, 4));
        assert_eq!(page.summary.unwrap().played, "1");
        req.query.all = true;
        assert_eq!(overlay::page(&ui, &state.borrow(), &req).total, 10);
        ui.invoke_recent_match(-1);
        assert!(ui.get_favorites_only() && state.borrow().settings.flat_history);
        assert!(ui.get_history_summary());
        assert_eq!(ui.get_archive_score().played, "1");
        assert!(!state.borrow().grouped());
        assert_eq!(state.borrow().results.rows, before);
        state.borrow_mut().settings.flat_history = false;
        ui.set_roster_open(true);
        ui.invoke_roster_change(0, 0);
        let key = DESK.with_borrow(|s| s.page.roster.as_ref().unwrap().rows[0].key);
        ui.invoke_roster_change(2, key.into());
        DESK.with_borrow(|s| {
            let rows = &s.page.roster.as_ref().unwrap().rows;
            assert_eq!(rows.len(), 2);
            assert_eq!(rows[1].key, key + 2);
            assert_eq!(rows[1].score.wins, "10");
        });
        ui.set_duel_open(true);
        let change = |cmd| ui.invoke_duel_change(cmd, Default::default());
        change(97);
        assert!(ui.get_duel().grid.open);
        DESK.with_borrow(|s| {
            let p = s.page.duel.as_ref().unwrap();
            let m = p.matrix.as_ref().unwrap();
            assert_eq!((m.rows.len(), m.total, m.cells.len()), (1, 1, 1));
            assert_eq!(m.cells[0].tone, 2);
            assert_eq!(m.cells[0].record(), "10 / 0");
        });
        change(200);
        assert!(ui.get_duel().detail);
        ui.invoke_recent_match(250);
        assert_eq!(state.borrow().results.count, 10);
        ui.invoke_recent_match(-1);
        change(43);
        assert!(ui.get_duel().grid.open);
        change(101);
        assert_eq!(ui.get_duel().score.wins, "10");
        let labels = ui.get_duel().labels.row_data(0).unwrap().name;
        let rows = ui.get_profile_rows().row_count();
        change(2);
        let options = ui.get_duel().choices;
        assert_eq!(options.row_count(), 2);
        for n in 0..2 {
            assert!(options.row_data(n).unwrap().info.contains("10"));
        }
        ui.invoke_duel_change(14, "not-a-fighter".into());
        assert_eq!(ui.get_duel().score.wins, "10");
        assert_eq!(ui.get_duel().choices.row_count(), 0);
        assert_eq!(ui.get_duel().labels.row_data(0).unwrap().name, labels);
        assert_eq!(ui.get_profile_rows().row_count(), rows);
        change(11);
        assert_eq!(ui.get_duel().field, 0);
        assert_eq!(ui.get_duel().score.wins, "10");
        change(2);
        ui.invoke_duel_change(14, "котал кан".into());
        let i = DESK.with_borrow(|s| {
            let p = s.page.duel.as_ref().unwrap();
            p.choices.iter().position(|r| r.key % 5 == 1).unwrap()
        });
        change(20 + i as i32);
        change(3);
        ui.invoke_duel_change(14, "Player1".into());
        change(20);
        let picked = DESK.with_borrow(|s| s.page.duel.as_ref().unwrap().query.criteria());
        assert!(picked.against.is_some() && picked.picks.iter().all(|n| *n != 0));
        change(1);
        ui.invoke_duel_change(14, "draft".into());
        change(98);
        change(97);
        change(98);
        change(99);
        DESK.with_borrow(|s| assert_eq!(s.page.duel.as_ref().unwrap().query, picked));
        change(9);
        assert!(!ui.get_duel().available);
        change(8);
        assert_eq!(ui.get_duel().score.played, "10");
        ui.invoke_recent_match(250);
        assert_eq!(state.borrow().results.count, 10);
        ui.invoke_recent_match(-1);
        assert_eq!(state.borrow().results.rows, before);
        // Back in the window also leaves the archive and shows the profile again.
        ui.set_section(Section::Profile);
        ui.invoke_refresh_profile_rows();
        assert_eq!(ui.get_profile_rows().row_count(), 10);
        change(2);
        ui.invoke_duel_change(14, "draft".into());
        change(10);
        assert!(!ui.get_duel().picked);
        assert_eq!(ui.get_duel().field, 0);
        assert_eq!(ui.get_profile_rows().row_count(), 0);
        change(98);
        change(99);
        DESK.with_borrow(|s| assert_eq!(s.page.duel.as_ref().unwrap().query, DuelQuery::default()));
        change(98);
        ui.set_duel_open(false);
        let key = i32::from(key);
        for key in [key, key + 2, 0, 1, 3, 4, 5, 6, 10, 11] {
            ui.invoke_recent_match(key + 10);
            assert!(ui.get_from_trend() && !ui.get_favorites_only());
            assert_eq!(state.borrow().results.count, 10);
            ui.set_player_filter("Player1".into());
            ui.set_favorites_only(true);
            refresh_rows(&ui, &mut state.borrow_mut());
            assert_eq!(state.borrow().results.rows, [6]);
            assert_eq!(series::current(&ui, &state.borrow()), None);
            ui.invoke_recent_match(-1);
            assert!(ui.get_favorites_only() && ui.get_player_filter().is_empty());
            assert_eq!(state.borrow().results.rows, before);
            assert_eq!(ui.get_selected(), 0);
        }
        ui.invoke_roster_change(0, 5);
        ui.set_opponent_search("pLaYeR1".into());
        ui.invoke_roster_change(6, 0);
        DESK.with_borrow(|s| {
            let p = s.page.roster.as_ref().unwrap();
            assert_eq!(p.total, 1);
            assert_eq!(p.rows[0].score.played, "10");
        });
        ui.invoke_recent_match(i32::from(mkx_ipc::profile::RIVAL_ROW) + 10);
        assert_eq!(state.borrow().results.count, 10);
        ui.invoke_recent_match(-1);
        ui.set_opponent_search(mkx_ui::viewer_id(2).into());
        ui.invoke_roster_change(6, 0);
        ui.invoke_roster_change(4, 0);
        ui.invoke_roster_change(2, key);
        DESK.with_borrow(|s| {
            let p = s.page.roster.as_ref().unwrap();
            assert!(p.query.against.is_some());
            assert_eq!(p.rows[1].score.played, "10");
        });
        for k in [0, key + 2] {
            ui.invoke_recent_match(k + 10);
            assert_eq!(state.borrow().results.count, 10);
            ui.invoke_recent_match(-1);
            assert!(ui.get_favorites_only());
        }
        ui.invoke_roster_change(5, 0);
        assert_eq!(ui.get_roster().source, 5);
        assert_eq!(ui.get_roster().total, 1);
        ui.set_opponent_search("no results".into());
        ui.invoke_roster_change(6, 0);
        assert_eq!(ui.get_roster().total, 0);
        assert!(segment(50, 1).is_none());
        assert!(segment(55, 1).unwrap().includes(1, 1));
        // Twelve sessions of two matches. The limit belongs to the rendered
        // preview, never to the source matches or the destination in history.
        let dir = tempfile::tempdir().unwrap();
        let base = state.borrow().entries.borrow()[0].clone();
        let mut entries = Vec::new();
        for n in 0..24 {
            let mut entry = base.clone();
            entry.match_id = Some(n + 1);
            entry.meta.saved_unix = 1_700_000_000 + n / 2 * 3600 + n % 2 * 60;
            entry.meta.players[1].steam_id = Some(mkx_ui::viewer_id(100 + n as u32 / 2));
            entry.meta.players[1].name = Some(format!("Opponent {:02}", n / 2));
            entry.meta.source = "RecentRecording1".into();
            entry.meta.recorder = None;
            entry.meta.info.fighters = vec!["alien".into(), "aztec".into()];
            entry.meta.info.variations = vec!["alien2".into(), "aztec1".into()];
            let obs = mkx_record::history::Observation {
                key: mkx_record::history::MatchKey {
                    session: [2; 16],
                    start: n + 1,
                },
                meta: entry.meta.clone(),
                owner: Some(owner),
                mtch: data.bytes().to_vec(),
                fingerprint: None,
            };
            assert!(mkx_archive::observe(dir.path(), &obs, || true).unwrap());
            entries.push(entry);
        }
        entries.reverse();
        let p = Cache::system()
            .query(dir.path(), owner, 2, Default::default(), || true)
            .unwrap()
            .unwrap();
        let (panel, trend) = trend::build(p.history(), &(0, String::new(), String::new()), None);
        assert_eq!(panel.sets[0].value, "12");
        DESK.with_borrow_mut(|s| {
            s.page.generation = 56;
            s.sources = Default::default();
            s.page.trend = panel;
            s.trend = trend;
            s.page.duel = Some(s.duel(DuelQuery::default()));
        });
        *state.borrow_mut() = State {
            sets: Rc::new(mkx_archive::sets::Sets::build(&entries)),
            search: Some(SearchIndex::build(&entries).unwrap()),
            entries: Rc::new(RefCell::new(entries)),
            ..Default::default()
        };
        ui.set_section(Section::Profile);
        ui.set_roster_open(false);
        ui.set_favorites_only(false);
        ui.set_sets_open(true);
        ui.set_duel_open(false);
        ui.set_set_player("Opponent 00".into());
        ui.invoke_refresh_profile_rows();
        assert_eq!(ui.get_profile_rows().row_count(), 1);
        assert!(ui.invoke_prepare_profile_row(0, true));
        assert_eq!(state.borrow().results.rows.len(), 1);
        ui.invoke_recent_match(-1);
        ui.set_set_player(mkx_ui::viewer_id(101).into());
        ui.invoke_refresh_profile_rows();
        assert_eq!(ui.get_profile_rows().row_count(), 1);
        ui.set_set_player("not-found".into());
        ui.invoke_refresh_profile_rows();
        assert_eq!(ui.get_profile_rows().row_count(), 0);
        ui.set_set_player(Default::default());
        // A P2 viewer switches the same two previews without losing the source filters.
        for entry in state.borrow().entries.borrow_mut().iter_mut() {
            entry.meta.players.swap(0, 1);
        }
        ui.invoke_refresh_profile_rows();
        assert!(ui.get_profile_rows().iter().all(|m| m.p2.mine));
        ui.invoke_change_side(true);
        assert!(ui.get_profile_rows().iter().all(|m| m.p1.mine));
        ui.set_sets_open(false);
        DESK.with_borrow_mut(|s| {
            s.page.duel = Some(s.duel(DuelQuery::default()));
        });
        ui.set_duel_open(true);
        ui.invoke_refresh_profile_rows();
        assert_eq!(ui.get_profile_rows().row_count(), 0);
        DESK.with_borrow_mut(|s| {
            let p = s
                .trend
                .as_ref()
                .unwrap()
                .fighters
                .iter()
                .position(|f| f[0].played() > 0)
                .unwrap();
            s.page.duel = Some(s.duel(DuelQuery {
                picks: [30 + p as u8 * 5, 0],
                ..Default::default()
            }));
        });

        ui.invoke_refresh_profile_rows();
        assert_eq!(ui.get_profile_rows().row_count(), 10);
        assert!(ui.get_profile_rows().iter().all(|m| m.p1.mine));
        ui.invoke_change_side(false);
        assert!(ui.get_profile_rows().iter().all(|m| m.p2.mine));
        for entry in state.borrow().entries.borrow_mut().iter_mut() {
            entry.meta.players.swap(0, 1);
        }
        ui.set_duel_open(false);
        ui.set_sets_open(true);
        ui.invoke_refresh_profile_rows();
        assert_eq!(ui.get_profile_rows().row_count(), 10);
        assert!(!ui.invoke_prepare_profile_row(10, true));
        assert!(ui.invoke_prepare_profile_row(9, true));
        assert_eq!(state.borrow().results.rows.len(), 12);
        ui.invoke_open_set(9);
        assert!(ui.get_set_open());
        assert_eq!(ui.get_set_len(), 2);
        ui.set_set_open(false);
        ui.invoke_recent_match(-1);
        ui.set_sets_open(false);
        ui.set_duel_open(true);
        ui.invoke_refresh_profile_rows();
        assert_eq!(ui.get_profile_rows().row_count(), 10);
        assert!(ui.invoke_prepare_profile_row(0, false));
        assert_eq!(state.borrow().results.rows.len(), 24);
        assert_eq!(series::target(&state.borrow(), 0), Some(0));
        ui.invoke_recent_match(-1);
        let mut req = mkx_ipc::overlay::Request {
            action: mkx_ipc::overlay::Action::Profile {
                generation: 0,
                step: 0,
            },
            ..Default::default()
        };
        req.query.preview_sets = true;
        let sets = overlay::page(&ui, &state.borrow(), &req);
        assert_eq!(sets.rows.len(), 10);
        req.action = mkx_ipc::overlay::Action::Browse;
        req.query.preview_sets = false;
        req.query.segment = Some((56, mkx_ipc::profile::SETS));
        let full = overlay::page(&ui, &state.borrow(), &req);
        assert_eq!(full.total, 12);
        assert_eq!(sets.rows[9].id, full.rows[9].id);
        req.query.group = Some(sets.rows[9].id);
        let selected = overlay::page(&ui, &state.borrow(), &req);
        assert!(selected.detail.is_some());
        assert_eq!(selected.total, 2);
        ui.set_duel_open(false);
        ui.set_roster_open(true);
        ui.set_opponent_search(Default::default());
        ui.invoke_roster_change(0, 5);
        let rows = ui.get_roster().rows;
        assert_eq!(rows.row_count(), 12);
        let last = rows.row_data(11).unwrap();
        assert!(last.name.starts_with("Opponent 11"));
        let token = DESK.with_borrow(|s| s.local_rival(last.key)).unwrap();
        let query = RosterQuery {
            source: 5,
            offset: 6,
            ..Default::default()
        };
        let wire = super::page(Some(query), "", None).roster.unwrap();
        // A queue cancellation must still carry the requested profile projection.
        // This exercises the actual page builder with both filters and real match rows.
        for projection in [
            mkx_ipc::overlay::Query {
                roster: Some(query),
                ..Default::default()
            },
            mkx_ipc::overlay::Query {
                preview_sets: true,
                ..Default::default()
            },
            mkx_ipc::overlay::Query {
                duel: Some(DuelQuery::default()),
                ..Default::default()
            },
            mkx_ipc::overlay::Query {
                duel: Some(DuelQuery::matrix()),
                ..Default::default()
            },
            mkx_ipc::overlay::Query {
                preview_home: true,
                ..Default::default()
            },
        ] {
            let request = mkx_ipc::overlay::Request {
                session: 3,
                serial: 8,
                query: projection,
                action: mkx_ipc::overlay::Action::Cancel { profile: true },
            };
            assert!(request.valid());
            state.borrow_mut().settings.reduce_motion = true;
            ui.set_watch_phase(crate::ui::WatchPhase::Cancelling);
            overlay::playback(None);
            let pending = overlay::page(&ui, &state.borrow(), &request);
            assert!(pending.waiting && pending.reduce_motion && pending.playback_end.is_none());
            assert!(pending.matches(&request));
            ui.set_watch_phase(crate::ui::WatchPhase::Idle);
            overlay::playback(Some(mkx_ipc::overlay::PlaybackEnd::Cancelled));
            let done = overlay::page(&ui, &state.borrow(), &request);
            assert!(!done.waiting && done.matches(&request));
            assert_eq!(
                done.playback_end,
                Some(mkx_ipc::overlay::PlaybackEnd::Cancelled)
            );
            assert_eq!(pending.profile, done.profile);
            assert_eq!(pending.rows, done.rows);
            overlay::playback(None);
        }
        // Both views must resolve the same keyed order without re-sorting each scroll.
        DESK.with_borrow(|s| {
            let keys = s.sources.rival_order(query, s.trend.as_deref(), "");
            assert!(Arc::ptr_eq(&keys, &s.rivals));
            let next = RosterQuery { offset: 1, ..query };
            assert!(Arc::ptr_eq(
                &keys,
                &s.sources.rival_order(next, s.trend.as_deref(), "")
            ));
        });
        // The desktop list is virtual and permits choosing entries beyond the IPC page.
        assert_eq!(
            ui.get_roster().hints.row_count(),
            ui.get_roster().rows.row_count()
        );
        assert!(!ui.get_roster().hints.row_data(0).unwrap().info.is_empty());
        assert_eq!(wire.rows.len(), 6);
        assert_eq!(wire.rows[5].opponent, Some(token));
        ui.invoke_recent_match(last.key + 10);
        assert_eq!(state.borrow().results.count, 2);
        ui.invoke_recent_match(-1);
        change(last.key + 100);
        assert_eq!(ui.get_duel().score.played, "2");
        DESK.with_borrow(|s| assert_eq!(s.page.duel.as_ref().unwrap().query.against, Some(token)));
        change(99);
        change(3);
        let all = ui.get_duel().choices;
        assert!(all.row_count() > mkx_ipc::profile::CHOICE_ROWS);
        assert!(
            all.row_data(all.row_count() - 1)
                .unwrap()
                .info
                .contains("2")
        );
        let selected = all.row_data(all.row_count() - 1).unwrap().names;
        ui.invoke_duel_change(17, (all.row_count() - 1).to_string().into());
        assert_eq!(ui.get_duel().labels.row_data(2).unwrap().name, selected);
        assert_eq!(ui.get_duel().score.played, "2");
        change(98);
        ui.set_opponent_search("Opponent 1".into());
        ui.invoke_roster_change(6, 0);
        assert_eq!(ui.get_roster().hints.row_count(), 2);
        ui.invoke_roster_change(7, 1);
        assert_eq!(ui.get_roster().rows.row_count(), 1);
        assert_eq!(ui.get_roster().rows.row_data(0).unwrap().name, last.name);
        assert!(DESK.with_borrow(|s| s.local_rival(last.key)).is_none());
        ui.set_opponent_search(mkx_ui::viewer_id(111).into());
        ui.invoke_roster_change(6, 0);
        assert_eq!(ui.get_roster().rows.row_count(), 1);
        assert_eq!(ui.get_roster().rows.row_data(0).unwrap().name, last.name);
        DESK.set(Desk::default());
    }

    #[test]
    fn offline_profile_keeps_missing_steam_rows_distinct_from_zero_matches() {
        let home = tempfile::tempdir().unwrap();
        let owner = SteamId::try_from(0x0110_0001_0000_0001_u64).unwrap();
        profiles::confirm(
            home.path(),
            &GameProfile {
                id: owner,
                name: None,
            },
            1,
            || true,
        )
        .unwrap();
        let mut rows = mkx_record::career::boards::Readings::new(owner);
        for board in Board::ALL {
            if board == Board::CompetitiveLadder {
                continue;
            }
            let mut details = [0; 14];
            if board == Board::Player1v1 {
                details[1] = 4;
                details[2] = 1;
                details[6] = 3;
                details[8] = 5;
            }
            assert!(rows.accept(board, owner.get(), 709, &details));
        }
        let updated = 1_700_000_000;
        career::boards::publish(home.path(), owner, &rows, updated, || true).unwrap();
        let job = Job {
            players: None,
            period: None,
            generation: 1,
            revision: 1,
            game: None,
            steam: None,
            manual: Some(owner),
            ui: Weak::default(),
        };
        let page = load(home.path(), &job, &mut Cache::system(), || true)
            .unwrap()
            .page;
        assert_eq!(page.modes.len(), Board::ALL.len());
        for (board, mode) in Board::ALL.into_iter().zip(&page.modes) {
            assert_eq!(mode.name, mode_name(board));
            if board == Board::CompetitiveLadder {
                assert_eq!(mode.rank, "—");
                assert_eq!(mode.best, "—");
                assert_eq!(mode.updated, "—");
                assert_eq!(mode.score.played, "—");
            } else {
                assert_eq!(mode.rank, "#709");
                assert_eq!(mode.updated, timestamp_label(updated));
                if board == Board::Player1v1 {
                    assert_eq!(mode.score.played, "5");
                    assert_eq!(mode.best, "3");
                } else {
                    assert_eq!(mode.score.played, "0");
                    assert_eq!(mode.score.rate, "—");
                    assert_eq!(mode.best, "0");
                }
            }
        }
        assert_eq!(page.mkx[0].played, "—");
        assert_eq!(page.local.played, "0");
    }

    #[test]
    fn separate_viewed_and_playing_profiles_and_missing_steam_account() {
        let home = tempfile::tempdir().unwrap();
        let mut cache = Cache::system();
        let mut job = Job {
            players: None,
            period: None,
            generation: 1,
            revision: 1,
            game: None,
            steam: None,
            manual: None,
            ui: Weak::default(),
        };
        let read = |job: &Job, cache: &mut Cache| load(home.path(), job, cache, || true).unwrap();
        let empty = read(&job, &mut cache);
        assert_eq!(empty.page.count, 0);
        assert!(!empty.page.message.is_empty());
        let id = |n: u64| SteamId::try_from(0x0110_0001_0000_0000 + n).unwrap();
        for (n, name) in [(1, "First"), (2, "Second")] {
            profiles::confirm(
                home.path(),
                &GameProfile {
                    id: id(n),
                    name: Some(name.into()),
                },
                n as i64,
                || true,
            )
            .unwrap();
        }
        job.steam = Some(id(3));
        let unknown = read(&job, &mut cache);
        assert_eq!(unknown.page.position, 0);
        assert_eq!(unknown.neighbors[1], Some(id(2)));
        assert_eq!(unknown.choices, vec![id(2), id(1)]);
        assert!(unknown.page.accounts.iter().all(|a| !a.selected));
        job.steam = Some(id(1));
        let steam = read(&job, &mut cache);
        assert!(steam.page.steam_active && !steam.page.playing);
        assert!(steam.page.accounts[1].selected);
        assert_eq!(steam.page.accounts[1].name, "First");
        job.steam = Some(id(3));
        job.game = Some(id(1));
        let playing = read(&job, &mut cache);
        assert!(playing.page.playing);
        assert!(!playing.page.steam_active);
        assert_eq!(playing.page.name, "First");
        assert_eq!(playing.page.modes.len(), 7);
        assert_eq!(playing.page.avatar, art::random_slot());
        assert_eq!(playing.page.local.played, "0");
        assert_eq!(playing.page.local.rate, "—");
        assert_eq!(playing.page.mkx[0].played, "—");
        job.manual = playing.neighbors[1];
        let saved = read(&job, &mut cache);
        assert_eq!(saved.page.name, "Second");
        assert!(saved.page.other && !saved.page.playing);
        assert!(saved.page.accounts[0].selected && !saved.page.accounts[1].selected);
        assert_eq!(saved.page.accounts[1].status, playing.page.status);
        assert_eq!(saved.neighbors[0], job.game);
        assert!(load(home.path(), &job, &mut cache, || false).is_none());
    }
}
