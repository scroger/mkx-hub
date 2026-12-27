use super::*;
use Outcome::*;
use mkx_record::{
    Mkxr,
    history::{MatchKey, Observation},
    match_data::LiveRounds,
};

fn user(i: u64) -> SteamId {
    SteamId::try_from(0x0110_0001_0000_0000 + i).unwrap()
}
fn pick(i: usize, v: usize) -> Pick {
    Pick {
        fighter: names::ROSTER[i].script,
        variation: Some(v),
    }
}
fn event(i: i64, swap: bool) -> Observation {
    let mut meta = Mkxr::from_bytes(include_bytes!("../../../record/testdata/v1.0-result.mkxr"))
        .unwrap()
        .meta;
    meta.saved_unix = 1_700_000_000 + i * 60;
    meta.source = "RecentRecording1".into();
    meta.favorite = false;
    meta.recorder = None;
    meta.info.frames = 2000;
    meta.info.fighters = vec!["alien".into(), "aztec".into()];
    meta.info.variations = vec!["alien2".into(), "aztec1".into()];
    for (j, p) in meta.players.iter_mut().enumerate() {
        p.steam_id = Some(user(j as u64 + 1).get().to_string());
        p.name = Some(format!("Player{j}-{i}"));
    }
    if swap {
        meta.info.fighters.swap(0, 1);
        meta.players.swap(0, 1);
    }
    let mut rounds = LiveRounds::default();
    rounds.observe(1, 1, [1, 0], false);
    rounds.observe(2, 1, [2, 0], true);
    let mtch = rounds
        .finish(Some(true), Some("GM_PLAYER_MATCH_ON_1V1"))
        .unwrap()
        .bytes()
        .to_vec();
    Observation {
        key: MatchKey {
            session: [1; 16],
            start: i,
        },
        owner: Some(user(1)),
        meta,
        mtch,
        fingerprint: None,
    }
}
fn load(home: &Path) -> History {
    History::load(home, user(1), &TimeZone::fixed(jiff::tz::offset(3))).unwrap()
}
fn fake(n: usize) -> History {
    History {
        owner: user(1),
        groups: vec![],
        personal: Default::default(),
        opponent_handles: Default::default(),
        matches: (0..n)
            .map(|i| Match {
                id: (n - i) as i64,
                saved: 0,
                day: None,
                frames: Some(60),
                mode: None,
                opponent: Some(user(2)),
                name: None,
                mine: Some(pick(0, 1)),
                theirs: Some(pick(1, 2)),
                result: Win,
                quitality: false,
                score: Some([2, 0]),
            })
            .collect(),
    }
}

#[test]
fn only_the_owner_gets_credit_for_a_live_pair_even_without_a_recording() {
    let temp = tempfile::tempdir().unwrap();
    let dir = temp.path();
    for i in 1..=4 {
        let mut e = event(i, i % 2 == 0);
        let opponent = usize::from(i % 2 == 1);
        e.meta.info.fighters[opponent] = "predator".into();
        e.meta.info.variations[1] = "predator3".into();
        if i == 3 {
            e.owner = Some(user(2));
        }
        if i == 4 {
            let mut r = LiveRounds::default();
            r.observe(1, 1, [1, 0], false);
            r.observe(2, 1, [2, 0], true);
            e.mtch = r
                .finish(Some(false), Some("GM_MULTI_VERSUS_OFF"))
                .unwrap()
                .bytes()
                .to_vec();
        }
        assert!(crate::observe(dir, &e, || true).unwrap());
        assert!(!crate::observe(dir, &e, || true).unwrap());
    }
    assert_eq!(load(dir).personal().alien_predator, 2);
    let other = History::load(dir, user(2), &TimeZone::UTC).unwrap();
    assert_eq!(other.personal().alien_predator, 1);
}

#[test]
fn all_time_pair_count_ignores_side_variation_and_current_period() {
    let mut h = fake(105);
    for (m, (a, b)) in h.matches[100..].iter_mut().zip([
        ("predator", "alien"),
        ("alien", "predator"),
        ("alien", "alien"),
        ("predator", "predator"),
        ("predator", "alien"),
    ]) {
        m.mine = Some(Pick {
            fighter: a,
            variation: Some(2),
        });
        m.theirs = Some(Pick {
            fighter: b,
            variation: None,
        });
    }
    h.matches[104].mine = None;
    let t = Trend::new(&h, Period::Last100);
    assert_eq!(t.personal.alien_predator, 2);
    assert_eq!(h.personal().alien_predator, 2);
    assert_eq!(fake(0).personal().alien_predator, 0);
}

