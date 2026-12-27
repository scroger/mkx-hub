//! Isolated UI-thread workload. The synthetic rows never reach disk or Steam.
//! Run this ignored test alone: Slint owns the platform on its first thread.
use super::*;
use slint::Model;
use std::hint::black_box;
use std::time::Instant;

#[allow(clippy::print_stderr)]
fn time(label: &str, count: usize, mut run: impl FnMut(usize)) {
    run(0);
    let mut samples = Vec::with_capacity(count);
    for i in 1..=count {
        let start = Instant::now();
        run(i);
        samples.push(start.elapsed().as_micros());
    }
    samples.sort_unstable();
    eprintln!(
        "{label}: n={count} median={}us p95={}us",
        samples[count / 2],
        samples[count * 95 / 100]
    );
}

#[allow(clippy::print_stderr)]
fn memory(label: &str) {
    use windows_sys::Win32::System::ProcessStatus::{
        K32GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS,
    };
    use windows_sys::Win32::System::Threading::GetCurrentProcess;
    let mut usage = PROCESS_MEMORY_COUNTERS::default();
    // SAFETY: this test process only, with the size of the destination structure.
    let ok = unsafe {
        K32GetProcessMemoryInfo(
            GetCurrentProcess(),
            &mut usage,
            size_of::<PROCESS_MEMORY_COUNTERS>() as u32,
        )
    };
    assert_ne!(ok, 0);
    eprintln!(
        "{label}: private={}KiB working={}KiB peak={}KiB",
        usage.PagefileUsage / 1024,
        usage.WorkingSetSize / 1024,
        usage.PeakWorkingSetSize / 1024
    );
}

#[test]
#[ignore = "50,000 synthetic matches; run alone in a release build"]
fn large_history_with_overlay() {
    const GROUPS: usize = 10_000;
    const GAMES: usize = 5;
    let ui = MainWindow::new().unwrap();
    let sample = history(1..=1).entries.borrow_mut().pop().unwrap();
    let entries = (0..GROUPS * GAMES)
        .rev()
        .map(|n| {
            let mut e = sample.clone();
            let other = (n / GAMES) % 1000;
            e.match_id = Some(n as i64 + 1);
            e.meta.saved_unix = 1_600_000_000 + (n / GAMES) as i64 * 3600 + (n % GAMES) as i64 * 80;
            e.meta.players[1].steam_id = Some(mkx_ui::viewer_id(200 + other as u32));
            e.meta.players[1].name = Some(format!("Opponent {other:03}"));
            e.meta.favorite = n.is_multiple_of(GAMES);
            e
        })
        .collect::<Vec<_>>();
    let mut state = State {
        sets: Rc::new(mkx_archive::sets::Sets::build(&entries)),
        search: Some(SearchIndex::build(&entries).unwrap()),
        entries: Rc::new(RefCell::new(entries)),
        ..Default::default()
    };
    ui.set_viewer(mkx_ui::viewer_id(1).into());
    memory("index");
    time("desktop", 7, |_| {
        refresh_rows(&ui, &mut state);
        let rows = ui.get_rows();
        assert_eq!(rows.row_count(), GROUPS);
        for i in 0..10 {
            black_box(rows.row_data(i).unwrap());
        }
    });
    let stable = ui.get_rows();
    memory("desktop");
    let mut req = mkx_ipc::overlay::Request {
        session: 1,
        serial: 1,
        ..Default::default()
    };
    time("browse", 41, |i| {
        req.query.offset = (i * 173) % GROUPS;
        let p = overlay::page(&ui, &state, &req);
        assert!(p.matches(&req));
        assert_eq!((p.total, p.matches_found), (GROUPS, GROUPS * GAMES));
        black_box(p);
    });
    let last = overlay::id(state.entries.borrow().last().unwrap());
    req.query.group = Some(last);
    time("open last set", 41, |_| {
        let p = overlay::page(&ui, &state, &req);
        assert!(p.matches(&req) && p.detail.is_some());
        assert_eq!(p.total, GAMES);
        black_box(p);
    });
    req.query.group = None;
    req.query.offset = 0;
    time("new opponent", 41, |i| {
        req.query.player = format!("Opponent {i:03}");
        let p = overlay::page(&ui, &state, &req);
        assert_eq!((p.total, p.matches_found), (10, 50));
        black_box(p);
    });
    req.query.player = "Opponent 0".into();
    time("filtered page", 41, |i| {
        req.query.offset = (i * 17) % 900;
        let p = overlay::page(&ui, &state, &req);
        assert_eq!((p.total, p.matches_found), (1000, 5000));
        assert!(p.matches(&req));
        black_box(p);
    });
    assert_eq!(stable.row_count(), GROUPS);
    assert_eq!(ui.get_rows().row_count(), GROUPS);
    assert!(ui.get_player_filter().is_empty());
    memory("overlay");
}

