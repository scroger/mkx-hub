//! Run archive queries on the same index as the window. Keep overlay filters
//! independent, and never accept paths from the game.
use super::*;
use mkx_ipc::overlay::{self as wire, Action, HintKind, Page, Request};
use std::hash::{DefaultHasher, Hash, Hasher};
use std::sync::mpsc::{SyncSender, sync_channel};

struct Bridge {
    state: std::rc::Weak<RefCell<State>>,
    replies: SyncSender<Command>,
    // At most one invalidation between consecutive panel requests.
    subscriber: std::cell::Cell<Option<usize>>,
}
thread_local! {
    static BRIDGE: RefCell<Option<Bridge>> = const { RefCell::new(None) };
    static PLAYBACK_END: std::cell::Cell<Option<wire::PlaybackEnd>> = const {std::cell::Cell::new(None)};
}

pub(super) fn playback(end: Option<wire::PlaybackEnd>) {
    PLAYBACK_END.set(end);
    changed();
}

pub(super) fn changed() {
    BRIDGE.with_borrow(|slot| {
        if let Some(bridge) = slot
            && let Some(session) = bridge.subscriber.take()
        {
            let _ = bridge.replies.try_send(Command::OverlayChanged { session });
        }
    });
}

fn respond(tx: &SyncSender<Command>, page: Page) {
    let _ = tx.try_send(Command::OverlayPage {
        page: Box::new(page),
    });
}

pub(super) fn install(state: &Rc<RefCell<State>>) {
    let (replies, rx) = sync_channel::<Command>(3);
    BRIDGE.set(Some(Bridge {
        state: Rc::downgrade(state),
        replies,
        subscriber: Default::default(),
    }));
    std::thread::spawn(move || {
        while let Ok(command) = rx.recv() {
            if let Ok(Some(plugin)) = ipc::connect() {
                let _ = plugin.send(&command);
            }
        }
    });
}

pub(super) fn id(entry: &Entry) -> u64 {
    let mut hash = DefaultHasher::new();
    entry.match_id.hash(&mut hash);
    if entry.match_id.is_none() {
        entry.path().hash(&mut hash);
    }
    entry.game_len.hash(&mut hash);
    entry.meta.saved_unix.hash(&mut hash);
    hash.finish()
}

fn player(p: PlayerItem, grouped: bool) -> wire::Player {
    wire::Player {
        nick: p.nick.to_string(),
        grouped,
        extra: p.extra,
        trait_name: p.trait_name.to_string(),
        fighter: p.fighter.to_string(),
        score: p.score.to_string(),
        mine: p.mine,
        won: p.won,
        portrait: p.portrait,
        variation: p.variation,
    }
}

fn wire_row(ui: &MainWindow, outcome: i32, id: u64, m: MatchItem) -> wire::Row {
    let locale = ui.global::<crate::ui::Locale>();
    let day = if m.day == locale.get_today() {
        tr!("Сегодня", "Today")
    } else if m.day == locale.get_yesterday() {
        tr!("Вчера", "Yesterday")
    } else {
        m.day.as_str()
    };
    let grouped = !m.badge.is_empty();
    wire::Row {
        hill: m.hill,
        compact_date: format!("{day}\n{}", m.clock),
        playing: contains_key(&m.media, &ui.get_playing_key()),
        queued: contains_key(&m.media, &ui.get_pending_key()),
        description: describe(&m, outcome),
        quitality: m.quitality,
        hint: m.hint.to_string(),
        missing: m.missing.to_string(),
        id,
        badge: m.badge.to_string(),
        number: m.number as usize,
        running: m.running.to_string(),
        found: m.found,
        favorite: m.favorite,
        status: m.status.to_string(),
        restorable: m.restorable,
        date: m.date.to_string(),
        players: [player(m.p1, grouped), player(m.p2, grouped)],
        mode: m.mode.to_string(),
        arena: m.arena.to_string(),
        duration: m.duration.to_string(),
    }
}