#[test]
fn summary_includes_the_whole_set_but_only_matching_owned_games() {
    let mut h = fake(101);
    h.matches[98].result = Loss;
    h.matches[99].result = Draw;
    h.matches[100].result = Interrupted;
    h.groups.push(97..101);
    let trend = Trend::new(&h, Period::Last100);
    assert_eq!(trend.sets.unknown, 1);
    let all = h.personal();
    assert!(std::sync::Arc::ptr_eq(&all, &trend.personal));
    let r = trend.personal.record([4, 3, 2, 1, 999].into_iter());
    assert_eq!(
        (r.played(), r.wins, r.losses, r.win_rate()),
        (4, 1, 1, Some(500))
    );
    assert_eq!(all.record([1, 2].into_iter()).win_rate(), None);
    assert_eq!(all.record([999].into_iter()).played(), 0);
}

#[test]
fn latest_left_exact_ids_score_and_opponent_follow_the_owner() {
    let temp = tempfile::tempdir().unwrap();
    let dir = temp.path();
    for i in 1..=12 {
        let mut e = event(i, i % 2 == 0);
        if i == 5 {
            e.meta.info.variations[0] = "alien3".into();
        }
        assert!(crate::observe(dir, &e, || true).unwrap());
        assert!(!crate::observe(dir, &e, || true).unwrap());
    }
    let h = load(dir);
    let mut f = Filter::default();
    let s = h.summary(f);
    assert_eq!(
        s.recent.iter().map(|m| m.id).collect::<Vec<_>>(),
        (3..=12).rev().collect::<Vec<_>>()
    );
    let last = s.recent[0];
    assert_eq!(last.name.as_deref(), Some("Player1-12"));
    assert_eq!((last.score, last.result), (Some([0, 2]), Loss));
    assert_eq!(
        (last.mine, last.theirs),
        (Some(pick(0, 2)), Some(pick(1, 1)))
    );
    assert_eq!(s.results.win_rate(), Some(500));
    assert_eq!(s.breakdown().opponents.len(), 1);
    assert_eq!(s.ids(Drill::Mode(last.mode.clone())).len(), 12);
    assert_eq!(s.ids(Drill::Day(last.day.unwrap())).len(), 12);
    f.mine = Some(pick(0, 3));
    f.theirs = Some(pick(1, 1));
    f.opponent = Some(user(2));
    assert_eq!(h.summary(f).ids(Drill::All), [5]);
    let (r, sets) = h.sets(f);
    assert_eq!(r.draws, 1);
    assert_eq!(sets[0].matches.len(), 12);
    assert_eq!(sets[0].score, Some([6, 6]));
    f.theirs = Some(pick(1, 2));
    assert!(h.summary(f).matches.is_empty());
    assert_eq!(h.roster(|_| None).avatar(), Some(pick(0, 2)));
    assert!(
        History::load(dir, user(2), &TimeZone::system())
            .unwrap()
            .matches
            .is_empty()
    );
}

#[test]
fn seven_outcomes_and_streaks_do_not_turn_missing_data_into_losses() {
    let mut h = fake(7);
    for (m, o) in h
        .matches
        .iter_mut()
        .zip([Win, Draw, Win, Win, Interrupted, Loss, Unknown])
    {
        m.result = o;
    }
    h.matches[4].frames = None;
    let s = h.summary(Filter::default());
    assert_eq!(
        s.results,
        Record {
            wins: 3,
            losses: 1,
            draws: 1,
            interrupted: 1,
            unknown: 1
        }
    );
    assert_eq!(s.results.win_rate(), Some(750));
    assert_eq!(s.ids(Drill::WinRate), [7, 5, 4, 2]);
    assert_eq!(s.ids(Drill::Current), [7]);
    assert_eq!(s.ids(Drill::Best), [5, 4]);
    assert_eq!((s.frames, s.missing_time), (360, 1));
    assert_eq!(s.ids(Drill::Time), [7, 6, 5, 4, 2, 1]);
    let wins = h.summary(Filter {
        outcome: Some(Win),
        ..Default::default()
    });
    assert_eq!(wins.ids(Drill::All), [7, 5, 4]);
    assert_eq!(wins.recent.len(), 7);
    assert_eq!(wins.best, [5, 4]);
    assert_eq!(Record::default().win_rate(), None);
    assert_eq!(
        Record {
            wins: 2,
            losses: 1,
            ..Default::default()
        }
        .win_rate(),
        Some(667)
    );
    assert_eq!(Outcome::relative(4, 1), Interrupted);
    h.groups.push(0..7);
    assert_eq!(h.sets(Filter::default()).1[0].score, None);
    assert_eq!(Trend::new(&h, Period::All).sets.unknown, 1);
}

