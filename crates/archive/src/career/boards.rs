//! Each mode retains its own last successful response and timestamp.
use super::{Refresh, Result, SteamId, ensure_snapshots, index};
use mkx_record::career::boards::{Board, Readings, Standing};
use rusqlite::params;
use std::{collections::BTreeMap, path::Path};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Snapshot {
    pub owner: SteamId,
    pub updated: i64,
    pub standing: Standing,
}

/// The caller verifies the session generation as well as the current account.
/// Nothing is written for missing modes, unconfirmed owners or cancelled requests.
pub fn publish(
    home: &Path,
    owner: SteamId,
    readings: &Readings,
    now: i64,
    active: impl Fn() -> bool,
) -> Result<Refresh> {
    if owner != readings.owner() || !active() {
        return Ok(Refresh::Superseded);
    }
    if now <= 0 {
        return Err("invalid snapshot timestamp".into());
    }
    let rows = readings
        .rows()
        .iter()
        .filter(|(_, row)| row.valid())
        .map(|(board, row)| Ok((board.name(), serde_json::to_vec(row)?)))
        .collect::<Result<Vec<_>>>()?;
    if rows.is_empty() {
        return Ok(Refresh::Unavailable);
    }
    let status = index::write(home, |db| {
        ensure_snapshots(db)?;
        let mut stmt = db.prepare(
            "INSERT INTO career_snapshots(profile_id,source,slot,updated,payload)
            SELECT id,?2,'',?3,?4 FROM profiles WHERE steam_id=?1
            ON CONFLICT(profile_id,source) DO UPDATE SET
              updated=excluded.updated,payload=excluded.payload
            WHERE excluded.updated>updated",
        )?;
        let mut count = 0;
        for (name, payload) in rows {
            count += stmt.execute(params![i64::try_from(owner.get())?, name, now, payload])?;
        }
        if !active() {
            return Err("superseded leaderboard results".into());
        }
        Ok(if count == 0 {
            Refresh::Unchanged
        } else {
            Refresh::Updated
        })
    });
    if !active() {
        return Ok(Refresh::Superseded);
    }
    status
}

pub fn cached(home: &Path, owner: SteamId) -> Result<BTreeMap<Board, Snapshot>> {
    index::read(home, |db| {
        let mut results = BTreeMap::new();
        if !db.table_exists(None, "career_snapshots")? {
            return Ok(results);
        }
        let mut stmt = db.prepare(
            "SELECT s.source,s.updated,s.payload FROM career_snapshots s
             JOIN profiles p ON p.id=s.profile_id
             WHERE p.steam_id=?1 AND s.slot='' AND s.updated>0
             AND length(s.source)<=32 AND length(s.payload)<=512",
        )?;
        let mut rows = stmt.query([i64::try_from(owner.get())?])?;
        while let Some(row) = rows.next()? {
            let name = row.get_ref(0)?.as_bytes()?;
            let Some(board) = Board::ALL.into_iter().find(|b| b.name().as_bytes() == name) else {
                continue;
            };
            let Ok(standing) = serde_json::from_slice::<Standing>(row.get_ref(2)?.as_blob()?)
            else {
                continue;
            };
            if standing.valid() {
                results.insert(
                    board,
                    Snapshot {
                        owner,
                        updated: row.get(1)?,
                        standing,
                    },
                );
            }
        }
        Ok(results)
    })
}