pub(super) fn page(ui: &MainWindow, st: &State, req: &Request) -> Page {
    let q = &req.query;
    let settings = &st.settings;
    let (account_avatar, account_label) = profile::account_header();
    let mut page = Page {
        grouped: !settings.flat_history,
        mine_left: settings.mine_left,
        account_avatar,
        account_label,
        session: req.session,
        serial: req.serial,
        english: mkx_locale::english(),
        reduce_motion: settings.reduce_motion,
        home_light: ui.get_home_light(),
        playback_end: if ui.get_watching() {
            None
        } else {
            PLAYBACK_END.get()
        },
        recording: if ui.get_record_all() {
            1
        } else if ui.get_record_online() {
            2
        } else {
            0
        },
        hud_enabled: true,
        speed: settings.speed_keys,
        pause: settings.pause_keys,
        hud: settings.hud_keys,
        overlay: settings.overlay,
        waiting: ui.get_watching(),
        manual_return: ui.get_watch_phase() == crate::ui::WatchPhase::OnlineMenu,
        ..Default::default()
    };
    if req.expects_profile() {
        let mut filtered = None;
        if q.preview_home || q.preview_sets || q.duel.is_some() {
            page.rows = if q.preview_home {
                profile::latest(ui, st)
            } else {
                profile::preview(
                    st,
                    q.preview_sets,
                    q.duel.as_ref(),
                    &q.player,
                    &mut filtered,
                )
            }
            .into_iter()
            .map(|(key, item)| wire_row(ui, 0, key, item))
            .collect();
            page.total = page.rows.len();
        }
        page.profile = Some(Box::new(profile::page(
            q.roster,
            &q.player,
            q.duel.as_ref(),
        )));
        if q.preview_sets && q.hints == HintKind::Players {
            page.hints = series::scope_hints(
                st,
                &profile::viewer(ui),
                None,
                false,
                &q.player,
                "",
                q.hint_offset..q.hint_offset + wire::HINTS + 1,
            );
            page.more_hints = page.hints.len() > wire::HINTS;
            page.hints.truncate(wire::HINTS);
        }
        if let Some(record) = filtered
            && let Some(p) = page.profile.as_mut()
        {
            p.trend.sets = profile::set_metrics(record);
        }
        return page;
    }
    let entries = st.entries.borrow();
    let segment = if let Some((generation, k)) = q.segment {
        page.grouped = k == mkx_ipc::profile::SETS;
        let Some(trend) = profile::segment(generation, k) else {
            page.error = tr!(
                "Статистика обновилась. Откройте показатель заново.",
                "Statistics changed. Reopen this metric."
            )
            .into();
            return page;
        };
        Some((trend, k, generation))
    } else {
        None
    };
    let viewer = segment.as_ref().map_or_else(
        || profile::viewer(ui),
        |(t, _, _)| t.owner.get().to_string().into(),
    );
    if let Some(key) = q.recent {
        page.grouped = false;
        if profile::has_recent(key)
            && let Some(e) = entries.iter().find(|e| e.match_id == Some(key))
        {
            page.total = 1;
            page.rows.push(wire_row(ui, 0, id(e), row(e, &viewer)));
        } else {
            page.error = tr!(
                "Матч пока не найден. Обновите историю матчей.",
                "Match unavailable. Refresh Match History."
            )
            .into();
        }
        return page;
    }
    let Some(search) = &st.search else {
        if !entries.is_empty() {
            page.error = tr!(
                "Поиск недоступен. Обновите список в лаунчере.",
                "Search unavailable. Refresh the list in the launcher."
            )
            .into();
        }
        return page;
    };
    if q.hints != HintKind::None && q.group.is_none() {
        let fighter = q.hints == HintKind::Fighters;
        let text = if fighter { &q.fighter } else { &q.player };
        page.hints = history_hints(search, fighter, text, q.hint_offset, wire::HINTS + 1);
        page.more_hints = page.hints.len() > wire::HINTS;
        page.hints.truncate(wire::HINTS);
    }
    let filters = Filters {
        player: &q.player,
        fighter: &q.fighter,
        fighter_key: &q.fighter_key,
        from: &q.from,
        until: &q.until,
        favorites: q.favorites,
        recorded: q.recorded,
        viewer: viewer.as_str(),
        kind: q.kind,
        outcome: q.outcome,
        perspective: q.perspective,
    };
    let selection = if matches!(q.segment, Some((_, mkx_ipc::profile::SETS))) {
        search.select_opponent(&filters)
    } else {
        search.select(&filters)
    };
    let mut selected = match selection {
        Ok(v) => v,
        Err(e) => {
            page.error = e.into();
            return page;
        }
    };
    let mut cached = st.overlay_sets.borrow_mut();
    let mut sets = st.sets.as_ref();
    if let Some((trend, mkx_ipc::profile::SETS, generation)) = &segment {
        // Paging and filtering must not rebuild every set on the UI thread.
        let generation = *generation;
        if cached.as_ref().is_some_and(|(g, _)| *g != generation) {
            *cached = None;
        }
        sets = &cached
            .get_or_insert_with(|| (generation, trend.project_sets(&entries)))
            .1;
        selected.retain(|&i| sets.get(i).is_some());
    } else if let Some((trend, k, _)) = &segment {
        selected.retain(|&i| {
            entries[i]
                .match_id
                .is_some_and(|id| trend.includes_pair(id, *k, q.against, q.picks))
        });
    }
    page.summary = profile::history_score(
        segment.as_ref().map(|(t, ..)| t.as_ref()),
        selected.iter().filter_map(|&i| entries[i].match_id),
    );
    if q.oldest_first {
        selected.reverse();
    }
    let results = sets.project(selected, filters.active(), page.grouped);
    if q.segment.is_some() {
        page.breakdown = if page.grouped {
            series::counts(&results)
        } else {
            tr!(format, "Матчей: {}", "Matches: {}", results.count)
        };
    }
    page.matches_found = results.count;
    let key = |i: usize| id(&entries[i]);
    let first = |i: usize| {
        if page.grouped {
            sets.get(i).map_or(i, |g| g.games[0])
        } else {
            i
        }
    };
    let anchor = q
        .anchor
        .and_then(|a| entries.iter().position(|e| id(e) == a));
    let offset = |total: usize, focus: Option<usize>| {
        focus.map_or_else(
            || q.page_offset(total),
            |n| n.saturating_sub(4).min(total.saturating_sub(wire::PAGE)),
        )
    };
    if page.grouped
        && let Some(group) = q.group
        && let Some(j) = anchor
            .filter(|&i| key(i) == group)
            .or_else(|| entries.iter().position(|e| id(e) == group))
        && let Some(g) = sets.get(j)
        && results.found(sets, j) > 0
    {
        if q.hints != HintKind::None && g.hill.is_some() {
            let fighter = q.hints == HintKind::Fighters;
            let (text, other) = if fighter {
                (&q.hill_fighter, &q.hill_player)
            } else {
                (&q.hill_player, &q.hill_fighter)
            };
            page.hints = series::scope_hints(
                st,
                &viewer,
                Some(g),
                fighter,
                text,
                other,
                q.hint_offset..q.hint_offset + wire::HINTS + 1,
            );
            page.more_hints = page.hints.len() > wire::HINTS;
            page.hints.truncate(wire::HINTS);
        }
        let selection = g
            .hill
            .as_ref()
            .and_then(|h| series::scope(st, &h.owner.to_string(), &q.hill_player, &q.hill_fighter));
        let items: Vec<_> = g
            .games
            .iter()
            .enumerate()
            .filter(|&(_, &i)| {
                (q.all || results.hit(i)) && selection.as_ref().is_none_or(|ids| ids.contains(&i))
            })
            .collect();
        let hill = g.hill.as_ref().map(|h| wire::HillDetail {
            score: series::hill_score(&entries, h.owner, items.iter().map(|(_, i)| **i)),
        });
        page.total = items.len();
        page.anchor = anchor.and_then(|i| items.iter().position(|&(_, &k)| k == i));
        page.offset = offset(page.total, page.anchor);
        let (header, reversed) = series::orient(
            series::summary(&entries, sets, &results, g, &viewer),
            settings.mine_left,
        );
        let mut fighters = g.fighters.each_ref();
        if reversed {
            fighters.swap(0, 1);
        }
        page.detail = Some(wire::Detail {
            hill,
            header: wire_row(ui, q.outcome, key(g.games[0]), header),
            fighters: fighters.map(|stats| {
                stats
                    .iter()
                    .map(|f| wire::Standing {
                        portrait: art::slot(f.script),
                        name: series::fighter(f),
                        wins: f.wins,
                        played: f.played,
                    })
                    .collect()
            }),
        });
        page.rows = items
            .into_iter()
            .skip(page.offset)
            .take(wire::PAGE)
            .map(|(n, &i)| {
                let mut item = row(&entries[i], &viewer);
                item.number = (n + 1) as i32;
                item.found = results.filtered
                    && (g.hill.is_none() || results.found(sets, j) < g.games.len())
                    && results.hit(i);
                item.running = series::running(g, n, &item, reversed);
                wire_row(
                    ui,
                    q.outcome,
                    key(i),
                    series::orient(item, settings.mine_left).0,
                )
            })
            .collect();
    } else {
        page.total = results.rows.len();
        page.anchor = anchor.and_then(|i| results.rows.iter().position(|&j| first(j) == first(i)));
        page.offset = offset(page.total, page.anchor);
        page.rows = results
            .rows
            .iter()
            .skip(page.offset)
            .take(wire::PAGE)
            .map(|&i| {
                wire_row(
                    ui,
                    q.outcome,
                    key(first(i)),
                    series::orient(
                        if !page.grouped {
                            row(&entries[i], &viewer)
                        } else {
                            series::display(&entries, sets, &results, i, &viewer)
                        },
                        settings.mine_left,
                    )
                    .0,
                )
            })
            .collect();
    }
    page
}