#[test]
fn hill_uses_the_same_session_and_selection_in_both_shells() {
    let _window = install_test_window();
    let ui = MainWindow::new().unwrap();
    ui.set_viewer(mkx_ui::viewer_id(1).into());
    let mut st = history(1..=125);
    let mut rounds = mkx_record::match_data::LiveRounds::default();
    rounds.observe(1, 1, [1, 0], false);
    rounds.observe(2, 1, [2, 0], true);
    let data = rounds
        .finish(Some(true), Some(mkx_archive::sets::KOTH))
        .unwrap();
    for (n, e) in st.entries.borrow_mut().iter_mut().enumerate() {
        e.match_data = Some(data.clone());
        e.hill_side = Some(u8::from(n % 2 == 0));
        if n % 4 == 0 {
            let id = 3 + (n / 4 % 4) as u32;
            e.meta.players[1].steam_id = Some(mkx_ui::viewer_id(id));
            e.meta.players[1].name = Some(format!("Opponent {id}"));
        } else {
            e.meta.players[1].name = Some("Rival A".into());
        }
        if n % 2 == 0 {
            e.meta.players.swap(0, 1)
        }
    }
    st.sets = Rc::new(mkx_archive::sets::Sets::build(&st.entries.borrow()));
    st.search = Some(SearchIndex::build(&st.entries.borrow()).unwrap());
    ui.set_match_kind(2);
    refresh_rows(&ui, &mut st);
    let rows = ui.get_rows();
    assert_eq!(rows.row_count(), 1);
    let head = rows.row_data(0).unwrap();
    assert!(head.hill && head.p1.mine && !head.p1.won && !head.p2.won);
    assert_eq!(head.p2.nick.as_str(), "Rival A");
    assert_eq!(head.total, 125);
    assert!(matches!(head.badge.as_str(), "ЦГ" | "KOTH"));
    assert!(matches!(
        head.missing.as_str(),
        "125 матчей" | "125 matches"
    ));
    let state = Rc::new(RefCell::new(st));
    series::install(&ui, &state, false);
    ui.invoke_open_set(0);
    assert_eq!(ui.get_set_len(), 125);
    assert_eq!(ui.get_set_items().row_count(), 9);
    ui.invoke_set_move(124);
    assert_eq!(ui.get_set_start(), 116);
    assert_eq!(ui.get_set_items().row_data(8).unwrap().number, 125);
    assert!(!ui.get_hill_filters());
    ui.set_hill_filters(true);
    ui.set_hill_player("Opponent 6".into());
    ui.invoke_hill_search();
    assert_eq!(ui.get_set_len(), 8);
    ui.set_hill_player("Rival A".into());
    ui.invoke_hill_search();
    ui.set_hill_filters(false);

    assert_eq!(ui.get_set_len(), 93);
    assert_eq!(ui.get_hill_score().played.as_str(), "93");
    ui.set_hill_fighter("no_such_character".into());
    ui.invoke_hill_search();
    assert_eq!(ui.get_set_len(), 0);
    ui.set_hill_player(Default::default());
    ui.set_hill_fighter(Default::default());
    ui.invoke_hill_search();
    assert_eq!(ui.get_set_len(), 125);
    let mut req = mkx_ipc::overlay::Request {
        session: 1,
        serial: 1,
        ..Default::default()
    };
    req.query.kind = 2;
    let page = overlay::page(&ui, &state.borrow(), &req);
    assert_eq!(page.total, 1);
    assert!(page.rows[0].hill);
    req.query.group = Some(page.rows[0].id);
    let full = overlay::page(&ui, &state.borrow(), &req);
    assert_eq!(full.total, 125);
    req.query.hill_player = "Rival A".into();
    req.query.all = true;
    let selected = overlay::page(&ui, &state.borrow(), &req);
    assert_eq!(selected.total, 93);
    let last = selected.detail.unwrap().hill.unwrap();
    assert_eq!(last.score.played, "93");

    ui.set_hill_player("Rival A".into());
    ui.invoke_hill_search();
    ui.invoke_set_move(13);
    let before = series::target(&state.borrow(), -2).unwrap();
    refresh_rows(&ui, &mut state.borrow_mut());
    assert_eq!(series::target(&state.borrow(), -2), Some(before));
    assert_eq!(ui.get_set_len(), 93);
    ui.set_viewer(mkx_ui::viewer_id(99).into());
    refresh_rows(&ui, &mut state.borrow_mut());
    assert!(!ui.get_set_open());
    assert_eq!(series::target(&state.borrow(), -2), None);
    assert_eq!(ui.get_rows().row_count(), 125);
    ui.set_viewer(mkx_ui::viewer_id(1).into());
    ui.set_set_open(false);
    ui.set_match_kind(3);
    refresh_rows(&ui, &mut state.borrow_mut());
    assert_eq!(ui.get_rows().row_count(), 0);
}

