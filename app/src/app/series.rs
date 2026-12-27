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
    reversed: bool,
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
        return (!st.series.members.is_empty())
            .then_some(st.series.active)
            .flatten();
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
    mine_left: bool,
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
        let (item, _) = orient(item, self.mine_left);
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
        mine_left: st.settings.mine_left,
        sets: st
            .grouped()
            .then(|| st.profile_sets.as_ref().unwrap_or(&st.sets).clone()),
        results: st.results.clone(),
        viewer,
        cache: RefCell::new(vec![None; st.results.rows.len().min(64)]),
    })
}

// Only reorder the presentation. Keep original P1/P2 for filtering and replay data.
pub(super) fn orient(mut item: MatchItem, mine_left: bool) -> (MatchItem, bool) {
    let reversed = mine_left && item.p2.mine && !item.p1.mine;
    if reversed {
        std::mem::swap(&mut item.p1, &mut item.p2);
    }
    (item, reversed)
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
    m.hill = g.hill.is_some();
    if m.hill && m.p2.mine {
        std::mem::swap(&mut m.p1, &mut m.p2);
    }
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
    if r.filtered && (!m.hill || k < n) {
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
    m.missing = if m.hill {
        g.match_count(mkx_locale::english()).into()
    } else if g.missing > 0 {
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
        if side == 1
            && let Some(hill) = &g.hill
        {
            let main = &hill.rivals[0];
            p.nick = rival_name(entries, main).into();
            let n = hill.rivals.len() - 1;
            p.fighter = if n == 0 {
                String::new()
            } else if mkx_locale::english() {
                format!(
                    "and {n} more {}",
                    if n == 1 { "opponent" } else { "opponents" }
                )
            } else {
                let word = match (n % 100, n % 10) {
                    (11..=14, _) => "соперников",
                    (_, 1) => "соперник",
                    (_, 2..=4) => "соперника",
                    _ => "соперников",
                };
                format!("и ещё {n} {word}")
            }
            .into();
            let latest = &entries[main.latest];
            let side = usize::from(
                latest.meta.players[0]
                    .steam_id
                    .as_deref()
                    .and_then(|v| v.parse::<u64>().ok())
                    != Some(main.id),
            );
            p.portrait = mkx_record::names::side(&latest.meta.info, side)
                .map_or(0, |(f, _)| art::slot(f.script));
            p.extra = 0;
            p.variation = 0;
            p.trait_name = Default::default();
            p.mine = false;
            p.won = false;
            p.score = g.wins[1].to_string().into();
            continue;
        }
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

fn rival_name(entries: &[Entry], r: &mkx_archive::sets::Rival) -> String {
    let players = &entries[r.latest].meta.players;
    let side = usize::from(
        players[0]
            .steam_id
            .as_deref()
            .and_then(|v| v.parse::<u64>().ok())
            != Some(r.id),
    );
    player_name(&players[side], side)
}

pub(super) fn scope(
    st: &State,
    viewer: &str,
    player: &str,
    fighter: &str,
) -> Option<std::collections::HashSet<usize>> {
    if player.trim().is_empty() && fighter.trim().is_empty() {
        return None;
    }
    let filters = Filters {
        player,
        fighter,
        viewer,
        ..Default::default()
    };
    Some(
        st.search
            .as_ref()
            .and_then(|search| search.select_opponent(&filters).ok())
            .unwrap_or_default()
            .into_iter()
            .collect(),
    )
}

pub(super) fn hill_score(
    entries: &[Entry],
    owner: u64,
    indices: impl Iterator<Item = usize>,
) -> mkx_ipc::profile::Score {
    let mut r = mkx_archive::statistics::Record::default();
    for i in indices {
        let e = &entries[i];
        match e.match_data.as_ref().map(|m| m.outcome()) {
            Some(side @ (1 | 2)) => {
                if e.meta.players[usize::from(side - 1)]
                    .steam_id
                    .as_deref()
                    .and_then(|s| s.parse::<u64>().ok())
                    == Some(owner)
                {
                    r.wins += 1;
                } else {
                    r.losses += 1;
                }
            }
            Some(3) => r.draws += 1,
            _ => r.unknown += 1,
        }
    }
    profile::score(Some(r))
}

pub(super) fn running(g: &Set, n: usize, m: &MatchItem, reversed: bool) -> SharedString {
    if g.hill.is_some() {
        return if m.p1.mine && m.p1.won || m.p2.mine && m.p2.won {
            tr!("Победа", "Win")
        } else if m.p1.won || m.p2.won {
            tr!("Пораж.", "Loss")
        } else if m.outcome == 3 {
            tr!("Ничья", "Draw")
        } else {
            "—"
        }
        .into();
    }
    g.scores[n].map_or_else(
        || "—".into(),
        |[a, b]| {
            if reversed {
                format!("{b} : {a}")
            } else {
                format!("{a} : {b}")
            }
            .into()
        },
    )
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
    let selection = g.hill.as_ref().and_then(|h| {
        scope(
            st,
            &h.owner.to_string(),
            &ui.get_hill_player_query(),
            &ui.get_hill_fighter(),
        )
    });
    let members: Vec<_> = g
        .games
        .iter()
        .enumerate()
        .filter_map(|(n, &j)| {
            ((all || r.hit(j)) && selection.as_ref().is_none_or(|ids| ids.contains(&j)))
                .then_some(n)
        })
        .collect();
    if let Some(h) = &g.hill {
        ui.set_hill_score(profile::convert(&hill_score(
            &st.entries.borrow(),
            h.owner,
            members.iter().map(|&n| g.games[n]),
        )));
    }
    if members.is_empty() {
        st.series.members.clear();
        ui.set_set_items(Default::default());
        ui.set_set_len(0);
        ui.set_set_at(0);
        ui.set_set_start(0);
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
    let (head, reversed) = orient(
        summary(
            &st.entries.borrow(),
            st.visible_sets(),
            r,
            g,
            &history_viewer(ui, st),
        ),
        st.settings.mine_left,
    );
    ui.set_set_head(head);
    ui.set_left_stats(stats(g, usize::from(reversed)));
    ui.set_right_stats(stats(g, usize::from(!reversed)));
    st.series.reversed = reversed;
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
    let filtered = !ui.get_set_head().status.is_empty();
    let item = |pos: usize| {
        let index = key(pos);
        let no = s.members[pos];
        let mut m = row(&st.entries.borrow()[index], &viewer);
        m.number = (no + 1) as i32;
        m.found = filtered && st.results.hit(index);
        m.running = running(g, no, &m, s.reversed);
        orient(m, st.settings.mine_left).0
    };
    let end = (start + 9).min(len);
    ui.set_set_items(ModelRc::new(VecModel::from(
        (start..end).map(item).collect::<Vec<_>>(),
    )));
    ui.set_set_at(at as i32);
    ui.set_set_start(start as i32);
    ui.set_set_len(len as i32);
}

// A session uses the other field as a constraint. For profile sets count
// whole sets and walk the cached projection only while searching.
pub(super) fn scope_hints(
    st: &State,
    viewer: &str,
    group: Option<&Set>,
    fighter: bool,
    text: &str,
    other: &str,
    page: std::ops::Range<usize>,
) -> Vec<mkx_ipc::overlay::Hint> {
    let Some(search) = &st.search else {
        return vec![];
    };
    let entries = st.entries.borrow();
    let mut players = std::collections::HashMap::<&str, usize>::new();
    if let Some(g) = group {
        let ids = if fighter {
            scope(st, viewer, other, "")
        } else {
            scope(st, viewer, "", other)
        };
        let visible = || {
            g.games
                .iter()
                .copied()
                .filter(|i| ids.as_ref().is_none_or(|v| v.contains(i)))
        };
        if fighter {
            let mut counts = std::collections::HashMap::new();
            for i in visible() {
                let info = &entries[i].meta.info;
                let mut first = None;
                for side in 0..2 {
                    if let Some((f, v)) = mkx_record::names::side(info, side) {
                        if first.is_none_or(|(script, _)| script != f.script) {
                            *counts.entry((f.script, 0)).or_insert(0usize) += 1;
                        }
                        if v != 0 && first != Some((f.script, v)) {
                            *counts.entry((f.script, v)).or_insert(0usize) += 1;
                        }
                        first = Some((f.script, v));
                    }
                }
            }
            return search
                .fighter_hints(text, mkx_locale::english())
                .filter_map(|(h, _)| {
                    let count = counts.get(&(h.script, h.variation()))?;
                    let mut hint = fighter_hint(h, Default::default());
                    hint.info = tr!(format, "Матчей: {count}", "Matches: {count}");
                    Some(hint)
                })
                .skip(page.start)
                .take(page.len())
                .collect();
        }
        for i in visible() {
            for p in &entries[i].meta.players {
                if let Some(id) = p.steam_id.as_deref().filter(|id| *id != viewer) {
                    *players.entry(id).or_default() += 1;
                }
            }
        }
    } else {
        let cached = st.overlay_sets.borrow();
        let Some((_, sets)) = cached.as_ref() else {
            return vec![];
        };
        for (i, e) in entries.iter().enumerate() {
            if sets.get(i).is_some_and(|g| g.games.first() == Some(&i)) {
                for p in &e.meta.players {
                    if let Some(id) = p.steam_id.as_deref().filter(|id| *id != viewer) {
                        *players.entry(id).or_default() += 1;
                    }
                }
            }
        }
    }
    search
        .players(text)
        .filter_map(|h| players.get(h.steam_id.as_str()).map(|count| (h, count)))
        .skip(page.start)
        .take(page.len())
        .map(|(h, count)| {
            let mut hint = player_hint(h);
            hint.info = if group.is_some() {
                tr!(format, "Матчей: {count}", "Matches: {count}")
            } else {
                tr!(format, "Сетов: {count}", "Sets: {count}")
            };
            hint
        })
        .collect()
}

pub(super) fn install(ui: &MainWindow, state: &Rc<RefCell<State>>, readable: bool) {
    let s = state.clone();
    let ui_for_hints = ui.as_weak();
    ui.on_scope_hints(move |hill, fighter, text| {
        let Some(ui) = ui_for_hints.upgrade() else {
            return Default::default();
        };
        let st = s.borrow();
        let group = if hill {
            st.series.active.and_then(|i| st.visible_sets().get(i))
        } else {
            None
        };
        let other = if !hill {
            SharedString::default()
        } else if fighter {
            ui.get_hill_player_query()
        } else {
            ui.get_hill_fighter()
        };
        let hints = scope_hints(
            &st,
            &history_viewer(&ui, &st),
            group,
            fighter,
            &text,
            &other,
            0..256,
        );
        ModelRc::new(VecModel::from(
            hints.into_iter().map(suggestion).collect::<Vec<_>>(),
        ))
    });
    let weak = ui.as_weak();
    let s = state.clone();
    ui.on_change_side(move |on| {
        let Some(ui) = weak.upgrade() else { return };
        let mut st = s.borrow_mut();
        if st.settings.mine_left == on {
            return;
        }
        st.settings.mine_left = on;
        let failed = !readable || st.settings.save().is_err();
        ui.set_mine_left(on);
        render_rows(&ui, &st);
        if ui.get_set_open()
            && let Some(i) = st.series.active
        {
            populate(&ui, &mut st, i, ui.get_set_all());
        }
        drop(st);
        if ui.get_section() == Section::Game
            || ui.get_section() == Section::Profile && (ui.get_duel_open() || ui.get_sets_open())
        {
            ui.invoke_refresh_profile_rows();
        }
        overlay::changed();
        if failed {
            ui.invoke_notify(
                NoticeKind::Warning,
                tr!(
                    "Порядок игроков сохранится только до закрытия хаба",
                    "Player order will reset when you close the hub"
                )
                .into(),
            );
        }
    });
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
        ui.set_hill_player(Default::default());
        ui.set_hill_player_key(Default::default());
        ui.set_hill_fighter(Default::default());
        st.series.last_hit = None;
        populate(&ui, &mut st, i, false);
        ui.set_hill_filters(false);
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
    ui.on_hill_search(move || {
        let Some(ui) = weak.upgrade() else { return };
        let mut st = s.borrow_mut();
        if let Some(i) = st.series.active {
            populate(&ui, &mut st, i, ui.get_set_all());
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