// Resolve again after async file edits: the watcher may have replaced
// the entire snapshot while an operation was in flight.
fn edited_index(st: &State, dir: &Path, key: u64) -> Option<usize> {
    if st.settings.archive_dir() != dir {
        return None;
    }
    st.entries.borrow().iter().position(|e| id(e) == key)
}

fn publish_edit(ui: &MainWindow, st: &mut State) {
    // An action in the overlay should not drop a selection in the window.
    let index = refilter(ui, st);
    ui.set_selected(index);
}

pub(super) fn handle(ui: MainWindow, req: Request) {
    if !req.valid() || !ui.get_plugin_active() || !ui.get_session_owner() {
        return;
    }
    let Some((state, tx)) = BRIDGE.with_borrow(|slot| {
        let bridge = slot.as_ref()?;
        bridge.subscriber.set(Some(req.session));
        Some((bridge.state.upgrade()?, bridge.replies.clone()))
    }) else {
        return;
    };
    let mut error = String::new();
    let busy = ui.get_switching() || ui.get_mod_dialog();
    match req.action {
        Action::Browse => {}
        Action::Period {
            generation,
            preset,
            ref from,
            ref until,
        } => {
            if !busy {
                profile::period(&ui, generation, preset, from.clone(), until.clone());
            }
        }
        Action::Profile { generation, step } => {
            profile::refresh_if_used(&ui);
            if !busy {
                profile::change(&ui, generation, step);
            }
        }
        Action::Cancel { .. } => ui.invoke_cancel_watch(),
        _ if busy => error = tr!("Лаунчер занят", "Launcher busy").into(),
        Action::MineLeft(on) => ui.invoke_change_side(on),
        Action::Group(on) => ui.invoke_group_sets(on),
        Action::Smooth(on) => ui.invoke_set_smooth(on),
        Action::Recording(n) => ui.invoke_set_recording(n.into()),
        Action::Shortcut(n) => ui.invoke_configure_overlay(true, n.into()),
        Action::Bind { hud, action, key } => ui.invoke_bind_key(hud, action, key.into()),
        Action::Restore(key) => {
            let st = state.borrow();
            if !ui.get_edit_busy()
                && let Some(entry) = st.entries.borrow().iter().find(|e| id(e) == key)
                && let mkx_archive::Recording::Trash(ticket) = &entry.recording
            {
                let dir = st.settings.archive_dir();
                restore_record(&ui, dir.clone(), ticket.clone(), move |ui, path| {
                    let Some(state) = BRIDGE.with_borrow(|slot| slot.as_ref()?.state.upgrade())
                    else {
                        return;
                    };
                    let mut st = state.borrow_mut();
                    let index = edited_index(&st, &dir, key);
                    let ok = path.is_some() && index.is_some();
                    if let Some(path) = path
                        && let Some(i) = index
                        && let Some(search) = &st.search
                        && search.set_recorded(i, true).unwrap_or(false)
                    {
                        st.entries.borrow_mut()[i].recording =
                            mkx_archive::Recording::Available(path);
                        publish_edit(&ui, &mut st);
                    }
                    let mut result = page(&ui, &st, &req);
                    if !ok {
                        result.error = restore_error().into()
                    }
                    respond(&tx, result);
                });
                return;
            }
            error = tr!("Запись больше недоступна", "Recording no longer available").into();
        }
        Action::Favorite { id: key, .. } | Action::Watch(key) => {
            let path = state
                .borrow()
                .entries
                .borrow()
                .iter()
                .find(|e| id(e) == key)
                .and_then(|e| Some((e.path()?.to_owned(), e.duplicates.clone())));
            if let Some((path, copies)) = path {
                if let Action::Favorite { value, .. } = req.action {
                    let dir = state.borrow().settings.archive_dir();
                    let weak = ui.as_weak();
                    std::thread::spawn(move || {
                        let saved =
                            mkx_archive::Editor::set_row_favorite(&dir, &path, &copies, value)
                                .is_ok();
                        let _ = weak.upgrade_in_event_loop(move |ui| {
                            ui.invoke_refresh_archive();
                            let Some(state) =
                                BRIDGE.with_borrow(|slot| slot.as_ref()?.state.upgrade())
                            else {
                                return;
                            };
                            let mut st = state.borrow_mut();
                            let index = edited_index(&st, &dir, key);
                            if saved
                                && let Some(i) = index
                                && let Some(search) = &st.search
                                && search.set_favorite(i, value).unwrap_or(false)
                            {
                                st.entries.borrow_mut()[i].meta.favorite = value;
                                publish_edit(&ui, &mut st);
                            }
                            let mut result = page(&ui, &st, &req);
                            if !saved {
                                result.error = tr!(
                                    "Не удалось изменить избранное",
                                    "Could not update favorite"
                                )
                                .into();
                            }
                            respond(&tx, result);
                        });
                    });
                    return;
                } else if let Some(reason) = playback::queue(&ui, path, Some(req.serial)) {
                    error = reason.into();
                }
            } else {
                error = tr!("Запись больше недоступна", "Recording no longer available").into();
            }
        }
    }
    let mut result = page(&ui, &state.borrow(), &req);
    if !error.is_empty() {
        result.error = error;
    }
    respond(&tx, result);
}

