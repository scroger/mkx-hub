//! Exercise the real desktop path, including DPAPI, SQLite WAL, and profile
//! statistics. The registered installation lives only in this test process.
use super::tests::{online, two_rounds};
use crate::{HistoryProblem, PlaybackTarget, history_problem, observe, sync};
use mkx_record::history::SteamId;
use rusqlite::Connection;
use std::fs;

#[test]
fn encrypted_observations_and_recovery() {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().join("records");
    let path = home.join("archive.db");
    let key = home.join("archive.db.key");
    let anchor = dir.path().join("history.checkpoint");
    let (mut file, mut event) = online();
    event.owner = Some(SteamId::try_from(76561198000000001).unwrap());
    // Simulate an existing unencrypted v5 archive, including a match without a file.
    let mut legacy = event.clone();
    legacy.key.start -= 1;
    legacy.fingerprint = None;
    observe(&home, &legacy, || true).unwrap();
    Connection::open(&path)
        .unwrap()
        .pragma_update(None, "user_version", 5)
        .unwrap();
    assert!(fs::read(&path).unwrap().starts_with(b"SQLite format 3"));
    crate::protect_history(home.clone());
    let check = || sync(&home, true).unwrap().into_history();
    assert_eq!(check().len(), 1);
    assert_eq!(history_problem(), None);
    assert!(key.is_file() && anchor.is_file());
    let open = || crate::integrity::open_read(&home).unwrap();
    let head = || {
        open()
            .query_row("SELECT max(seq) FROM history_journal", [], |r| {
                r.get::<_, i64>(0)
            })
            .unwrap()
    };
    assert_eq!(head(), 1);
    let sealed = fs::read(&path).unwrap();
    assert!(!sealed.starts_with(b"SQLite format 3"));
    assert!(!sealed.windows(5).any(|s| s == b"Alice"));
    assert!(
        Connection::open(&path)
            .unwrap()
            .query_row("SELECT count(*) FROM matches", [], |r| r.get::<_, i64>(0))
            .is_err()
    );

    let first_marker = fs::read(&anchor).unwrap();
    file.match_data = Some(
        two_rounds(1)
            .finish(Some(true), Some("GM_PLAYER_MATCH_ON_1V1"))
            .unwrap(),
    );
    event.mtch = file.match_data.as_ref().unwrap().bytes().to_vec();
    let recording = home.join("new.mkxr");
    let raw = file.to_bytes();
    fs::write(&recording, &raw).unwrap();
    assert!(observe(&home, &event, || true).unwrap());
    assert!(!observe(&home, &event, || true).unwrap());
    assert_eq!(head(), 2);
    assert_eq!(check().len(), 2);
    assert_eq!(history_problem(), None);

    // Loss of power between the SQLite commit and the marker replacement.
    fs::write(&anchor, &first_marker).unwrap();
    assert_eq!(check().len(), 2);
    assert_ne!(fs::read(&anchor).unwrap(), first_marker);
    assert_eq!(history_problem(), None);

    // A replay correction gets a separate entry. Toggling a star does not.
    let target = PlaybackTarget::new(home.clone(), &recording, &raw).unwrap();
    assert!(target.save(two_rounds(2), |_| true).unwrap());
    assert_eq!(check().len(), 2);
    assert_eq!(head(), 3);
    crate::Editor::open(&home, &recording)
        .unwrap()
        .save(true)
        .unwrap();
    check();
    assert_eq!(head(), 3);
    assert_eq!(history_problem(), None);

    let latest = fs::read(&path).unwrap();
    let last_marker = fs::read(&anchor).unwrap();
    // An older but perfectly valid encrypted database cannot move the marker back.
    fs::write(&path, &sealed).unwrap();
    assert!(!check().is_empty());
    assert_eq!(history_problem(), Some(HistoryProblem::Integrity));
    assert_eq!(fs::read(&anchor).unwrap(), last_marker);
    fs::write(&path, &latest).unwrap();
    check();
    assert_eq!(history_problem(), None);

    // Even an internally consistent edit with a valid page MAC is detected.
    open()
        .execute(
            "UPDATE observations SET profile_id=NULL WHERE started=?1",
            [event.key.start],
        )
        .unwrap();
    assert_eq!(check().len(), 2);
    assert_eq!(history_problem(), Some(HistoryProblem::Integrity));
    sync(&home, false).unwrap();
    assert_eq!(history_problem(), Some(HistoryProblem::Integrity));
    assert_eq!(fs::read(&anchor).unwrap(), last_marker);
    fs::write(&path, &latest).unwrap();
    check();
    assert_eq!(history_problem(), None);

    // Wrong credentials and a damaged first page must not trigger the plain
    // SQLite 'move damaged DB and rebuild' path.
    let key_bytes = fs::read(&key).unwrap();
    fs::remove_file(&key).unwrap();
    let unchanged = fs::read(&path).unwrap();
    assert!(sync(&home, false).is_err());
    assert_eq!(fs::read(&path).unwrap(), unchanged);
    assert!(!key.exists());
    fs::write(&key, &key_bytes).unwrap();
    let mut broken = unchanged;
    broken[127] ^= 1;
    fs::write(&path, &broken).unwrap();
    assert!(sync(&home, true).is_err());
    assert_eq!(fs::read(&path).unwrap(), broken);
    assert_eq!(fs::read(&key).unwrap(), key_bytes);
    assert_eq!(fs::read(&anchor).unwrap(), last_marker);
}