#[test]
fn local_periods_and_sets_use_the_end_before_filtering() {
    let mut h = fake(101);
    let today = Date::new(2026, 1, 1).unwrap();
    h.matches[0].day = Some(today);
    h.matches[1].day = Some(Date::new(2025, 12, 26).unwrap());
    h.matches[2].day = Some(Date::new(2025, 12, 25).unwrap());
    h.matches[100].mine = Some(pick(1, 1));
    h.groups.push(0..3);
    for (days, n) in [(1, 1), (7, 2), (30, 3), (90, 3)] {
        let filter = Filter {
            period: Period::recent_days(today, days).unwrap(),
            ..Default::default()
        };
        assert_eq!(h.summary(filter).matches.len(), n);
        assert_eq!(h.sets(filter).1[0].matches.len(), 3);
        let trend = Trend::new(&h, filter.period);
        assert_eq!(trend.sets.played(), 1);
        assert_eq!(trend.results.played(), n);
    }
    let f = Filter {
        period: Period::Last100,
        mine: Some(pick(1, 1)),
        ..Default::default()
    };
    assert!(h.summary(f).matches.is_empty());
    assert_eq!(h.summary(Filter::default()).matches.len(), 101);
}

#[test]
fn roles_are_not_added_or_assigned_to_empty_windows() {
    assert!(fake(0).roster(|_| None).avatar().is_none());
    assert!(fake(19).roster(|_| None).current.is_none());
    assert_eq!(fake(20).roster(|_| None).current, Some("alien"));
    for (n, recent, prior, expected) in [
        (99, 30, 20, None),
        (100, 9, 0, None),
        (100, 10, 6, None),
        (100, 10, 5, Some("alien")),
        (100, 35, 30, Some("alien")),
    ] {
        let mut h = fake(n);
        for (i, m) in h.matches.iter_mut().enumerate() {
            if i >= recent && !(50..50 + prior).contains(&i) {
                m.mine = Some(pick(1, 1));
            }
        }
        let r = h.roster(|_| None);
        assert_eq!(r.learning, expected);
        if recent == 35 {
            assert_eq!(r.current, r.learning);
        }
    }
    let mut h = fake(2300);
    for m in &mut h.matches[..1450] {
        m.mine = Some(pick(1, 1));
    }
    let r = h.roster(|s| {
        Some(match s {
            "alien" => 3400,
            "aztec" => 1200,
            _ => 5,
        })
    });
    assert_eq!(r.top().len(), 3);
    assert_eq!(r.top()[0].frequency(), 3400);
    assert_eq!(r.top()[1].frequency(), 1450);
    assert_eq!(r.top()[2].pick.variation, None);
    assert_eq!(r.top()[2].pick.fighter, names::ROSTER[2].script);
    assert_eq!(r.current, Some("aztec"));
    assert_eq!(r.avatar(), Some(pick(0, 1)));
    assert_eq!(h.roster(|_| Some(1500)).avatar(), Some(pick(1, 1)));
}

#[test]
fn ranking_and_matrix_thresholds_use_decided_games_and_stable_ids() {
    use Confidence::*;
    use Strength::*;
    for (n, c) in [
        (0, Empty),
        (1, Small),
        (9, Small),
        (10, Normal),
        (29, Normal),
        (30, Established(Great)),
    ] {
        let h = fake(n);
        let b = h.summary(Filter::default()).breakdown();
        assert_eq!(
            b.matrix
                .get(&("alien", "aztec"))
                .copied()
                .unwrap_or_default()
                .confidence(),
            c
        );
        assert_eq!(b.toughest(), (n >= 10).then_some(user(2)));
        assert_eq!(b.matchup(true), (n >= 10).then_some(("alien", "aztec")));
    }
    for (w, band) in [
        (30, Poor),
        (31, Negative),
        (45, Negative),
        (46, Even),
        (54, Even),
        (55, Positive),
        (69, Positive),
        (70, Great),
    ] {
        assert_eq!(
            Record {
                wins: w,
                losses: 100 - w,
                unknown: 50,
                ..Default::default()
            }
            .confidence(),
            Established(band)
        );
    }
    let mut h = fake(40);
    for m in &mut h.matches[..20] {
        m.opponent = Some(user(3));
        m.mine = Some(pick(2, 2));
    }
    let b = h.summary(Filter::default()).breakdown();
    assert_eq!(b.frequent(), Some(user(2)));
    assert_eq!(b.toughest(), Some(user(2)));
    h.matches[0].result = Loss;
    let b = h.summary(Filter::default()).breakdown();
    assert_eq!(b.toughest(), Some(user(3)));
    assert_eq!(b.matchup(false), Some((pick(2, 2).fighter, "aztec")));
    assert_eq!(b.pairs[&(pick(2, 2), pick(1, 2))].losses, 1);
    assert_eq!(b.fighters["alien"].wins, 20);
    assert_eq!(b.variations[&pick(2, 2)].wins, 19);
}