#[cfg(test)]
#[test]
fn file_edit_reply_does_not_cross_libraries_even_with_the_same_row_id() {
    let mut st = State::default();
    let dir = PathBuf::from("first");
    st.settings.archive_dir = Some(dir.clone());
    let row = Entry {
        match_id: Some(2),
        recording: mkx_archive::Recording::NotSaved,
        origin: mkx_archive::MatchOrigin::Observed,
        hill_side: None,
        meta: Default::default(),
        match_data: None,
        aliases: vec![],
        duplicates: vec![],
        game_len: 4,
    };
    let key = id(&row);
    st.entries.borrow_mut().push(row);
    assert_eq!(edited_index(&st, &dir, key), Some(0));
    st.settings.archive_dir = Some(PathBuf::from("second"));
    assert_eq!(edited_index(&st, &dir, key), None);
}

#[test]
fn one_change_notification_per_outstanding_panel_subscription() {
    let (replies, rx) = sync_channel(3);
    BRIDGE.set(Some(Bridge {
        state: Default::default(),
        replies,
        subscriber: std::cell::Cell::new(Some(15)),
    }));
    changed();
    changed();
    assert!(matches!(
        rx.try_recv(),
        Ok(Command::OverlayChanged { session: 15 })
    ));
    assert!(rx.try_recv().is_err());
    BRIDGE.set(None);
}

