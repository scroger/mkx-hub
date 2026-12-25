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