#[test]
fn quitality_without_recordings_counts_for_filters_streaks_and_sets() {
    let temp = tempfile::tempdir().unwrap();
    let dir = temp.path();
    for (i, swapped, winner) in [(1, false, 1), (2, true, 2), (3, false, 2)] {
        let mut e = event(i, swapped);
        let mut r = LiveRounds::default();
        r.observe_quitality(1, winner, if winner == 1 { [1, 0] } else { [0, 1] });
        e.mtch = r
            .finish(Some(true), Some("GM_PLAYER_MATCH_ON_1V1"))
            .unwrap()
            .bytes()
            .to_vec();
        assert!(crate::observe(dir, &e, || true).unwrap());
        assert!(!crate::observe(dir, &e, || true).unwrap());
    }

    let h = load(dir);
    let s = h.summary(Filter::default());
    assert_eq!(s.ids(Drill::Outcome(Win)), [2, 1]);
    assert_eq!(s.ids(Drill::Outcome(Loss)), [3]);
    assert_eq!(s.ids(Drill::Best), [2, 1]);
    assert_eq!(s.results.win_rate(), Some(667));
    assert!(s.recent.iter().all(|m| m.quitality && m.score.is_none()));
    assert_eq!(h.sets(Filter::default()).1[0].score, Some([2, 1]));

    let rows = crate::sync(dir, true).unwrap().into_history();
    assert_eq!(rows.len(), 3);
    assert!(rows.iter().all(|row| row.path().is_none()));
    let sets = Sets::build(&rows);
    let set = sets.get(0).unwrap();
    assert_eq!(set.scores, [Some([1, 0]), Some([2, 0]), Some([2, 1])]);
    assert_eq!(set.badge(false), "FT2");
    let index = search::SearchIndex::build(&rows).unwrap();
    for (owner, outcome, expected) in [
        (1, 1, vec![1, 2]),
        (2, 1, vec![0]),
        (1, 2, vec![0]),
        (1, 5, vec![]),
    ] {
        let found = index
            .select(&search::Filters {
                viewer: &user(owner).get().to_string(),
                outcome,
                ..Default::default()
            })
            .unwrap();
        assert_eq!(found, expected);
    }
}

#[test]
fn score_correction_deletion_and_import_keep_the_same_match() {
    let temp = tempfile::tempdir().unwrap();
    let dir = temp.path();
    let mut file =
        Mkxr::from_bytes(include_bytes!("../../../record/testdata/v1.0-result.mkxr")).unwrap();
    file.game = include_bytes!("../../../record/testdata/native-mirror.bin").to_vec();
    let mut e = event(1, false);
    file.meta = e.meta.clone();
    file.meta.info = mkx_record::Replay::parse(&file.game)
        .unwrap()
        .info()
        .clone();
    e.meta = file.meta.clone();
    file.match_data = Some(mkx_record::match_data::MatchData::parse(&e.mtch).unwrap());
    e.fingerprint = Some(crate::Capture::new(&file).fingerprint());
    let original = file.to_bytes();
    let path = dir.join("match.mkxr");
    crate::observe(dir, &e, || true).unwrap();
    std::fs::write(&path, &original).unwrap();
    crate::sync(dir, false).unwrap();
    let before = load(dir);
    assert_eq!(
        before.summary(Filter::default()).ids(Drill::Outcome(Win)),
        [1]
    );
    let mut rounds = LiveRounds::default();
    rounds.observe(1, 2, [0, 1], false);
    rounds.observe(2, 2, [0, 2], true);
    let corrected = Mkxr::with_playback_score(&original, rounds)
        .unwrap()
        .unwrap();
    std::fs::write(&path, corrected).unwrap();
    let check = || {
        crate::sync(dir, true).unwrap();
        let h = load(dir);
        let s = h.summary(Filter::default());
        assert_eq!(s.ids(Drill::All), [1]);
        assert_eq!(s.ids(Drill::Outcome(Loss)), [1]);
    };
    check();
    crate::Editor::open(dir, &path).unwrap().remove().unwrap();
    check();
    crate::import(dir, &original).unwrap();
    check();
    assert_eq!(before.matches[0].result, Win);
    let separate = tempfile::tempdir().unwrap();
    crate::import(separate.path(), &original).unwrap();
    assert!(load(separate.path()).matches.is_empty());
}

