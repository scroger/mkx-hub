//! Both clients use the same set summary and the same match indices.
use super::*;
use crate::ui::SetStat;
use mkx_archive::sets::{Fighter, Results, Set, Sets};

impl State {
    pub(super) fn grouped(&self) -> bool {
        self.profile_sets.is_some() || (self.recent.is_none() && !self.settings.flat_history)
    }

    pub(super) fn visible_sets(&self) -> &Sets {
        self.profile_sets.as_ref().unwrap_or(&self.sets)
    }
}

pub(super) fn counts(r: &Results) -> String {
    let n = r.rows.len();
    let m = r.count;
    tr!(
        format,
        "Сетов: {n} · Матчей: {m}",
        "Sets: {n} · Matches: {m}"
    )
}

#[derive(Default)]
pub(super) struct Selection {
    anchor: Option<u64>,
    pub active: Option<usize>,
    last_hit: Option<u64>,
    members: Vec<usize>,
    pub at: usize,
}

impl Selection {
    pub(super) fn remember(&mut self, index: usize, entry: &Entry) {
        self.active = Some(index);
        self.anchor = Some(overlay::id(entry));
    }
}

pub(super) fn position(st: &State, i: usize) -> Option<usize> {
    st.results
        .rows
        .iter()
        .position(|&j| i == j || (st.grouped() && st.visible_sets().same(i, j)))
}
pub(super) fn current(ui: &MainWindow, st: &State) -> Option<usize> {
    let &i = st.results.rows.get(ui.get_selected() as usize)?;
    if st.grouped()
        && let Some(j) = st.series.active
        && st.visible_sets().same(i, j)
    {
        return Some(j);
    }
    Some(i)
}

// Dialog commands always resolve against the active snapshot, never a hidden row.
pub(super) fn target(st: &State, i: i32) -> Option<usize> {
    if i == -2 {
        return st.series.active;
    }
    let &k = st.results.rows.get(i as usize)?;
    (!st.grouped() || st.visible_sets().get(k).is_none()).then_some(k)
}

pub(super) fn fighter(f: &Fighter) -> String {
    mkx_record::names::ROSTER
        .iter()
        .find(|p| p.script == f.script)
        .map_or("—", |p| {
            if mkx_locale::english() {
                p.en[0]
            } else {
                p.ru[0]
            }
        })
        .into()
}

// The list keeps a snapshot of the order, never a borrow of the window state.
// Changes to the library replace all three handles together. File edits on
// the same snapshot are published by installing a new model.
struct HistoryRows {
    entries: Rc<RefCell<Vec<Entry>>>,
    sets: Option<Rc<Sets>>,
    results: Rc<Results>,
    viewer: SharedString,
    // Keep formatted strings for the visible rows and a short scroll in either
    // direction. The storage limit does not grow with the size of the library.
    cache: RefCell<Vec<Option<(usize, MatchItem)>>>,
}

impl slint::Model for HistoryRows {
    type Data = MatchItem;

    fn row_count(&self) -> usize {
        self.results.rows.len()
    }
    fn row_data(&self, index: usize) -> Option<MatchItem> {
        let i = *self.results.rows.get(index)?;
        let mut cache = self.cache.borrow_mut();
        let slot = index % cache.len();
        if let Some((j, item)) = &cache[slot]
            && *j == index
        {
            return Some(item.clone());
        }
        let entries = self.entries.borrow();
        let item = if let Some(sets) = &self.sets {
            display(&entries, sets, &self.results, i, &self.viewer)
        } else {
            row(entries.get(i)?, &self.viewer)
        };
        cache[slot] = Some((index, item.clone()));
        Some(item)
    }
    fn model_tracker(&self) -> &dyn slint::ModelTracker {
        &()
    }
}

pub(super) fn model(st: &State, viewer: SharedString) -> ModelRc<MatchItem> {
    ModelRc::new(HistoryRows {
        entries: st.entries.clone(),
        sets: st
            .grouped()
            .then(|| st.profile_sets.as_ref().unwrap_or(&st.sets).clone()),
        results: st.results.clone(),
        viewer,
        cache: RefCell::new(vec![None; st.results.rows.len().min(64)]),
    })
}

pub(super) fn display(
    entries: &[Entry],
    sets: &Sets,
    r: &Results,
    i: usize,
    viewer: &str,
) -> MatchItem {
    if let Some(g) = sets.get(i) {
        return summary(entries, sets, r, g, viewer);
    }
    row(&entries[i], viewer)
}