struct Floating {
    pid: u32,
    visible: bool,
    minimized: bool,
    section: Section,
}
thread_local! {
    static FLOATING:RefCell<Option<Floating>>=const{RefCell::new(None)};
}

pub(super) fn dismiss(ui: &MainWindow, focus: bool) {
    use slint::winit_030::winit::window::WindowLevel;
    let Some(previous) = FLOATING.take() else {
        return;
    };
    ui.window()
        .with_winit_window(|w| w.set_window_level(WindowLevel::Normal));
    ui.set_section(previous.section);
    if focus && win::game_pid() == Some(previous.pid) {
        mkx_game::window::focus_game(previous.pid);
    }
    if !previous.visible {
        let _ = ui.hide();
    } else if previous.minimized {
        ui.window().set_minimized(true);
    }
    log!("overlay window closed");
}

pub(super) fn floating(ui: &MainWindow, pid: u32, open: bool) {
    use slint::winit_030::winit::window::WindowLevel;
    if !open {
        dismiss(ui, false);
        return;
    }
    if !ui.get_session_owner()
        || !ui.get_plugin_active()
        || ui.get_mod_dialog()
        || ui.get_switching()
        || win::game_pid() != Some(pid)
        || FLOATING.with_borrow(Option::is_some)
    {
        return;
    }
    // SAFETY: reject delayed requests if the player already switched applications.
    unsafe {
        use windows_sys::Win32::UI::WindowsAndMessaging::{
            GetForegroundWindow, GetWindowThreadProcessId,
        };
        let mut foreground = 0;
        GetWindowThreadProcessId(GetForegroundWindow(), &mut foreground);
        if foreground != pid {
            return;
        }
    }
    FLOATING.set(Some(Floating {
        pid,
        visible: ui.window().is_visible(),
        minimized: ui.window().is_minimized(),
        section: ui.get_section(),
    }));
    ui.set_section(Section::Archive);
    if ui.show().is_err() {
        dismiss(ui, false);
        return;
    }
    ui.window().set_minimized(false);
    ui.window().with_winit_window(|w| {
        w.set_window_level(WindowLevel::AlwaysOnTop);
        w.focus_window();
    });
    log!("overlay window open");
}