#[test]
fn same_timestamp_is_stable_and_ambiguous_ids_never_grant_a_match() {
    let temp = tempfile::tempdir().unwrap();
    let dir = temp.path();
    let mut e = event(1, false);
    for start in 1..=3 {
        e.key.start = start;
        if start == 3 {
            e.meta.players[1].steam_id = Some(format!("0{}", user(1).get()));
        }
        crate::observe(dir, &e, || true).unwrap();
    }
    let h = load(dir);
    assert_eq!(h.summary(Filter::default()).ids(Drill::All), [2, 1]);
    assert!(h.groups.is_empty());
}

#[test]
#[allow(clippy::print_stderr)] // Synthetic counts and timings only.
fn full_roster_matrix_drills_match_the_source() {
    let n = names::ROSTER.len();
    let mut h = fake(n * n * 35);
    for (i, m) in h.matches.iter_mut().enumerate() {
        m.mine = Some(pick(i / n % n, 1));
        m.theirs = Some(pick(i % n, 2));
        if i % 4 == 0 {
            m.result = Loss;
        }
    }
    let t = std::time::Instant::now();
    let s = h.summary(Filter::default());
    let b = s.breakdown();
    let elapsed = t.elapsed();
    let trend = Trend::new(&h, Period::All);
    assert_eq!(trend.matrix.rows.len(), n);
    assert_eq!(trend.matrix.columns.len(), n);
    for &a in &trend.matrix.rows {
        for &c in &trend.matrix.columns {
            assert_eq!(
                trend.matrix.record(a, c),
                b.matrix[&(names::ROSTER[a].script, names::ROSTER[c].script)]
            );
        }
    }
    assert_eq!(b.matrix.len(), n * n);
    assert!(b.matrix.values().all(|r| r.played() == 35));
    for (i, j) in [(0, 0), (n - 1, n - 1), (n - 1, 0), (0, n - 1)] {
        let mine = pick(i, 1);
        let theirs = pick(j, 2);
        let f = Filter {
            mine: Some(mine),
            theirs: Some(theirs),
            ..Default::default()
        };
        let cell = h.summary(f);
        assert_eq!(cell.results, b.matrix[&(mine.fighter, theirs.fighter)]);
        let ids = cell.ids(Drill::All);
        assert_eq!(
            ids,
            (0..35)
                .map(|k| (n * n * 35 - k * n * n - i * n - j) as i64)
                .collect::<Vec<_>>()
        );
    }
    eprintln!(
        "{} matches, summary and matrix {elapsed:?}, including four filters {:?}",
        s.matches.len(),
        t.elapsed()
    );
}

#[test]
fn cache_identity_includes_library_revision_filter_and_owner() {
    let dir = tempfile::tempdir().unwrap();
    let other = tempfile::tempdir().unwrap();
    let home = dir.path();
    crate::observe(home, &event(1, false), || true).unwrap();
    crate::observe(other.path(), &event(1, true), || true).unwrap();
    let f = Filter::default();
    let mut cache = Cache::new(TimeZone::system());
    let a = user(1);
    let first = cache.query(home, a, 1, f, || true).unwrap().unwrap();
    assert_eq!(first.results.wins, 1);
    assert!(std::sync::Arc::ptr_eq(
        &first,
        &cache.query(home, a, 1, f, || true).unwrap().unwrap()
    ));
    assert!(cache.query(home, a, 1, f, || false).unwrap().is_none());
    let loss = Filter {
        outcome: Some(Loss),
        ..f
    };
    let filtered = cache.query(home, a, 1, loss, || true).unwrap().unwrap();
    assert!(std::ptr::eq(first.history(), filtered.history()));
    assert_eq!(filtered.results.played(), 0);
    assert_eq!(filtered.recent[0].result, Win);
    crate::observe(home, &event(2, true), || true).unwrap();
    let updated = cache.query(home, a, 2, f, || true).unwrap().unwrap();
    assert_eq!(updated.ids(Drill::All), [2, 1]);
    assert_eq!(updated.set_results.draws, 1);
    assert_eq!(first.ids(Drill::All), [1]);
    let b = cache.query(home, user(2), 2, f, || true).unwrap().unwrap();
    assert!(b.recent.is_empty());
    let moved = cache
        .query(other.path(), a, 2, f, || true)
        .unwrap()
        .unwrap();
    assert_eq!(moved.results.losses, 1);
    assert_eq!(moved.results.played(), 1);
    let checks = std::cell::Cell::new(0);
    let abandoned = cache
        .query(other.path(), a, 2, loss, || {
            checks.set(checks.get() + 1);
            checks.get() < 5
        })
        .unwrap();
    assert!(abandoned.is_none());
    assert!(std::sync::Arc::ptr_eq(
        &moved,
        &cache
            .query(other.path(), a, 2, f, || true)
            .unwrap()
            .unwrap()
    ));
}

