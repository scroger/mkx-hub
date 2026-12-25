//! Local accounts and observation ownership. File scans never populate these tables.
use crate::index::{Result, write};
use mkx_record::history::{GameProfile, SteamId};
use rusqlite::{Connection, params};
use std::path::Path;

pub(super) fn migrate(db: &Connection) -> Result<()> {
    // Version 4 created receipts lazily. Preserve every receipt and leave old owners unknown.
    db.execute_batch(
       "CREATE TABLE profiles (
            id INTEGER PRIMARY KEY,
            steam_id INTEGER NOT NULL UNIQUE,
            name TEXT,
            last_used INTEGER NOT NULL
        ) STRICT;
        CREATE TABLE IF NOT EXISTS observations (
            session BLOB NOT NULL CHECK(length(session)=16),
            started INTEGER NOT NULL,
            match_id INTEGER NOT NULL REFERENCES matches(id) ON DELETE RESTRICT,
            PRIMARY KEY(session,started)
        ) STRICT, WITHOUT ROWID;
        ALTER TABLE observations ADD COLUMN profile_id INTEGER REFERENCES profiles(id) ON DELETE RESTRICT;
        CREATE INDEX profile_matches ON observations(profile_id,match_id) WHERE profile_id IS NOT NULL;"
    )?;
    Ok(())
}

pub(super) fn upsert(db: &Connection, profile: &GameProfile, used: i64) -> Result<i64> {
    if !profile.valid() || used <= 0 {
        return Err("invalid profile".into());
    }
    Ok(db.query_row(
        "INSERT INTO profiles(steam_id,name,last_used) VALUES(?1,?2,?3)
        ON CONFLICT(steam_id) DO UPDATE SET
            name=CASE WHEN excluded.last_used>=last_used THEN coalesce(excluded.name,name)
                ELSE coalesce(name,excluded.name) END,
            last_used=max(last_used,excluded.last_used)
        RETURNING id",
        params![i64::try_from(profile.id.get())?, profile.name, used],
        |r| r.get(0),
    )?)
}

/// A new account can be confirmed before its first match.
pub fn confirm(
    home: &Path,
    profile: &GameProfile,
    used: i64,
    active: impl Fn() -> bool,
) -> Result<i64> {
    if !active() || !profile.valid() {
        return Err("invalid profile session".into());
    }
    write(home, |tx| {
        let id = upsert(tx, profile, used)?;
        if !active() {
            return Err("expired profile session".into());
        }
        Ok(id)
    })
}

/// A profile being viewed cannot grant ownership to new matches.
#[derive(Debug, Default)]
pub struct Selection {
    game: Option<SteamId>,
    manual: Option<SteamId>,
}

impl Selection {
    pub fn confirm(&mut self, current: Option<SteamId>) {
        if current.is_some() && self.game != current {
            self.manual = None;
        }
        self.game = current;
    }
    pub fn choose(&mut self, profile: Option<SteamId>) {
        self.manual = profile;
    }
    pub fn game(&self) -> Option<SteamId> {
        self.game
    }

    /// A signed-in, unknown Steam user must not silently inherit the previous profile.
    pub fn view(&self, steam: Option<SteamId>, recent_first: &[GameProfile]) -> Option<SteamId> {
        let selected = self
            .manual
            .or(self.game)
            .or(steam)
            .or_else(|| recent_first.first().map(|p| p.id))?;
        recent_first
            .iter()
            .any(|p| p.id == selected)
            .then_some(selected)
    }
}