pub(super) fn window_event(ui: &MainWindow, event: &WindowEvent) -> bool {
    use slint::winit_030::winit::{
        event::ElementState,
        keyboard::{Key, ModifiersState, NamedKey},
    };
    thread_local! {static MODS:std::cell::Cell<ModifiersState>=const{std::cell::Cell::new(ModifiersState::empty())};}
    if let WindowEvent::ModifiersChanged(m) = event {
        MODS.set(m.state());
    }
    if let WindowEvent::KeyboardInput { event: key, .. } = event
        && key.state == ElementState::Pressed
        && !key.repeat
        && key.logical_key == Key::Named(NamedKey::Escape)
        && ui.invoke_cancel_dialog()
    {
        return true;
    }
    if !FLOATING.with_borrow(Option::is_some) {
        return false;
    }
    match event {
        WindowEvent::Focused(false) => dismiss(ui, false),
        WindowEvent::CloseRequested => {
            dismiss(ui, true);
            return true;
        }
        WindowEvent::KeyboardInput { event: key, .. }
            if key.state == ElementState::Pressed && !key.repeat =>
        {
            let close = key.logical_key == Key::Named(NamedKey::Escape)
                || MODS.get() == ModifiersState::CONTROL
                    && matches!(&key.logical_key,Key::Character(digit) if digit.as_str()==ui.get_overlay_digit().to_string());
            if close {
                dismiss(ui, true);
                return true;
            }
        }
        _ => {}
    }
    false
}