#[test]
fn mine_left_keeps_original_slots_and_follows_the_set_owner() {
    let _window = install_test_window();
    let ui = MainWindow::new().unwrap();
    ui.set_viewer(mkx_ui::viewer_id(1).into());
    let mut st = history(1..=3);
    for i in [0, 2] {
        st.entries.borrow_mut()[i].meta.players.swap(0, 1);
    }
    st.sets = Rc::new(mkx_archive::sets::Sets::build(&st.entries.borrow()));
    st.search = Some(SearchIndex::build(&st.entries.borrow()).unwrap());
    refresh_rows(&ui, &mut st);
    let st = Rc::new(RefCell::new(st));
    series::install(&ui, &st, false);
    ui.invoke_open_set(0);
    let original = ui.get_set_head();
    assert!(original.p2.mine);
    let original_stats = ui.get_right_stats().row_data(0).unwrap();
    ui.invoke_set_move(2);
    ui.invoke_change_side(true);
    assert_eq!(ui.get_set_at(), 2);
    let h = ui.get_set_head();
    assert!(h.p1.mine && h.p2.won);
    assert_eq!(h.p1.score.as_str(), "1");
    assert_eq!(h.p2.score.as_str(), "2");
    assert_eq!(
        ui.get_left_stats().row_data(0).unwrap().wins,
        original_stats.wins
    );
    let items = ui.get_set_items();
    assert!(items.iter().all(|m| m.p1.mine));
    assert_eq!(items.row_data(0).unwrap().running.as_str(), "0 : 1");
    assert_eq!(items.row_data(2).unwrap().running.as_str(), "1 : 2");
    assert_eq!(items.row_data(2).unwrap().p1.score.as_str(), "0");
    let mut req = mkx_ipc::overlay::Request {
        session: 1,
        serial: 1,
        ..Default::default()
    };
    let p = overlay::page(&ui, &st.borrow(), &req);
    assert!(p.mine_left && p.rows[0].players[0].mine);
    req.query.group = Some(p.rows[0].id);
    let p = overlay::page(&ui, &st.borrow(), &req);
    assert!(p.rows.iter().all(|m| m.players[0].mine));
    assert_eq!(p.rows[2].running, "1 : 2");
    assert_eq!(
        p.detail.unwrap().fighters[0][0].wins,
        original_stats.wins as usize
    );
    ui.set_set_open(false);
    ui.invoke_group_sets(false);
    assert!(ui.get_rows().iter().all(|m| m.p1.mine));
    ui.invoke_change_side(false);
    assert!(ui.get_rows().row_data(0).unwrap().p2.mine);
    assert_eq!(
        st.borrow().entries.borrow()[0].meta.players[0].steam_id,
        Some(mkx_ui::viewer_id(2))
    );
}

#[test]
fn refresh_keeps_the_match_but_never_retargets_a_closed_set() {
    let _window = install_test_window();
    let ui = MainWindow::new().unwrap();
    let owner = mkx_ui::viewer_id(1);
    ui.set_viewer(owner.clone().into());
    let state = Rc::new(RefCell::new(history(1..=5)));
    series::install(&ui, &state, false);
    state.borrow_mut().settings.mine_left = true;
    ui.set_mine_left(true);
    ui.set_favorites_only(true);
    refresh_rows(&ui, &mut state.borrow_mut());
    ui.invoke_open_set(0);
    assert_eq!(series::target(&state.borrow(), -2), Some(1));
    ui.set_set_layer(1);
    // A newer import changes indices. The open card must stay on match 4.
    {
        let next = history(1..=6);
        let mut st = state.borrow_mut();
        st.entries = next.entries;
        st.sets = next.sets;
        st.results = Default::default();
        st.search = next.search;
        refresh_rows(&ui, &mut st);
        assert_eq!(series::target(&st, -2), Some(2));
        assert_eq!(st.entries.borrow()[2].match_id, Some(4));
    }
    assert!(ui.get_set_open());
    assert_eq!(ui.get_set_layer(), 1);
    assert!(ui.get_set_head().p1.won);
    ui.set_viewer(mkx_ui::viewer_id(2).into());
    refresh_rows(&ui, &mut state.borrow_mut());
    assert!(ui.get_set_head().p1.mine && ui.get_set_head().p2.won);
    assert_eq!(series::target(&state.borrow(), -2), Some(2));
    {
        let mut st = state.borrow_mut();
        st.search.as_ref().unwrap().set_favorite(2, false).unwrap();
        st.entries.borrow_mut()[2].meta.favorite = false;
        refresh_rows(&ui, &mut st);
        assert!(!ui.get_set_open());
        assert_eq!(ui.get_set_layer(), 0);
        assert_eq!(series::target(&st, -2), None);
    }
    // A folder switch invalidates even an otherwise identical file and ID.
    ui.set_favorites_only(false);
    refresh_rows(&ui, &mut state.borrow_mut());
    ui.invoke_open_set(0);
    ui.set_set_layer(2);
    let mut st = state.borrow_mut();
    reset_library(&ui, &mut st);
    refresh_rows(&ui, &mut st);
    assert_eq!(ui.get_selected(), -1);
    assert_eq!(ui.get_set_items().row_count(), 0);
    assert!(!ui.get_set_open());
    assert_eq!(ui.get_set_layer(), 0);
    assert_eq!(series::target(&st, -2), None);
}