#[test]
#[ignore = "benchmark on an isolated synthetic archive"]
#[allow(clippy::print_stderr)]
fn large_archive_cache() {
    use std::{hint::black_box, time::Instant};
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path();
    let owner = user(1);
    let zone = TimeZone::system();
    let f = Filter::default();
    let count = 38115;
    let mut first = event(1, false);
    first.meta.info.fighters.swap(0, 1);
    first.meta.info.variations = vec!["aztec1".into(), "alien2".into()];
    crate::observe(home, &first, || true).unwrap();
    index::write(home, |tx| {
        let mut insert = tx.prepare(
            "INSERT INTO matches(id,game_len,saved,meta,mtch,origin)
            VALUES(?1,0,?2,?3,?4,'live')",
        )?;
        let mut receipt = tx.prepare(
            "INSERT INTO observations(session,started,match_id,profile_id)
            SELECT session,?1,?1,profile_id FROM observations WHERE session=?2 AND started=1",
        )?;
        let mut e = event(2, false);
        for id in 2..=count {
            let mine = names::ROSTER[id % 33].script;
            let other = names::ROSTER[id / 33 % 33].script;
            e.meta.info.fighters = vec![mine.into(), other.into()];
            e.meta.info.variations = vec![format!("{mine}1"), format!("{other}2")];
            e.meta.saved_unix += if id % 5 == 1 { 1800 } else { 90 };
            insert.execute(rusqlite::params![
                id as i64,
                e.meta.saved_unix,
                serde_json::to_vec(&e.meta)?,
                &e.mtch
            ])?;
            receipt.execute(rusqlite::params![id as i64, &first.key.session])?;
        }
        Ok(())
    })
    .unwrap();

    let mut cache = Cache::new(zone.clone());
    // Separate processes allow measuring peak working set and CPU for the
    // same ten requests without earlier allocations biasing the second run.
    if let Ok(variant) = std::env::var("MKX_STATS_BENCH") {
        assert!(matches!(variant.as_str(), "plain" | "cached"));
        let start = Instant::now();
        for i in 0..10 {
            let filter = if i % 3 == 0 {
                f
            } else {
                Filter {
                    mine: Some(pick(i / 3, 1)),
                    ..f
                }
            };
            let results = if variant == "cached" {
                let page = cache
                    .query(home, owner, 1, filter, || true)
                    .unwrap()
                    .unwrap();
                black_box(&page.breakdown);
                page.results
            } else {
                let history = History::load(home, owner, &zone).unwrap();
                let summary = history.summary(filter);
                black_box(summary.breakdown());
                black_box(history.sets(filter));
                summary.results
            };
            assert_eq!(
                results.played(),
                if i % 3 == 0 { count } else { count / 33 }
            );
        }
        eprintln!("Ten requests {variant} {:?}", start.elapsed());
        return;
    }
    let checks = std::cell::Cell::new(0);
    let interrupted = cache
        .query(home, owner, 1, f, || {
            checks.set(checks.get() + 1);
            checks.get() < 6
        })
        .unwrap();
    assert!(interrupted.is_none());
    let start = Instant::now();
    for _ in 0..3 {
        let h = History::load(home, owner, &zone).unwrap();
        let s = h.summary(f);
        assert_eq!(s.results.played(), count);
        black_box(s.breakdown());
        black_box(h.sets(f));
    }
    let baseline = start.elapsed() / 3;
    let start = Instant::now();
    let page = cache.query(home, owner, 1, f, || true).unwrap().unwrap();
    let first = start.elapsed();
    assert_eq!(page.results.played(), count);
    assert_eq!(page.recent[0].id, count as i64);
    assert_eq!(page.breakdown.matrix.len(), 33 * 33);
    assert_eq!(page.set_results.played(), count / 5);
    let start = Instant::now();
    for _ in 0..10000 {
        let hit = cache.query(home, owner, 1, f, || true).unwrap().unwrap();
        assert!(std::sync::Arc::ptr_eq(black_box(&hit), &page));
    }
    let repeated = start.elapsed() / 10000;
    let start = Instant::now();
    for i in 0..33 {
        let filtered = cache
            .query(
                home,
                owner,
                1,
                Filter {
                    mine: Some(pick(i, 1)),
                    ..f
                },
                || true,
            )
            .unwrap()
            .unwrap();
        assert_eq!(filtered.results.played(), count / 33);
        assert!(std::ptr::eq(page.history(), filtered.history()));
    }
    eprintln!(
        "{count} matches: uncached {baseline:?}, first {first:?}, repeated {repeated:?}, filter {:?}",
        start.elapsed() / 33
    );
}

