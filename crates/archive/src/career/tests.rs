use super::*;
use mkx_record::{
    career::{Split, Totals},
    history::GameProfile,
};
use std::cell::Cell;

fn account(n: u64) -> SteamId {
    SteamId::try_from(0x0110_0001_0000_0000 + n).unwrap()
}
fn add(dir: &Path, id: SteamId) {
    crate::profiles::confirm(dir, &GameProfile { id, name: None }, 1, || true).unwrap();
}
fn sample(wins: u32) -> Career {
    let totals = Split {
        online: Totals { wins, losses: 1 },
        offline: Totals::default(),
    };
    Career {
        totals,
        fighters: [("CJ".into(), totals)].into_iter().collect(),
    }
}
const EARLY: &str = "MK10PSET_2025-12-31_23.save";
const LATE: &str = "MK10PSET_2026-01-01_00.save";

#[test]
fn discovery_checks_calendar_account_and_path() {
    for s in [
        "MK10PSET_0000-01-01_00.save",
        "MK10PSET_2026-02-29_09.save",
        "MK10PSET_2024-02-29_24.save",
        "MK10PSET_2024-02-29_05.save.CORRUPTED",
        "MK10PSET_2024-02-29_05.save.backup",
        "MK10PSET_2024-02-29_👍.save",
    ] {
        assert!(!slot(s), "{s}");
    }
    assert!(slot("MK10PSET_2024-02-29_05.save"));
    let root = tempfile::tempdir().unwrap();
    let dir = root.path().join("userdata/5/307780/remote/user");
    fs::create_dir_all(&dir).unwrap();
    for file in [LATE, EARLY, "CORRUPTED.save", "RecentRecording5"] {
        fs::write(dir.join(file), [0; 16]).unwrap();
    }
    let p = account(5);
    assert_eq!(
        candidates(root.path(), p).unwrap(),
        [dir.join(LATE), dir.join(EARLY)]
    );
    assert!(candidates(root.path(), account(6)).is_err());
    let file = dir.join(LATE);
    fs::File::create(&file)
        .unwrap()
        .set_len(MAX_BYTES as u64 + 1)
        .unwrap();
    assert!(read_slot(&file).is_err());
    assert_eq!(
        refresh(root.path(), root.path(), p, || true).unwrap(),
        Refresh::Unavailable
    );
    assert!(!root.path().join("archive.db").exists());
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(
            dir.parent().unwrap().parent().unwrap().parent().unwrap(),
            root.path().join("userdata/6"),
        )
        .unwrap();
        assert!(candidates(root.path(), account(6)).is_err());
        let target = dir.join("MK10PSET_2026-01-02_00.save");
        std::os::unix::fs::symlink(dir.join(EARLY), &target).unwrap();
        assert!(read_slot(&target).is_err());
        assert_eq!(candidates(root.path(), p).unwrap().len(), 2);
    }
}

#[test]
fn a_newer_snapshot_survives_bad_slots_and_stale_answers() {
    let root = tempfile::tempdir().unwrap();
    let home = root.path();
    let a = account(1);
    let b = account(2);
    add(home, a);
    assert!(cached(home, a).unwrap().is_none());
    assert_eq!(
        publish(home, b, LATE, 1, &sample(8), || true).unwrap(),
        Refresh::Unchanged
    );
    assert!(cached(home, b).unwrap().is_none());
    assert_eq!(crate::profiles::list(home).unwrap().len(), 1);
    add(home, b);
    let save = |name, t, w| publish(home, a, name, t, &sample(w), || true).unwrap();
    assert_eq!(save(LATE, 10, 5), Refresh::Updated);
    assert_eq!(save(EARLY, 12, 17), Refresh::Unchanged);
    assert_eq!(save(LATE, 9, 6), Refresh::Unchanged);
    assert_eq!(save(LATE, 13, 5), Refresh::Unchanged);
    let calls = Cell::new(0);
    assert_eq!(
        publish(home, a, LATE, 14, &sample(7), || {
            calls.set(calls.get() + 1);
            calls.get() == 1
        })
        .unwrap(),
        Refresh::Superseded
    );
    assert_eq!(
        refresh(home, home, a, || true).unwrap(),
        Refresh::Unavailable
    );
    let s = cached(home, a).unwrap().unwrap();
    assert_eq!((s.updated, s.career.clone()), (10, sample(5)));
    assert_eq!(save(LATE, 15, 7), Refresh::Updated);
    assert!(cached(home, b).unwrap().is_none());
    assert_eq!(cached(home, a).unwrap().unwrap().career, sample(7));
    let history = crate::statistics::History::load(home, a, &jiff::tz::TimeZone::system()).unwrap();
    assert_eq!(
        history.profile_roster(Some(&s)).avatar().unwrap().fighter,
        "cagejr"
    );
    let other = crate::statistics::History::load(home, b, &jiff::tz::TimeZone::system()).unwrap();
    assert!(other.profile_roster(Some(&s)).avatar().is_none());
    assert_eq!(
        crate::statistics::Record::from(s.career.totals.online).win_rate(),
        Some(833)
    );
}