pub(super) fn summary(
    entries: &[Entry],
    sets: &Sets,
    r: &Results,
    g: &Set,
    viewer: &str,
) -> MatchItem {
    let first = g.games[0];
    let mut m = row(&entries[first], viewer);
    m.favorite = false;
    m.restorable = false;
    m.status = SharedString::default();
    let n = g.games.len();
    m.total = n as i32;
    let end = date_label(&entries[g.games[n - 1]]);
    if let (Some((day, start)), Some((last, time))) = (m.date.split_once(' '), end.split_once(' '))
        && day == last
    {
        m.clock = format!("{start}–{time}").into();
    }
    let k = r.found(sets, first);
    m.badge = g.badge(mkx_locale::english()).into();
    if r.filtered {
        m.status = tr!(format, "Найдено {k} из {n}", "Found {k} of {n}").into();
    }
    m.media = g
        .games
        .iter()
        .map(|&i| media_keys(&entries[i]))
        .collect::<String>()
        .into();
    m.from_playback = false;
    m.quitality = false;
    m.hint = Default::default();
    m.arena = Default::default();
    m.missing = if g.missing > 0 {
        tr!(format, "Без итога: {}", "Unknown: {}", g.missing).into()
    } else {
        SharedString::default()
    };
    let mut frames = 0u64;
    let mut mode = "";
    for &j in &g.games {
        frames += u64::from(entries[j].meta.info.frames);
        let d = entries[j].match_data.as_ref();
        if mode.is_empty() || d.is_some_and(|d| d.mode().is_some()) {
            mode = match_mode(d);
        }
    }
    m.mode = mode.into();
    let seconds = frames / 60;
    m.duration = if seconds >= 3600 {
        format!(
            "{}:{:02}:{:02}",
            seconds / 3600,
            seconds / 60 % 60,
            seconds % 60
        )
    } else {
        format!("{}:{:02}", seconds / 60, seconds % 60)
    }
    .into();
    for (side, p) in [&mut m.p1, &mut m.p2].into_iter().enumerate() {
        let stats = &g.fighters[side];
        let f = &stats[0];
        let others = stats.len() - 1;
        p.variation = 0;
        p.trait_name = SharedString::default();
        p.portrait = art::slot(f.script);
        let label = fighter(f);
        p.fighter = if others == 0 {
            label
        } else if f.played == stats[1].played {
            p.extra = art::slot(stats[1].script);
            tr!(format, "Бойцы ({})", "Fighters ({})", stats.len())
        } else {
            tr!(format, "{label} (ещё {others})", "{label} (+{others})")
        }
        .into();
        p.won = g.winner() == Some(side);
        p.score = g.wins[side].to_string().into();
    }
    m
}

fn stats(g: &Set, side: usize) -> ModelRc<SetStat> {
    ModelRc::new(VecModel::from(
        g.fighters[side]
            .iter()
            .map(|f| SetStat {
                name: fighter(f).into(),
                portrait: art::slot(f.script),
                games: f.played as i32,
                wins: f.wins as i32,
            })
            .collect::<Vec<_>>(),
    ))
}

pub(super) fn restore(ui: &MainWindow, st: &mut State) {
    let Some(key) = st.series.anchor else { return };
    st.series.active = st
        .entries
        .borrow()
        .iter()
        .position(|e| overlay::id(e) == key);
    if !ui.get_set_open() {
        return;
    }
    if let Some(i) = st.series.active
        && st.grouped()
        && st.visible_sets().get(i).is_some()
        && st.results.found(st.visible_sets(), i) > 0
    {
        populate(ui, st, i, ui.get_set_all());
    } else {
        ui.set_set_open(false);
        ui.set_set_layer(0);
        st.series = Selection::default();
    }
}

fn populate(ui: &MainWindow, st: &mut State, i: usize, all: bool) {
    let Some(g) = st.visible_sets().get(i) else {
        return;
    };
    let r = &st.results;
    let all = all || !r.filtered;
    let members: Vec<_> = g
        .games
        .iter()
        .enumerate()
        .filter_map(|(n, &j)| (all || r.hit(j)).then_some(n))
        .collect();
    if members.is_empty() {
        return;
    }
    let at = members
        .iter()
        .position(|&n| g.games[n] == i)
        .or_else(|| {
            members.iter().position(|&n| {
                Some(overlay::id(&st.entries.borrow()[g.games[n]])) == st.series.last_hit
            })
        })
        .unwrap_or(0);
    if g.games[members[at]] != i {
        ui.set_set_layer(0);
    }
    ui.set_set_all(all);
    ui.set_set_head(summary(
        &st.entries.borrow(),
        st.visible_sets(),
        r,
        g,
        &history_viewer(ui, st),
    ));
    ui.set_left_stats(stats(g, 0));
    ui.set_right_stats(stats(g, 1));
    st.series.members = members;
    st.series.active = Some(i);
    navigate(ui, st, at, true);
}