#[test]
fn fighter_rows_keep_unknown_variations_and_respect_the_period() {
    let mut h = fake(102);
    h.matches[0].mine = Some(pick(32, 3));
    h.matches[1].mine.as_mut().unwrap().variation = None;
    h.matches[2].mine = None;
    h.matches[3].result = Unknown;
    let t = Trend::new(&h, Period::Last100);
    let key = Trend::fighter_key;
    assert_eq!(t.fighters[0][0].played(), 98);
    assert_eq!(t.fighters[0][1].played(), 97);
    assert_eq!(t.fighters[0][4].played(), 1);
    assert_eq!(t.fighters[0][1].unknown, 1);
    for f in 0..names::ROSTER.len() {
        for v in 0..=4 {
            let r = t.record((1..=102).filter(|id| t.includes(*id, key(f, v))));
            assert_eq!(r, t.fighters[f][v]);
            assert_eq!(t.fighter_row(key(f, v)).is_some(), r.played() != 0);
        }
    }
    assert!(t.includes(102, key(32, 3)));
    assert!(t.includes(101, key(0, 4)));
    assert!(!t.includes(1, key(0, 0)));
    assert!(!t.includes(102, 255));
}

#[test]
fn matchup_opponent_survives_period_changes_and_new_matches() {
    let h = fake(102);
    let all = Trend::new(&h, Period::All);
    let token = *all.opponents.keys().next().unwrap();
    let last = Trend::new(&h, Period::Last100);
    assert_eq!(last.pair_result([0, 0], Some(token), 0).played(), 100);
    let mut recent = fake(103);
    recent.matches[0].opponent = Some(user(3));
    let recent = Trend::new(&recent, Period::All);
    assert_eq!(recent.pair_result([0, 0], Some(token), 0).played(), 102);
    let mut h = fake(102);
    for m in h.matches.iter_mut().take(100) {
        m.opponent = Some(user(3));
    }
    let other = Trend::new(&h, Period::Last100);
    assert_eq!(other.pair_result([0, 0], Some(token), 0).played(), 0);
}

#[test]
fn matchup_scores_and_drills_share_both_sides_and_exact_outcomes() {
    let mut h = fake(21);
    for (i, m) in h.matches.iter_mut().enumerate() {
        m.mine = Some(pick(0, if i == 0 { 2 } else { 1 }));
        m.theirs = Some(pick(if i < 10 { 1 } else { 2 }, if i == 3 { 3 } else { 1 }));
        m.opponent = Some(user(if i % 2 == 0 { 2 } else { 3 }));
        m.result = if i < 10 {
            Win
        } else if i == 20 {
            Unknown
        } else {
            Loss
        };
    }
    let t = Trend::new(&h, Period::All);
    assert_eq!(t.highlights[0].unwrap().0, [30, 35]);
    assert_eq!(t.highlights[1].unwrap().0, [30, 40]);
    assert_eq!(t.pair_result([31, 36], None, 0).played(), 8);
    assert_eq!(t.pair_result([31, 38], Some(2), 1).wins, 1);
    assert_eq!(t.pair_result([31, 38], Some(1), 1).wins, 0);
    assert_eq!(t.pair_result([30, 40], None, 0).unknown, 1);
    for picks in [
        [0, 0],
        [30, 35],
        [0, 41],
        [31, 38],
        [32, 0],
        [35, 30],
        [31, 36],
    ] {
        for token in [None, Some(2), Some(1), Some(999)] {
            for outcome in 0..=2 {
                let hints = t.matchup_choices(picks, token, outcome);
                assert_eq!(hints.score, t.pair_result(picks, token, outcome));
                for (side, options) in hints.fighters.iter().enumerate() {
                    for key in [30, 31, 32, 33, 35, 36, 37, 38, 40, 41, 42, 43] {
                        let mut test = picks;
                        test[side] = key;
                        let matches = t.pair_result(test, token, outcome).played();
                        assert_eq!(
                            options.get(&key).map(|s| s.count),
                            (matches > 0).then_some(matches)
                        );
                        let last = h
                            .matches
                            .iter()
                            .filter(|m| t.includes_pair(m.id, outcome, token, test))
                            .filter_map(|m| m.day)
                            .max();
                        assert_eq!(options.get(&key).and_then(|s| s.last), last);
                    }
                }
                for &op in t.opponents.keys() {
                    let matches = t.pair_result(picks, Some(op), outcome).played();
                    assert_eq!(
                        hints.opponents.get(&op).map(|s| s.count),
                        (matches > 0).then_some(matches)
                    );
                    assert_eq!(
                        hints.opponents.get(&op).and_then(|s| s.last),
                        h.matches
                            .iter()
                            .filter(|m| t.includes_pair(m.id, outcome, Some(op), picks))
                            .filter_map(|m| m.day)
                            .max()
                    );
                }
                assert_eq!(
                    t.record((1..=21).filter(|id| t.includes_pair(*id, outcome, token, picks))),
                    t.pair_result(picks, token, outcome)
                );
            }
        }
    }
    h.matches[9].result = Unknown;
    let t = Trend::new(&h, Period::All);
    assert_eq!(t.highlights[0].unwrap().0, [30, 40]);
    assert!(t.highlights[1].is_none());
}