/// Read profiles in last-used order from the launcher's local library only.
pub fn list(home: &Path) -> Result<Vec<GameProfile>> {
    write(home, |db| {
        let mut stmt =
            db.prepare("SELECT steam_id,name FROM profiles ORDER BY last_used DESC,id DESC")?;
        let mut rows = stmt.query([])?;
        let mut out = Vec::new();
        while let Some(row) = rows.next()? {
            let profile = GameProfile {
                id: SteamId::try_from(u64::try_from(row.get::<_, i64>(0)?)?)?,
                name: row.get(1)?,
            };
            if !profile.valid() {
                return Err("invalid profile".into());
            }
            out.push(profile)
        }
        Ok(out)
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    fn player(number: u64, name: &str) -> GameProfile {
        GameProfile {
            id: SteamId::try_from(0x0110_0001_0000_0000 + number).unwrap(),
            name: Some(name.into()),
        }
    }

    #[test]
    fn delayed_steam_manual_selection_and_reconnect_are_distinct() {
        let a = player(1, "A");
        let b = player(2, "B");
        let unknown = player(3, "B");
        let library = [a.clone(), b.clone()];
        let mut state = Selection::default();
        assert_eq!(state.view(None, &[]), None);
        assert_eq!(state.view(None, &library), Some(a.id));
        assert_eq!(state.view(Some(unknown.id), &library), None);
        assert_eq!(state.view(Some(b.id), &library), Some(b.id));
        assert_eq!(state.game(), None);
        state.confirm(Some(a.id));
        state.choose(Some(b.id));
        state.confirm(Some(a.id));
        assert_eq!(state.view(None, &library), Some(b.id));
        assert_eq!(state.game(), Some(a.id));
        state.confirm(None);
        assert_eq!(state.game(), None);
        for id in [b.id, a.id] {
            state.confirm(Some(id));
            assert_eq!(state.view(Some(unknown.id), &library), Some(id));
        }
    }

    #[test]
    fn account_before_first_match_rename_and_expired_update() {
        let temp = tempfile::tempdir().unwrap();
        let dir = temp.path();
        let a = player(1, "First");
        let b = player(2, "Second");
        let key = confirm(dir, &a, 10, || true).unwrap();
        assert_ne!(confirm(dir, &b, 11, || true).unwrap(), key);
        let renamed = player(1, "Renamed");
        assert_eq!(confirm(dir, &renamed, 12, || true).unwrap(), key);
        confirm(dir, &a, 9, || true).unwrap();
        let calls = std::cell::Cell::new(0);
        assert!(
            confirm(dir, &a, 13, || {
                calls.set(calls.get() + 1);
                calls.get() == 1
            })
            .is_err()
        );
        assert_eq!(list(dir).unwrap(), [renamed, b]);
        assert!(confirm(dir, &player(3, "\0"), 15, || true).is_err());
        assert_eq!(format!("{a:?}"), "GameProfile(<local>)");
    }

    #[test]
    fn library_move_preserves_profiles_without_seeding_other_libraries() {
        let temp = tempfile::tempdir().unwrap();
        let original = temp.path().join("original");
        let moved = temp.path().join("moved");
        std::fs::create_dir(&original).unwrap();
        let profile = player(7, "Player");
        confirm(&original, &profile, 1, || true).unwrap();
        std::fs::rename(&original, &moved).unwrap();
        std::fs::create_dir(&original).unwrap();
        assert!(list(&original).unwrap().is_empty());
        assert_eq!(list(&moved).unwrap(), [profile]);
    }

    #[test]
    fn v4_migration_preserves_receipts_and_unowned_rows_or_rolls_back() {
        for receipts in [false, true] {
            let temp = tempfile::tempdir().unwrap();
            let dir = temp.path();
            let db = Connection::open(dir.join("archive.db")).unwrap();
            db.execute_batch(
                "PRAGMA journal_mode=WAL;
              PRAGMA application_id=0x4d4b5852; PRAGMA user_version=4;
              CREATE TABLE matches(id INTEGER PRIMARY KEY);
              INSERT INTO matches VALUES(23);
              CREATE TABLE recordings(match_id INTEGER);
              INSERT INTO recordings VALUES(23);",
            )
            .unwrap();
            if receipts {
                db.execute_batch("CREATE TABLE observations(session BLOB,started INTEGER,match_id INTEGER,PRIMARY KEY(session,started)) STRICT, WITHOUT ROWID;
                  INSERT INTO observations VALUES(zeroblob(16),51,23);").unwrap();
            }
            assert!(write::<()>(dir, |_| Err("interrupted".into())).is_err());
            assert!(!db.table_exists(None, "profiles").unwrap());
            assert_eq!(
                db.query_row("PRAGMA user_version", [], |row| row.get::<_, i64>(0))
                    .unwrap(),
                4
            );
            assert!(list(dir).unwrap().is_empty());
            assert_eq!(
                db.query_row("SELECT match_id FROM recordings", [], |row| row
                    .get::<_, i64>(0))
                    .unwrap(),
                23
            );
            assert_eq!(
                db.query_row(
                    "SELECT count(*) FROM observations WHERE profile_id IS NULL AND match_id=23",
                    [],
                    |row| row.get::<_, i64>(0)
                )
                .unwrap(),
                i64::from(receipts)
            );
        }
    }
}