fn navigate(ui: &MainWindow, st: &mut State, at: usize, refresh: bool) {
    let viewer = history_viewer(ui, st);
    let s = &mut st.series;
    let Some(g) = s
        .active
        .and_then(|i| st.profile_sets.as_ref().unwrap_or(&st.sets).get(i))
    else {
        return;
    };
    let len = s.members.len();
    if len == 0 {
        return;
    }
    let at = at.min(len - 1);
    let key = |pos: usize| g.games[s.members[pos]];
    let i = key(at);
    s.active = Some(i);
    s.anchor = Some(overlay::id(&st.entries.borrow()[i]));
    if st.results.hit(i) {
        s.last_hit = s.anchor;
    }
    s.at = at;
    // Keep the row nodes alive for a second click and avoid rebuilding an
    // unchanged nine-match page when only the selection moves.
    let start = at.saturating_sub(4).min(len.saturating_sub(9));
    if !refresh && ui.get_set_start() == start as i32 {
        ui.set_set_at(at as i32);
        return;
    }
    let item = |pos: usize| {
        let index = key(pos);
        let no = s.members[pos];
        let mut m = row(&st.entries.borrow()[index], &viewer);
        m.number = (no + 1) as i32;
        m.found = st.results.filtered && st.results.hit(index);
        m.running = g.scores[no].map_or_else(|| "—".into(), |[a, b]| format!("{a} : {b}").into());
        m
    };
    let end = (start + 9).min(len);
    ui.set_set_items(ModelRc::new(VecModel::from(
        (start..end).map(item).collect::<Vec<_>>(),
    )));
    ui.set_set_at(at as i32);
    ui.set_set_start(start as i32);
    ui.set_set_len(len as i32);
}

pub(super) fn install(ui: &MainWindow, state: &Rc<RefCell<State>>, readable: bool) {
    let weak = ui.as_weak();
    let s = state.clone();
    ui.on_group_sets(move |on| {
        let Some(ui) = weak.upgrade() else { return };
        let mut st = s.borrow_mut();
        let old = current(&ui, &st);
        st.settings.flat_history = !on;
        let failed = !readable || st.settings.save().is_err();
        ui.set_show_sets(on);
        // A preference change from the other client only affects regular history.
        if st.recent.is_none() {
            if let Some(i) = old {
                let selected = overlay::id(&st.entries.borrow()[i]);
                st.series.anchor = Some(selected);
                st.series.active = Some(i);
            }
            // The current selection may reflect the last valid date range.
            if !ui.get_filter_error().is_empty() {
                let ids = (0..st.entries.borrow().len())
                    .filter(|&i| st.results.hit(i))
                    .collect();
                st.results = Rc::new(st.sets.project(ids, st.results.filtered, on));
                render_rows(&ui, &st);
                restore(&ui, &mut st);
            } else {
                refresh_rows(&ui, &mut st);
            }
        }
        overlay::changed();
        let selected = old.and_then(|i| position(&st, i));
        drop(st);
        if let Some(n) = selected {
            ui.set_selected(n as i32);
        }
        if failed {
            ui.invoke_notify(
                NoticeKind::Warning,
                tr!(
                    "Группировка изменится только до закрытия лаунчера",
                    "Grouping will reset when the launcher closes"
                )
                .into(),
            );
        }
    });
    let weak = ui.as_weak();
    let s = state.clone();
    ui.on_open_set(move |n| {
        let Some(ui) = weak.upgrade() else { return };
        let mut st = s.borrow_mut();
        let Some(&j) = st.results.rows.get(n as usize) else {
            return;
        };
        if !st.grouped() {
            return;
        }
        // The group representative follows archive sorting. Open in match order.
        let Some(g) = st.visible_sets().get(j) else {
            return;
        };
        let Some(&i) = g.games.iter().find(|&&k| st.results.hit(k)) else {
            return;
        };
        ui.set_set_layer(0);
        populate(&ui, &mut st, i, false);
        ui.set_set_open(true);
    });
    let weak = ui.as_weak();
    let s = state.clone();
    let goto = state.clone();
    let w = ui.as_weak();
    ui.on_set_number(move |n| {
        let Some(ui) = w.upgrade() else { return };
        let mut st = goto.borrow_mut();
        if let Some(at) = st.series.members.iter().position(|&i| i + 1 == n as usize) {
            navigate(&ui, &mut st, at, false);
        } else {
            ui.invoke_notify(
                NoticeKind::Warning,
                tr!(
                    "В этом списке нет матча с таким номером",
                    "No match with that number in this list"
                )
                .into(),
            );
        }
    });
    ui.on_set_move(move |n| {
        if let Some(ui) = weak.upgrade() {
            navigate(&ui, &mut s.borrow_mut(), n.max(0) as usize, false);
        }
    });
    let weak = ui.as_weak();
    let s = state.clone();
    ui.on_set_toggle(move || {
        let Some(ui) = weak.upgrade() else { return };
        let mut st = s.borrow_mut();
        if let Some(i) = st.series.active {
            populate(&ui, &mut st, i, !ui.get_set_all());
        }
    });
}