#[test]
fn opponents_are_keyed_by_account_and_drill_within_the_same_period() {
    let mut h = fake(7);
    for (i, m) in h.matches.iter_mut().enumerate() {
        m.name = Some(if i == 2 {
            "former".into()
        } else {
            "Один".into()
        });
        m.opponent = match i {
            0 | 2 | 6 => Some(user(2)),
            1 => Some(user(3)),
            3 => Some(user(1)),
            _ => None,
        };
        m.mine = Some(pick(0, if i == 2 { 2 } else { 1 }));
        m.result = if i == 2 { Loss } else { Win };
    }
    let t = Trend::new(&h, Period::All);
    assert_eq!(t.opponents.len(), 2);
    let r = &t.opponents[&1];
    assert_eq!(r.name, "Один");
    assert!(r.search.contains("один") && r.search.contains(&user(2).get().to_string()));
    assert_eq!((r.results.played(), r.results.wins), (3, 2));
    assert_eq!(r.fighter(0, 2).losses, 1);
    assert_eq!(r.fighter(0, 0), r.results);
    assert!(t.includes_against(5, 32, Some(1)));
    assert!(!t.includes_against(5, 31, Some(1)));
    assert!(!t.includes_against(6, 0, Some(1)));
    assert!(t.includes_against(6, 0, Some(6)));
    assert_eq!(t.results.played(), 7);
    assert!(!t.includes_against(4, 0, Some(1)));
}

#[test]
fn trend_partitions_leap_days_and_drills_only_into_decided_results() {
    let today = Date::new(2024, 3, 1).unwrap();
    let mut h = fake(8);
    for (i, m) in h.matches.iter_mut().enumerate() {
        m.day = Some(today - Span::new().days(i as i32));
    }
    h.matches[1].result = Interrupted;
    h.matches[2].result = Loss;
    h.matches[3].frames = None;
    let chart = Trend::new(&h, Trend::period(2, "", "", today).unwrap());
    assert_eq!(
        (
            chart.results.played(),
            chart.current,
            chart.best,
            chart.missing_time
        ),
        (7, 1, 4, 1)
    );
    assert_eq!(chart.intervals.len(), 7);
    assert_eq!(chart.intervals[5].first, Date::new(2024, 2, 29).unwrap());
    assert!(chart.includes(7, 20));
    assert!(!chart.includes(7, 21));
    assert_eq!(chart.intervals[5].results.win_rate(), None);
    assert!(chart.includes(6, 19));
    assert!(chart.includes(6, 2));
    assert!(chart.includes(5, 5));
    assert!(!chart.includes(5, 6));
    assert!(!chart.includes(1, 0));
    assert!(Trend::period(6, "31.02.2024", "01.03.2024", today).is_none());
    assert!(Trend::period(6, "01.03.2024", "29.02.2024", today).is_none());
    for days in 1..=99 {
        let start = today - Span::new().days(days - 1);
        let t = Trend::new(
            &h,
            Period::Range {
                first: start,
                last: today,
            },
        );
        assert_eq!(t.intervals.first().unwrap().first, start);
        assert_eq!(t.intervals.last().unwrap().last, today);
        assert!(
            t.intervals
                .windows(2)
                .all(|p| (p[1].first - p[0].last).get_days() == 1)
        );
        assert_eq!(
            t.intervals
                .iter()
                .map(|b| b.results.played())
                .sum::<usize>(),
            t.results.played()
        );
    }
    let h = fake(101);
    let chart = Trend::new(&h, Period::Last100);
    assert_eq!(chart.results.played(), 100);
    assert!(!chart.includes(1, 0));
    assert!(chart.intervals.is_empty());
}