#[test]
#[ignore = "requires an isolated copy of a Steam folder with two test accounts"]
fn local_copies() {
    let root = PathBuf::from(std::env::var_os("MKX_TEST_CAREER").unwrap());
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path();
    for n in [100, 101] {
        let id = account(n);
        add(home, id);
        let files = candidates(&root, id).unwrap();
        assert!(!files.is_empty());
        let expected = read_slot(&files[0]).unwrap().unwrap();
        for path in &files {
            assert!(read_slot(path).unwrap().is_some());
        }
        assert_eq!(refresh(home, &root, id, || true).unwrap(), Refresh::Updated);
        assert_eq!(cached(home, id).unwrap().unwrap().career, expected);
        assert_eq!(
            refresh(home, &root, id, || true).unwrap(),
            Refresh::Unchanged
        );
        let isolated = tempfile::tempdir().unwrap();
        let dir = isolated
            .path()
            .join(format!("userdata/{n}/307780/remote/user"));
        fs::create_dir_all(&dir).unwrap();
        fs::copy(&files[0], dir.join(EARLY)).unwrap();
        fs::write(dir.join(LATE), b"bad").unwrap();
        add(isolated.path(), id);
        assert_eq!(
            refresh(isolated.path(), isolated.path(), id, || true).unwrap(),
            Refresh::Updated
        );
        assert_eq!(
            cached(isolated.path(), id).unwrap().unwrap().career,
            expected
        );
        fs::write(dir.join(EARLY), b"broken").unwrap();
        assert_eq!(
            refresh(isolated.path(), isolated.path(), id, || true).unwrap(),
            Refresh::Unavailable
        );
        assert_eq!(
            cached(isolated.path(), id).unwrap().unwrap().career,
            expected
        );
    }
}

fn standings(
    owner: SteamId,
    modes: &[mkx_record::career::boards::Board],
    rank: i32,
) -> mkx_record::career::boards::Readings {
    let mut batch = mkx_record::career::boards::Readings::new(owner);
    for mode in modes {
        assert!(batch.accept(
            *mode,
            owner.get(),
            rank,
            &[0, 5, 3, 0, 0, 0, 2, 0, 8, 0, 0, 0, 0, 0]
        ));
    }
    batch
}

#[test]
fn boards_retain_independent_times_and_never_change_save_or_another_account() {
    use mkx_record::career::boards::Board;
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path();
    let (a, b) = (account(1), account(2));
    add(home, a);
    assert!(boards::cached(home, a).unwrap().is_empty());
    let all = standings(a, &Board::ALL, 900);
    let other = standings(b, &Board::ALL, 404);
    assert_eq!(
        boards::publish(home, b, &other, 10, || true).unwrap(),
        Refresh::Unchanged
    );
    assert_eq!(crate::profiles::list(home).unwrap().len(), 1);
    add(home, b);
    assert_eq!(
        publish(home, a, LATE, 8, &sample(2), || true).unwrap(),
        Refresh::Updated
    );
    assert_eq!(
        boards::publish(home, a, &all, 10, || true).unwrap(),
        Refresh::Updated
    );
    assert_eq!(
        boards::publish(home, b, &other, 11, || true).unwrap(),
        Refresh::Updated
    );
    assert_eq!(
        boards::publish(home, b, &all, 12, || true).unwrap(),
        Refresh::Superseded
    );
    let changed = [Board::Ranked1v1, Board::KOTH];
    let update = standings(a, &changed, 89);
    assert_eq!(
        boards::publish(home, a, &update, 12, || true).unwrap(),
        Refresh::Updated
    );
    assert_eq!(
        boards::publish(home, a, &all, 9, || true).unwrap(),
        Refresh::Unchanged
    );
    assert_eq!(
        boards::publish(home, a, &standings(a, &[], 1), 13, || true).unwrap(),
        Refresh::Unavailable
    );
    let calls = Cell::new(0);
    assert_eq!(
        boards::publish(home, a, &all, 14, || {
            calls.set(calls.get() + 1);
            calls.get() == 1
        })
        .unwrap(),
        Refresh::Superseded
    );
    let rows = boards::cached(home, a).unwrap();
    assert_eq!(rows.len(), 7);
    for board in Board::ALL {
        let row = rows[&board];
        assert_eq!(row.owner, a);
        let expected = if changed.contains(&board) {
            (12, 89)
        } else {
            (10, 900)
        };
        assert_eq!((row.updated, row.standing.global_rank), expected);
        assert_eq!(
            crate::statistics::Record::from(row.standing.totals).win_rate(),
            Some(625)
        );
    }
    let second = boards::cached(home, b).unwrap();
    assert_eq!(second.len(), Board::ALL.len());
    assert!(
        second
            .values()
            .all(|s| s.owner == b && s.standing.global_rank == 404)
    );
    assert_eq!(cached(home, a).unwrap().unwrap().career, sample(2));
    assert!(cached(home, b).unwrap().is_none());
}

#[test]
fn malformed_cached_mode_does_not_hide_other_modes() {
    use mkx_record::career::boards::Board;
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path();
    let a = account(4);
    add(home, a);
    boards::publish(home, a, &standings(a, &Board::ALL, 110), 1, || true).unwrap();
    index::write(home, |db| {
        db.execute_batch(
            "UPDATE career_snapshots SET payload=x'01' WHERE source='KOTH';
             UPDATE career_snapshots SET payload=zeroblob(600) WHERE source='Survivor';
             UPDATE career_snapshots SET source='Unknown' WHERE source='PlayerTeam';
             UPDATE career_snapshots
                SET payload=CAST(replace(CAST(payload AS TEXT),'110','-10') AS BLOB)
                WHERE source='RankedTeam';",
        )?;
        Ok(())
    })
    .unwrap();
    let rows = boards::cached(home, a).unwrap();
    assert_eq!(
        rows.keys().copied().collect::<Vec<_>>(),
        [Board::Ranked1v1, Board::Player1v1, Board::CompetitiveLadder]
    );
}
