//! Receipt and match are committed together. A lost acknowledgement is safe.
use crate::index::{Result, change};
use mkx_record::history::Observation;
use rusqlite::{OptionalExtension, params};
use std::path::Path;

/// Local provenance is never inferred from the contents of a shared recording.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum MatchOrigin {
    /// Discovered on disk, including reconstruction after database loss.
    File,
    /// First added by an explicit import, including Steam slots.
    Imported,
    /// A match reported by the active game session.
    Observed,
}

impl MatchOrigin {
    pub(super) fn read(value: &str) -> Self {
        match value {
            "live" => Self::Observed,
            "import" => Self::Imported,
            _ => Self::File,
        }
    }
}

/// Returns true on first delivery. Both successful results can be acknowledged.
pub fn observe(home: &Path, event: &Observation, active: impl Fn() -> bool) -> Result<bool> {
    let data = event.checked_data().ok_or("invalid match observation")?;
    if !active() {
        return Err("expired session".into());
    }
    change(home, true, false, |tx, evidence| {
        if !active() {
            return Err("expired session".into());
        }
        let key = event.key;
        if tx
            .prepare("SELECT 1 FROM observations WHERE session=?1 AND started=?2")?
            .exists(params![key.session, key.start])?
        {
            return Ok(false);
        }
        let hash = event.fingerprint.as_ref().map(|f| f.sha256);
        let len = event.fingerprint.as_ref().map_or(0, |f| f.len);
        // NULL never matches another unknown payload. Do not join by name or time.
        let prior = tx
            .query_row(
                "SELECT id,origin FROM matches WHERE game_hash=?1",
                [hash],
                |r| Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?)),
            )
            .optional()?;
        let saved = event.meta.saved_unix;
        let meta = serde_json::to_vec(&event.meta)?;
        let id = match prior {
            Some((id, origin)) if origin != "live" => {
                // A file can predate the event. Never let a foreign copy supply
                // the observed participants, timestamp or an unknown outcome.
                tx.execute(
                    "UPDATE matches SET origin='live',saved=?1,meta=?2,mtch=?3 WHERE id=?4",
                    params![saved, meta, data.bytes(), id],
                )?;
                id
            }
            other => {
                // Distinct start keys are distinct observed matches. If the
                // game reused a slot verbatim, keep the first file association
                // and retain the new event as a summary without claiming a file.
                let (hash, len) = if other.is_some() {
                    (None, 0)
                } else {
                    (hash, len)
                };
                tx.execute(
                    "INSERT INTO matches(game_hash,game_len,saved,meta,mtch,origin)
                    VALUES(?1,?2,?3,?4,?5,'live')",
                    params![hash, len, saved, meta, data.bytes()],
                )?;
                tx.last_insert_rowid()
            }
        };
        let owner = event
            .owner
            .filter(|user| data.online() == Some(true) && user.side(&event.meta.players).is_some());
        // Historical receipts can be retried after a rename. Only current Steam
        // notifications update the name, never a delayed match or a file.
        let profile_id = owner
            .map(|id| {
                crate::profiles::upsert(
                    tx,
                    &mkx_record::history::GameProfile { id, name: None },
                    saved,
                )
            })
            .transpose()?;
        tx.execute(
            "INSERT INTO observations(session,started,match_id,profile_id) VALUES(?1,?2,?3,?4)",
            params![key.session, key.start, id, profile_id],
        )?;
        evidence.record(tx, id)?;
        if !active() {
            return Err("expired session".into());
        }
        Ok(true)
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use mkx_record::{Mkxr, history::MatchKey, match_data::LiveRounds};
    use rusqlite::Connection;
    use std::{cell::Cell, fs};

    fn sample() -> (Mkxr, Observation) {
        let mut file =
            Mkxr::from_bytes(include_bytes!("../../record/testdata/v1.0-result.mkxr")).unwrap();
        file.meta.source = "RecentRecording2".into();
        file.game = include_bytes!("../../record/testdata/native-mirror.bin").to_vec();
        let event = Observation {
            owner: None,
            key: MatchKey {
                session: [1; 16],
                start: 42,
            },
            meta: file.meta.clone(),
            mtch: file.match_data.as_ref().unwrap().bytes().to_vec(),
            fingerprint: Some(crate::Capture::new(&file).fingerprint()),
        };
        (file, event)
    }

    #[test]
    fn file_and_event_in_either_order_commit_once() {
        for first in [true, false] {
            let folder = tempfile::tempdir().unwrap();
            let dir = folder.path();
            let (mut file, event) = sample();
            file.meta.saved_unix += 3600;
            file.match_data = None;
            let publish = || {
                fs::write(dir.join("copy.mkxr"), file.to_bytes()).unwrap();
                crate::sync(dir, false).unwrap();
            };
            if first {
                publish();
            }
            assert!(observe(dir, &event, || true).unwrap());
            if !first {
                publish();
            }
            assert!(!observe(dir, &event, || true).unwrap());
            let snapshot = crate::sync(dir, true).unwrap();
            assert_eq!(snapshot.entries.len(), 1);
            assert_eq!(snapshot.entries[0].meta.saved_unix, event.meta.saved_unix);
            assert_eq!(
                snapshot.entries[0].match_data.as_ref().unwrap().result(),
                Some((2, [1, 2]))
            );
            let db = Connection::open(dir.join("archive.db")).unwrap();
            assert!(db.prepare("SELECT 1 FROM matches m JOIN observations o ON m.id=o.match_id JOIN recordings r ON r.match_id=m.id WHERE origin='live'").unwrap().exists([]).unwrap());
            assert_eq!(
                db.query_row("SELECT count(*) FROM matches", [], |r| r.get::<_, i32>(0))
                    .unwrap(),
                1
            );
        }
    }

    #[test]
    fn expired_session_rolls_back_both_rows_and_no_payload_is_written() {
        let folder = tempfile::tempdir().unwrap();
        let dir = folder.path();
        let (_, mut event) = sample();
        crate::sync(dir, false).unwrap();
        let calls = Cell::new(0);
        assert!(
            observe(dir, &event, || {
                calls.set(calls.get() + 1);
                calls.get() < 3
            })
            .is_err()
        );
        let db = Connection::open(dir.join("archive.db")).unwrap();
        assert!(
            !db.prepare("SELECT 1 FROM matches")
                .unwrap()
                .exists([])
                .unwrap()
        );
        assert!(observe(dir, &event, || true).unwrap());
        assert!(!observe(dir, &event, || true).unwrap());
        event.fingerprint = None;
        event.meta.info = Default::default();
        for start in [43, 44] {
            event.key.start = start;
            assert!(observe(dir, &event, || true).unwrap());
            assert!(!observe(dir, &event, || true).unwrap());
        }
        let list = crate::sync(dir, false).unwrap().into_history();
        assert_eq!(list.len(), 3);
        assert!(
            list.iter()
                .all(|e| matches!(e.recording, crate::Recording::NotSaved))
        );
        assert_ne!(list[1].match_id, list[2].match_id);
        assert_eq!(
            db.query_row("SELECT count(*) FROM matches", [], |r| r.get::<_, i32>(0))
                .unwrap(),
            3
        );
        assert!(
            !db.prepare("SELECT 1 FROM recordings")
                .unwrap()
                .exists([])
                .unwrap()
        );
        assert!(
            fs::read_dir(dir)
                .unwrap()
                .flatten()
                .all(|e| e.file_name().to_string_lossy().starts_with("archive.db"))
        );
        for mode in ["GM_MATCH_REPLAY", "GM_TRAINING", "GM_DEMO", "GM_UNKNOWN"] {
            event.mtch = LiveRounds::default()
                .finish(Some(false), Some(mode))
                .unwrap()
                .bytes()
                .to_vec();
            assert!(observe(dir, &event, || true).is_err());
        }
    }
    const A: &str = "76561198000000001";
    const B: &str = "76561198000000002";

    pub(super) fn online() -> (Mkxr, Observation) {
        let (mut file, mut event) = sample();
        file.meta.info = mkx_record::Replay::parse(&file.game)
            .unwrap()
            .info()
            .clone();
        for (player, (name, id)) in file.meta.players.iter_mut().zip([("Alice", A), ("Bob", B)]) {
            player.name = Some(name.into());
            player.steam_id = Some(id.into());
        }
        event.meta = file.meta.clone();
        (file, event)
    }

    pub(super) fn two_rounds(side: u8) -> LiveRounds {
        let mut rounds = LiveRounds::default();
        for n in 1..=2 {
            rounds.observe(n, side, if side == 1 { [n, 0] } else { [0, n] }, n == 2);
        }
        rounds
    }

    fn quitality(side: u8) -> LiveRounds {
        let mut r = LiveRounds::default();
        r.observe_quitality(1, side, if side == 1 { [1, 0] } else { [0, 1] });
        r
    }

    #[test]
    fn live_hill_sessions_use_the_personal_owner_with_and_without_files() {
        use crate::sets::{KOTH, Sets};
        use crate::statistics::History;
        use mkx_record::history::SteamId;
        let folder = tempfile::tempdir().unwrap();
        let dir = folder.path();
        let a = SteamId::try_from(A.parse::<u64>().unwrap()).unwrap();
        let b = SteamId::try_from(B.parse::<u64>().unwrap()).unwrap();
        let (mut file, mut event) = online();
        file.match_data = two_rounds(1).finish(Some(true), Some(KOTH));
        event.mtch = file.match_data.as_ref().unwrap().bytes().to_vec();
        event.meta.info.frames = 3600;
        // Same two fighters throughout. The third match was watched, not played.
        let owners = [Some(a), Some(a), None, Some(a), Some(a), Some(b), Some(b)];
        for (i, owner) in owners.into_iter().enumerate() {
            if i == 3 {
                event.mtch = two_rounds(1)
                    .finish(Some(true), Some(crate::sets::PRIVATE_KOTH))
                    .unwrap()
                    .bytes()
                    .to_vec();
            } else if i == 5 {
                let mut rounds = LiveRounds::default();
                rounds.observe(1, 1, [1, 0], true);
                event.mtch = rounds
                    .finish(Some(true), Some(mkx_record::match_data::PRIVATE_SURVIVOR))
                    .unwrap()
                    .bytes()
                    .to_vec();
            }
            event.owner = owner;
            event.key.start += 1;
            event.meta.saved_unix += 120;
            if i != 0 {
                event.meta.players.swap(0, 1);
                event.fingerprint = None;
            }
            assert!(observe(dir, &event, || true).unwrap());
        }
        fs::write(dir.join("first.mkxr"), file.to_bytes()).unwrap();
        let snapshot = crate::sync(dir, true).unwrap();
        assert_eq!(snapshot.entries.len(), 1);
        for mut rows in [snapshot.into_history(), crate::disconnected(dir).unwrap()] {
            rows.sort_by_key(|e| e.meta.saved_unix);
            assert_eq!(rows.len(), 7);
            assert_eq!(rows[0].hill_side, Some(0));
            assert_eq!(rows[1].hill_side, Some(1));
            assert_eq!(rows[2].hill_side, None);
            for (id, name, starts) in [(a, A, &[0usize, 3][..]), (b, B, &[5usize][..])] {
                let sets = Sets::for_viewer(&rows, name);
                let mut score = [0, 0];
                for &i in starts {
                    let group = sets.get(i).unwrap();
                    assert_eq!(group.games, [i, i + 1]);
                    score[0] += group.wins[0];
                    score[1] += group.wins[1];
                }
                for i in 0..rows.len() {
                    let mine = starts.iter().any(|&n| i == n || i == n + 1);
                    assert_eq!(sets.get(i).is_some(), mine);
                }
                let history = History::load(dir, id, &jiff::tz::TimeZone::UTC).unwrap();
                assert!(history.sets(Default::default()).1.is_empty());
                let result = history
                    .personal()
                    .record(rows.iter().filter_map(|e| e.match_id));
                assert_eq!(score, [result.wins, result.losses]);
            }
            assert!(Sets::build(&rows).get(0).is_none());
        }
    }

    #[test]
    fn live_quitality_survives_rebuild_and_import_without_claiming_ownership() {
        let home = tempfile::tempdir().unwrap();
        let other = tempfile::tempdir().unwrap();
        let dir = home.path();
        let (mut file, mut event) = online();
        file.match_data = quitality(1).finish(Some(true), Some("GM_PRIVATE_MATCH_ON_1V1"));
        event.mtch = file.match_data.as_ref().unwrap().bytes().to_vec();
        let bytes = file.to_bytes();
        assert!(observe(dir, &event, || true).unwrap());
        fs::write(dir.join("record.mkxr"), &bytes).unwrap();
        let read = |home: &Path| {
            let mut rows = crate::sync_in(home, dir, true).unwrap().into_history();
            assert_eq!(rows.len(), 1);
            let row = rows.pop().unwrap();
            assert_eq!(row.match_data, file.match_data);
            row.origin
        };
        assert_eq!(read(dir), MatchOrigin::Observed);
        assert_eq!(read(other.path()), MatchOrigin::File);
        assert!(
            Mkxr::with_playback_score(&bytes, two_rounds(1))
                .unwrap()
                .is_none()
        );
        assert!(
            Mkxr::with_playback_score(&bytes, quitality(1))
                .unwrap()
                .is_none()
        );
    }

    #[test]
    fn quitality_survives_reindexing_replay_and_duplicate_copies() {
        let temp = tempfile::tempdir().unwrap();
        let dir = temp.path();
        let (mut file, mut event) = online();
        file.match_data = LiveRounds::default().finish(Some(true), Some("GM_PLAYER_MATCH_ON_1V1"));
        event.mtch = file.match_data.as_ref().unwrap().bytes().to_vec();
        let path = dir.join("source.mkxr");
        let raw = file.to_bytes();
        fs::write(&path, &raw).unwrap();
        assert!(observe(dir, &event, || true).unwrap());
        let id = crate::sync(dir, false).unwrap().entries[0].match_id;
        let target = crate::PlaybackTarget::new(dir.into(), &path, &raw).unwrap();
        assert!(target.clone().save(quitality(2), |_| true).unwrap());
        let corrected = fs::read(&path).unwrap();
        let read = Mkxr::from_bytes(&corrected).unwrap();
        assert_eq!(read.game, file.game);
        assert_eq!(read.meta, file.meta);
        assert!(!target.clone().save(quitality(2), |_| true).unwrap());
        assert!(!target.save(two_rounds(1), |_| true).unwrap());
        assert_eq!(fs::read(&path).unwrap(), corrected);
        let check = || {
            let entries = crate::sync(dir, true).unwrap().into_history();
            assert_eq!(entries.len(), 1);
            assert_eq!(entries[0].match_id, id);
            let m = entries[0].match_data.as_ref().unwrap();
            assert_eq!(m.quitality_winner(), Some(2));
            assert!(m.from_playback());
            assert_eq!(m.mode(), Some("GM_PLAYER_MATCH_ON_1V1"));
        };
        check();
        // A different copy of the same GAME can still report a regular finish.
        // Changing that copy's numeric score cannot overwrite a known Quitality.
        let duplicate = dir.join("old.mkxr");
        fs::write(&duplicate, &raw).unwrap();
        check();
        fs::write(
            &duplicate,
            Mkxr::with_playback_score(&raw, two_rounds(1))
                .unwrap()
                .unwrap(),
        )
        .unwrap();
        check();
        crate::Editor::open(dir, &path).unwrap().remove().unwrap();
        check();
    }

    #[test]
    fn deleting_before_the_watcher_runs_commits_the_playback_correction() {
        let home = tempfile::tempdir().unwrap();
        let folder = tempfile::tempdir().unwrap();
        let (home, dir) = (home.path(), folder.path());
        let (file, event) = online();
        let path = dir.join("match.mkxr");
        let raw = file.to_bytes();
        fs::write(&path, &raw).unwrap();
        observe(home, &event, || true).unwrap();
        let id = crate::sync_in(home, dir, false).unwrap().entries[0].match_id;
        let target = crate::PlaybackTarget::new(dir.into(), &path, &raw).unwrap();
        assert!(target.save(two_rounds(1), |_| true).unwrap());
        let corrected = fs::read(&path).unwrap();
        crate::Editor::open(dir, &path)
            .unwrap()
            .remove_in(home)
            .unwrap();
        for restored in [false, true] {
            let mut rows = crate::sync_in(home, dir, true).unwrap().into_history();
            assert_eq!(rows.len(), 1);
            let row = rows.pop().unwrap();
            assert_eq!(row.match_id, id);
            assert_eq!(row.origin, MatchOrigin::Observed);
            let data = row.match_data.unwrap();
            assert_eq!(data.result(), Some((1, [2, 0])));
            assert!(data.from_playback());
            if !restored {
                let crate::Recording::Trash(ticket) = row.recording else {
                    panic!("expected a restorable copy")
                };
                assert_eq!(ticket.restore(dir).unwrap(), path);
            }
            assert_eq!(fs::read(&path).unwrap(), corrected);
        }
    }

    #[test]
    fn playback_of_an_imported_copy_cannot_change_the_observed_mode() {
        let folder = tempfile::tempdir().unwrap();
        let dir = folder.path();
        let (mut file, event) = online();
        observe(dir, &event, || true).unwrap();
        file.match_data = LiveRounds::default().finish(Some(false), Some("GM_SINGLE_VERSUS_OFF"));
        let raw = file.to_bytes();
        let saved = crate::import(dir, &raw).unwrap();
        crate::sync(dir, false).unwrap();
        let target = crate::PlaybackTarget::new(dir.into(), saved.path(), &raw).unwrap();
        assert!(target.save(two_rounds(1), |_| true).unwrap());
        let rows = crate::sync(dir, true).unwrap().into_history();
        let data = rows[0].match_data.as_ref().unwrap();
        assert!(data.from_playback());
        assert_eq!(data.result(), Some((1, [2, 0])));
        assert_eq!(data.online(), Some(true));
        assert_eq!(data.mode(), event.checked_data().unwrap().mode());
    }

    #[test]
    fn changing_only_the_mode_on_an_old_copy_preserves_the_observed_score() {
        let folder = tempfile::tempdir().unwrap();
        let dir = folder.path();
        let (mut file, event) = online();
        observe(dir, &event, || true).unwrap();
        file.match_data = None;
        let raw = Mkxr::with_playback_score(&file.to_bytes(), two_rounds(1))
            .unwrap()
            .unwrap();
        let name = Path::new("other.mkxr");
        fs::write(dir.join(name), &raw).unwrap();
        let original = crate::sync(dir, false).unwrap().entries[0]
            .match_data
            .clone();
        let mut plan = crate::modes::Plan::default();
        plan.propose(
            name,
            &raw,
            "GM_PRIVATE_MATCH_ON_1V1",
            crate::modes::Source::Index,
        )
        .unwrap();
        let code = plan.code().unwrap();
        assert_eq!(plan.apply(dir, &code).unwrap(), 1);
        assert_eq!(
            crate::sync(dir, true).unwrap().entries[0].match_data,
            original
        );
        assert_eq!(crate::modes::undo(dir, &code).unwrap(), 1);
        assert_eq!(
            crate::sync(dir, true).unwrap().entries[0].match_data,
            original
        );
    }

    #[test]
    fn import_is_never_an_observation_and_rebuilding_from_files_cannot_infer_origin() {
        let home = tempfile::tempdir().unwrap();
        let other = tempfile::tempdir().unwrap();
        let folder = tempfile::tempdir().unwrap();
        let (home, dir) = (home.path(), folder.path());
        let (file, _) = online();
        let raw = file.to_bytes();
        let saved = crate::import_in(home, dir, &raw).unwrap();
        assert_eq!(fs::read(saved.path()).unwrap(), raw);
        assert!(!dir.join("archive.db").exists());
        for rebuild in [false, true] {
            let history = crate::sync_in(home, dir, rebuild).unwrap().into_history();
            assert_eq!(history.len(), 1);
            assert_eq!(history[0].origin, MatchOrigin::Imported);
        }
        let rebuilt = crate::sync_in(other.path(), dir, true)
            .unwrap()
            .into_history();
        assert_eq!(rebuilt[0].origin, MatchOrigin::File);
        assert!(matches!(
            crate::import_in(other.path(), dir, &raw).unwrap(),
            crate::Saved::Existing(_)
        ));
        assert_eq!(
            crate::sync_in(other.path(), dir, true).unwrap().entries[0].origin,
            MatchOrigin::File
        );
    }

    #[test]
    fn observation_wins_over_copies_even_if_cached_players_are_swapped() {
        for file_first in [true, false] {
            let folder = tempfile::tempdir().unwrap();
            let dir = folder.path();
            let (mut file, event) = online();
            file.meta.players.swap(0, 1);
            file.meta.saved_unix += 3600;
            file.meta.players[0].name = Some("Swapped".into());
            let raw = file.to_bytes();
            let add = || {
                let saved = crate::import(dir, &raw).unwrap();
                assert_eq!(fs::read(saved.path()).unwrap(), raw);
                fs::write(dir.join("duplicate.mkxr"), &raw).unwrap();
                crate::sync(dir, false).unwrap();
            };
            if file_first {
                add();
            }
            assert!(observe(dir, &event, || true).unwrap());
            if !file_first {
                add();
            }
            for rebuild in [false, true, false] {
                let rows = crate::sync(dir, rebuild).unwrap().into_history();
                assert_eq!(rows.len(), 1);
                assert_eq!(rows[0].origin, MatchOrigin::Observed);
                assert_eq!(rows[0].duplicates.len(), 1);
                assert_eq!(rows[0].meta.players, event.meta.players);
                assert_eq!(rows[0].meta.saved_unix, event.meta.saved_unix);
                let search = crate::search::SearchIndex::build(&rows).unwrap();
                assert!(search.players("Swapped").next().is_none());
                assert_eq!(
                    search
                        .select(&crate::search::Filters {
                            viewer: B,
                            outcome: 1,
                            ..Default::default()
                        })
                        .unwrap(),
                    [0]
                );
            }
        }
    }

    #[test]
    fn distinct_starts_reusing_one_slot_do_not_merge_or_reattach_the_recording() {
        let folder = tempfile::tempdir().unwrap();
        let dir = folder.path();
        let (file, mut event) = online();
        observe(dir, &event, || true).unwrap();
        crate::import(dir, &file.to_bytes()).unwrap();
        let first = crate::sync(dir, false).unwrap().entries[0].match_id;
        event.key.start += 1;
        event.meta.saved_unix += 60;
        event.meta.players.swap(0, 1);
        assert!(observe(dir, &event, || true).unwrap());
        assert!(!observe(dir, &event, || true).unwrap());
        assert!(matches!(
            crate::import(dir, &file.to_bytes()).unwrap(),
            crate::Saved::Existing(_)
        ));
        let rows = crate::sync(dir, true).unwrap().into_history();
        assert_eq!(rows.len(), 2);
        assert!(rows.iter().all(|e| e.origin == MatchOrigin::Observed));
        assert_eq!(rows[0].meta.players, event.meta.players);
        assert_eq!(rows[0].path(), None);
        assert_ne!(rows[0].match_id, first);
        assert_eq!(rows[1].match_id, first);
        assert!(rows[1].path().is_some());
    }

    #[test]
    fn profile_filters_survive_side_and_nickname_changes_removal_and_reimport() {
        use crate::search::{Filters, SearchIndex};
        let folder = tempfile::tempdir().unwrap();
        let away = tempfile::tempdir().unwrap();
        let dir = folder.path();
        let (file, mut event) = online();
        let raw = file.to_bytes();
        observe(dir, &event, || true).unwrap();
        let path = crate::import(dir, &raw).unwrap().path().to_owned();
        let id = crate::sync(dir, false).unwrap().entries[0].match_id;
        event.key.start += 1;
        event.fingerprint = None;
        event.meta.saved_unix += 60;
        event.meta.players.swap(0, 1);
        event.meta.players[1].name = Some("NewAlice".into());
        observe(dir, &event, || true).unwrap();
        event.key.start += 1;
        event.meta.saved_unix += 60;
        event.mtch = LiveRounds::default()
            .finish(Some(true), Some("GM_PLAYER_MATCH_ON_1V1"))
            .unwrap()
            .bytes()
            .to_vec();
        observe(dir, &event, || true).unwrap();
        let check = |folder: &Path, recorded: bool| {
            let rows = crate::sync_in(dir, folder, true).unwrap().into_history();
            assert_eq!(rows.len(), 3);
            assert_eq!(rows[2].match_id, id);
            let search = SearchIndex::build(&rows).unwrap();
            let results = |viewer, outcome| {
                search
                    .select(&Filters {
                        viewer,
                        outcome,
                        ..Default::default()
                    })
                    .unwrap()
            };
            assert_eq!(results(A, 1), [1]);
            assert_eq!(results(A, 2), [2]);
            assert_eq!(results(B, 1), [2]);
            assert_eq!(results(B, 2), [1]);
            assert_eq!(results(B, 5), [0]);
            assert!(results("76561198000000003", 1).is_empty());
            assert!(
                search
                    .select(&Filters {
                        viewer: "",
                        outcome: 1,
                        ..Default::default()
                    })
                    .is_err()
            );
            assert_eq!(
                search
                    .select(&Filters {
                        player: A,
                        ..Default::default()
                    })
                    .unwrap(),
                [0, 1, 2]
            );
            assert_eq!(
                search
                    .select(&Filters {
                        player: "NewAlice",
                        perspective: 3,
                        outcome: 1,
                        ..Default::default()
                    })
                    .unwrap(),
                [1]
            );
            let hints = search.players("NewAlice").collect::<Vec<_>>();
            assert_eq!(hints.len(), 1);
            assert_eq!(hints[0].matches, 3);
            assert_eq!(hints[0].names, ["NewAlice", "Alice"]);
            assert_eq!(
                search
                    .select(&Filters {
                        recorded: true,
                        ..Default::default()
                    })
                    .unwrap(),
                if recorded { vec![2] } else { vec![] }
            );
        };
        check(dir, true);
        check(away.path(), false);
        crate::Editor::open(dir, &path).unwrap().remove().unwrap();
        check(dir, false);
        crate::import(dir, &raw).unwrap();
        check(dir, true);
    }
    #[test]
    fn importing_a_playback_result_cannot_replace_the_observed_outcome() {
        for replace in [true, false] {
            let folder = tempfile::tempdir().unwrap();
            let dir = folder.path();
            let (mut file, event) = online();
            observe(dir, &event, || true).unwrap();
            file.match_data = None;
            let raw = file.to_bytes();
            let first = crate::import(dir, &raw).unwrap();
            let id = crate::sync(dir, false).unwrap().entries[0].match_id;
            if replace {
                fs::remove_file(first.path()).unwrap();
            }
            let mut r = LiveRounds::default();
            r.observe(1, 1, [1, 0], false);
            r.observe(2, 1, [2, 0], true);
            let scored = Mkxr::with_playback_score(&raw, r).unwrap().unwrap();
            let imported = crate::import(dir, &scored).unwrap();
            assert_eq!(imported.path(), first.path());
            assert_eq!(matches!(imported, crate::Saved::Added(_)), replace);
            let rows = crate::sync(dir, false).unwrap().into_history();
            assert_eq!(rows.len(), 1);
            assert_eq!(rows[0].match_id, id);
            assert_eq!(
                rows[0].match_data.as_ref().unwrap().result(),
                Some((2, [1, 2]))
            );
            assert_eq!(rows[0].origin, MatchOrigin::Observed);
        }
    }

    #[test]
    fn imported_players_and_score_never_fill_gaps_in_a_live_summary() {
        for file_first in [true, false] {
            let folder = tempfile::tempdir().unwrap();
            let dir = folder.path();
            let (file, mut event) = online();
            event.meta.players = Default::default();
            event.mtch = LiveRounds::default()
                .finish(Some(true), Some("GM_PLAYER_MATCH_ON_1V1"))
                .unwrap()
                .bytes()
                .to_vec();
            if file_first {
                crate::import(dir, &file.to_bytes()).unwrap();
            }
            observe(dir, &event, || true).unwrap();
            if !file_first {
                crate::import(dir, &file.to_bytes()).unwrap();
            }
            let rows = crate::sync(dir, true).unwrap().into_history();
            assert_eq!(rows[0].meta.players, event.meta.players);
            assert_eq!(rows[0].match_data.as_ref().unwrap().outcome(), 0);
            let index = crate::search::SearchIndex::build(&rows).unwrap();
            assert!(index.players("Alice").next().is_none());
        }
    }

    #[test]
    fn unavailable_history_preserves_the_file_without_inventing_provenance() {
        let folder = tempfile::tempdir().unwrap();
        let dir = folder.path();
        let invalid = dir.join("not-a-folder");
        fs::write(&invalid, b"unrelated").unwrap();
        let raw = online().0.to_bytes();
        let saved = crate::import_in(&invalid, dir, &raw).unwrap();
        assert_eq!(fs::read(saved.path()).unwrap(), raw);
        assert_eq!(fs::read(&invalid).unwrap(), b"unrelated");
        let list = crate::sync(dir, false).unwrap().into_history();
        assert_eq!(list.len(), 1);
        assert_eq!(list[0].origin, MatchOrigin::File);
    }
    #[test]
    fn owner_needs_unique_online_participation_and_first_receipt() {
        use mkx_record::history::SteamId;
        let temp = tempfile::tempdir().unwrap();
        let dir = temp.path();
        let (file, mut event) = online();
        let a = SteamId::try_from(A.parse::<u64>().unwrap()).unwrap();
        let b = SteamId::try_from(B.parse::<u64>().unwrap()).unwrap();
        event.mtch = LiveRounds::default()
            .finish(Some(true), Some("GM_PLAYER_MATCH_ON_1V1"))
            .unwrap()
            .bytes()
            .to_vec();
        event.owner = Some(a);
        event.fingerprint = None;
        assert!(observe(dir, &event, || true).unwrap());
        event.owner = Some(b);
        assert!(!observe(dir, &event, || true).unwrap());
        event.key.start += 1;
        event.meta.players.swap(0, 1);
        assert!(observe(dir, &event, || true).unwrap());
        for owner in [None, Some(SteamId::try_from(76561198000000003u64).unwrap())] {
            event.owner = owner;
            event.key.start += 1;
            assert!(observe(dir, &event, || true).unwrap());
        }
        event.owner = Some(a);
        event.meta.players[0] = event.meta.players[1].clone();
        event.key.start += 1;
        assert!(observe(dir, &event, || true).unwrap());
        event.meta.players = file.meta.players.clone();
        event.mtch = LiveRounds::default()
            .finish(Some(false), Some("GM_MULTI_VERSUS_OFF"))
            .unwrap()
            .bytes()
            .to_vec();
        event.key.start += 1;
        assert!(observe(dir, &event, || true).unwrap());
        let db = Connection::open(dir.join("archive.db")).unwrap();
        let observed=db.prepare("SELECT steam_id FROM observations LEFT JOIN profiles ON profile_id=profiles.id ORDER BY started").unwrap().query_map([],|r|r.get::<_,Option<i64>>(0)).unwrap().collect::<rusqlite::Result<Vec<_>>>().unwrap();
        assert_eq!(
            observed,
            [
                Some(a.get() as i64),
                Some(b.get() as i64),
                None,
                None,
                None,
                None
            ]
        );
        let raw = file.to_bytes();
        assert!(!String::from_utf8_lossy(&raw).contains("profile_id"));
        assert!(!String::from_utf8_lossy(&raw).contains("\"owner\""));
    }
}

#[cfg(all(test, windows))]
mod protected_tests;
