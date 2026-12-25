//! Append-only evidence for the local match history. A signature attests to
//! what this installation observed, not to the result of a server-ranked game.
//! All operations use the caller's transaction, including the initial baseline.
use super::{Head, Result, Signer};
use mkx_record::match_data::MAX_V1_LEN;
use rusqlite::{Connection, Row, params, types::ValueRef};
use sha2::{Digest, Sha256};
use std::collections::HashMap;

type Hash = [u8; 32];

const BASELINE: u8 = 0;
const OBSERVED: u8 = 1;
const ADJUSTMENT: u8 = 2;
const INVALID: &str = "inconsistent match history";

// Every number in the signed format is fixed-width, little-endian. A NULL
// field has a distinct representation from an empty BLOB.
fn field(h: &mut Sha256, bytes: Option<&[u8]>) {
    if let Some(b) = bytes {
        h.update((b.len() as u32).to_le_bytes());
        h.update(b);
    } else {
        h.update(u32::MAX.to_le_bytes());
    }
}

fn blob<'a>(row: &'a Row<'_>, index: usize, max: usize) -> Result<Option<&'a [u8]>> {
    match row.get_ref(index)? {
        ValueRef::Null => Ok(None),
        ValueRef::Blob(b) if b.len() <= max => Ok(Some(b)),
        _ => Err(INVALID.into()),
    }
}

// Use SQL bounds as well as Rust bounds: never return a giant cell from
// SQLite. Integer -1 is an invalid BLOB, different from a legitimate NULL.
const MATCH: &str = "
    SELECT m.id, m.saved, m.game_len,
           CASE WHEN length(m.game_hash)>32 THEN -1 ELSE m.game_hash END,
           CASE WHEN length(m.meta)>16384 THEN -1 ELSE m.meta END,
           CASE WHEN length(m.mtch)>?1 THEN -1 ELSE m.mtch END,
           CASE WHEN length(o.session)>16 THEN -1 ELSE o.session END,
           o.started, o.profile_id, p.steam_id
      FROM matches m
 LEFT JOIN observations o ON o.match_id=m.id
 LEFT JOIN profiles p ON p.id=o.profile_id
     WHERE m.origin='live'";

#[derive(Clone, Copy)]
struct Fact<'a> {
    id: i64,
    subject: Hash,
    mtch: Option<&'a [u8]>,
}

impl<'a> Fact<'a> {
    fn read(row: &'a Row<'_>, new: bool) -> Result<Self> {
        let id = row.get::<_, i64>(0)?;
        let saved = row.get::<_, i64>(1)?;
        let size = row.get::<_, u32>(2)?;
        let game = blob(row, 3, 32)?;
        let meta = blob(row, 4, 16384)?.ok_or(INVALID)?;
        let mtch = blob(row, 5, MAX_V1_LEN)?;
        let session = blob(row, 6, 16)?;
        let start = row.get::<_, Option<i64>>(7)?;
        let profile = row.get::<_, Option<i64>>(8)?;
        let owner = row.get::<_, Option<i64>>(9)?;
        if id <= 0
            || game.is_some_and(|b| b.len() != 32)
            || session.is_some_and(|b| b.len() != 16)
            || session.is_some() != start.is_some()
            || profile.is_some() != owner.is_some()
            || (new && (session.is_none() || mtch.is_none()))
        {
            return Err(INVALID.into());
        }

        // Hash the stored event metadata, including both slots. A profile's
        // current display name, file locations and stars are mutable and
        // deliberately not used here. m.origin is fixed by the SELECT above.
        let mut h = Sha256::new();
        h.update(b"MKX Hub/live/v1\0");
        h.update(id.to_le_bytes());
        h.update(saved.to_le_bytes());
        h.update(size.to_le_bytes());
        field(&mut h, game);
        field(&mut h, Some(meta));
        field(&mut h, session);
        if let Some(start) = start {
            h.update(start.to_le_bytes());
        }
        h.update([u8::from(owner.is_some())]);
        if let (Some(profile), Some(owner)) = (profile, owner) {
            h.update(profile.to_le_bytes());
            h.update(owner.to_le_bytes());
        }
        Ok(Self {
            id,
            subject: h.finalize().into(),
            mtch,
        })
    }

    fn digest(self) -> Hash {
        let mut h = Sha256::new();
        h.update(b"MKX Hub/result/v1\0");
        h.update(self.subject);
        field(&mut h, self.mtch);
        h.finalize().into()
    }
}

// Each pre-existing match contributes to the baseline once. No pre-existing
// event is labelled OBSERVED by the migration. Some v4 rows had no receipt.
fn baseline(tx: &Connection, mut visit: impl FnMut(i64, Hash) -> Result<()>) -> Result<Hash> {
    let mut h = Sha256::new();
    h.update(b"MKX Hub/legacy/v1\0");
    let mut query = tx.prepare(
        "SELECT match_id, CASE WHEN length(digest)=32 THEN digest END
         FROM history_legacy ORDER BY match_id",
    )?;
    let mut rows = query.query([])?;
    while let Some(row) = rows.next()? {
        let id: i64 = row.get(0)?;
        let digest: Hash = row.get(1)?;
        h.update(id.to_le_bytes());
        h.update(digest);
        visit(id, digest)?;
    }
    Ok(h.finalize().into())
}

const ENTRIES: &str = "
    SELECT seq, kind, match_id, CASE WHEN length(subject)=32 THEN subject END,
           CASE WHEN length(mtch)>?1 THEN -1 ELSE mtch END,
           CASE WHEN length(previous)=32 THEN previous END,
           CASE WHEN length(signature)=64 THEN signature END
      FROM history_journal";

struct Entry<'a> {
    seq: i64,
    kind: u8,
    fact: Fact<'a>,
    previous: Hash,
    signature: [u8; 64],
}

impl<'a> Entry<'a> {
    fn read(row: &'a Row<'_>) -> Result<Self> {
        let seq: i64 = row.get(0)?;
        let kind: u8 = row.get(1)?;
        let id: i64 = row.get(2)?;
        let mtch = blob(row, 4, MAX_V1_LEN)?;
        if !matches!(
            (seq, kind, id),
            (1, BASELINE, 0) | (2.., OBSERVED | ADJUSTMENT, 1..)
        ) || (kind == BASELINE && mtch.is_some())
            || (kind == OBSERVED && mtch.is_none())
        {
            return Err(INVALID.into());
        }
        Ok(Self {
            seq,
            kind,
            fact: Fact {
                id,
                subject: row.get(3)?,
                mtch,
            },
            previous: row.get(5)?,
            signature: row.get(6)?,
        })
    }

    // Include the predecessor and the kind so that a later library correction
    // can never stand in for the original live event. Keep the original result
    // bytes in the journal to allow independent verification after a correction.
    fn content(&self) -> Hash {
        let mut h = Sha256::new();
        h.update(b"MKX Hub/entry/v1\0");
        h.update(self.seq.to_le_bytes());
        h.update(self.previous);
        h.update([self.kind]);
        h.update(self.fact.id.to_le_bytes());
        h.update(self.fact.digest());
        h.finalize().into()
    }

    fn head(&self, content: Hash) -> Head {
        let mut h = Sha256::new();
        h.update(b"MKX Hub/head/v1\0");
        h.update(content);
        h.update(self.signature);
        Head {
            seq: self.seq,
            hash: h.finalize().into(),
        }
    }
}

fn message(public: &[u8; 64], content: Hash) -> Hash {
    let mut h = Sha256::new();
    h.update(b"MKX Hub/sign/v1\0");
    h.update(public);
    h.update(content);
    h.finalize().into()
}

pub(super) fn tip(tx: &Connection) -> Result<Head> {
    checked_tip(tx, None)
}

fn checked_tip(tx: &Connection, key: Option<&dyn Signer>) -> Result<Head> {
    let mut query = tx.prepare_cached(&format!("{ENTRIES} ORDER BY seq DESC LIMIT 1"))?;
    let mut rows = query.query([MAX_V1_LEN as i64])?;
    let entry = Entry::read(rows.next()?.ok_or(INVALID)?)?;
    let content = entry.content();
    if let Some(key) = key
        && !key.verify(&message(&key.public(), content), &entry.signature)
    {
        return Err(INVALID.into());
    }
    Ok(entry.head(content))
}

fn append(
    tx: &Connection,
    key: &dyn Signer,
    previous: Head,
    kind: u8,
    fact: Fact<'_>,
) -> Result<Head> {
    let mut entry = Entry {
        seq: previous.seq.checked_add(1).ok_or(INVALID)?,
        kind,
        fact,
        previous: previous.hash,
        signature: [0; 64],
    };
    let content = entry.content();
    entry.signature = key.sign(&message(&key.public(), content))?;
    let n = tx.execute(
        "INSERT INTO history_journal(seq,kind,match_id,subject,mtch,previous,signature)
         VALUES(?1,?2,?3,?4,?5,?6,?7)",
        params![
            entry.seq,
            kind,
            fact.id,
            fact.subject,
            fact.mtch,
            previous.hash,
            entry.signature
        ],
    )?;
    let head = entry.head(content);
    if n != 1 || tip(tx)? != head {
        return Err(INVALID.into());
    }
    Ok(head)
}

pub(super) fn initialize(tx: &Connection, key: &dyn Signer) -> Result<Head> {
    tx.execute_batch(
        "CREATE TABLE history_legacy(
             match_id INTEGER PRIMARY KEY,
             digest BLOB NOT NULL CHECK(length(digest)=32)
         ) STRICT;
         CREATE TABLE history_journal(
             seq INTEGER PRIMARY KEY CHECK(seq>0),
             kind INTEGER NOT NULL CHECK(kind BETWEEN 0 AND 2),
             match_id INTEGER NOT NULL,
             subject BLOB NOT NULL CHECK(length(subject)=32),
             mtch BLOB,
             previous BLOB NOT NULL CHECK(length(previous)=32),
             signature BLOB NOT NULL CHECK(length(signature)=64)
         ) STRICT;
         CREATE INDEX history_subject ON history_journal(match_id,seq);
         CREATE INDEX history_observation ON observations(match_id);",
    )?;
    check_receipts(tx)?;
    let mut select = tx.prepare(&format!("{MATCH} ORDER BY m.id"))?;
    let mut insert = tx.prepare("INSERT INTO history_legacy(match_id,digest) VALUES(?1,?2)")?;
    let mut rows = select.query([MAX_V1_LEN as i64])?;
    while let Some(row) = rows.next()? {
        let fact = Fact::read(row, false)?;
        insert.execute(params![fact.id, fact.digest()])?;
    }
    let subject = baseline(tx, |_, _| Ok(()))?;
    append(
        tx,
        key,
        Head::default(),
        BASELINE,
        Fact {
            id: 0,
            subject,
            mtch: None,
        },
    )
}

// A receipt referencing a missing or imported match cannot be seen in MATCH.
fn check_receipts(tx: &Connection) -> Result<()> {
    if tx
        .prepare(
            "SELECT 1 FROM observations o LEFT JOIN matches m ON m.id=o.match_id
             WHERE m.origin IS NOT 'live' LIMIT 1",
        )?
        .exists([])?
    {
        return Err(INVALID.into());
    }
    Ok(())
}

pub(super) fn verify(tx: &Connection, key: &dyn Signer, anchor: Head) -> Result<Head> {
    let mut states = HashMap::new();
    let legacy = baseline(tx, |id, digest| {
        states.try_reserve(1)?;
        if states.insert(id, digest).is_some() {
            return Err(INVALID.into());
        }
        Ok(())
    })?;
    let public = key.public();
    let mut head = Head::default();
    let mut query = tx.prepare(&format!("{ENTRIES} ORDER BY seq"))?;
    let mut rows = query.query([MAX_V1_LEN as i64])?;
    while let Some(row) = rows.next()? {
        let entry = Entry::read(row)?;
        if entry.seq != head.seq.checked_add(1).ok_or(INVALID)? || entry.previous != head.hash {
            return Err(INVALID.into());
        }
        let content = entry.content();
        head = entry.head(content);
        // The protected anchor commits to all earlier signatures as well as
        // their messages. Recompute the whole chain but perform public-key
        // verification only at the anchor and after it (all entries if new).
        if (head.seq == anchor.seq && head != anchor)
            || (head.seq >= anchor.seq && !key.verify(&message(&public, content), &entry.signature))
        {
            return Err(INVALID.into());
        }
        if entry.kind == BASELINE {
            if entry.fact.subject != legacy {
                return Err(INVALID.into());
            }
        } else {
            states.try_reserve(1)?;
            let replaced = states.insert(entry.fact.id, entry.fact.digest()).is_some();
            if replaced != (entry.kind == ADJUSTMENT) {
                return Err(INVALID.into());
            }
        }
    }
    if head.seq == 0 || head.seq < anchor.seq || (anchor.seq <= 0 && anchor != Head::default()) {
        return Err(INVALID.into());
    }
    check_receipts(tx)?;
    let mut select = tx.prepare(&format!("{MATCH} ORDER BY m.id"))?;
    let mut rows = select.query([MAX_V1_LEN as i64])?;
    while let Some(row) = rows.next()? {
        let fact = Fact::read(row, false)?;
        if states.remove(&fact.id) != Some(fact.digest()) {
            return Err(INVALID.into());
        }
    }
    if !states.is_empty() {
        return Err(INVALID.into());
    }
    Ok(head)
}

enum Change<'a> {
    Record,
    Correct { previous: Option<&'a [u8]> },
}

fn store(
    tx: &Connection,
    key: &dyn Signer,
    expected: Head,
    id: i64,
    change: Change<'_>,
) -> Result<Head> {
    if checked_tip(tx, Some(key))? != expected {
        return Err(INVALID.into());
    }
    let mut statement = tx.prepare_cached(&format!("{MATCH} AND m.id=?2 LIMIT 2"))?;
    let mut rows = statement.query(params![MAX_V1_LEN as i64, id])?;
    let fact = Fact::read(
        rows.next()?.ok_or(INVALID)?,
        matches!(change, Change::Record),
    )?;
    let mut journal = tx.prepare_cached(&format!(
        "{ENTRIES} WHERE match_id=?2 ORDER BY seq DESC LIMIT 1"
    ))?;
    let mut prior = journal.query(params![MAX_V1_LEN as i64, id])?;
    let prior = match prior.next()? {
        Some(row) => {
            let item = Entry::read(row)?;
            if !key.verify(&message(&key.public(), item.content()), &item.signature) {
                return Err(INVALID.into());
            }
            Some(item.fact.digest())
        }
        None => {
            use rusqlite::OptionalExtension;
            tx.query_row(
                "SELECT CASE WHEN length(digest)=32 THEN digest END
                 FROM history_legacy WHERE match_id=?1",
                [id],
                |r| r.get(0),
            )
            .optional()?
        }
    };
    let kind = match change {
        Change::Record if prior.is_none() => OBSERVED,
        Change::Correct { previous: mtch } if prior == Some(Fact { mtch, ..fact }.digest()) => {
            if mtch == fact.mtch {
                return Ok(expected);
            }
            ADJUSTMENT
        }
        _ => return Err(INVALID.into()),
    };
    let subject = fact.subject;
    let mtch = fact.mtch.map(<[u8]>::to_vec);
    if rows.next()?.is_some() {
        return Err(INVALID.into());
    }
    append(
        tx,
        key,
        expected,
        kind,
        Fact {
            id,
            subject,
            mtch: mtch.as_deref(),
        },
    )
}

pub(super) fn record(tx: &Connection, key: &dyn Signer, expected: Head, id: i64) -> Result<Head> {
    store(tx, key, expected, id, Change::Record)
}

/// The caller changed only mtch. Reject a change to any other attested field
/// and never replace the original event, even when it had no result.
pub(super) fn correct(
    tx: &Connection,
    key: &dyn Signer,
    expected: Head,
    id: i64,
    old_mtch: Option<&[u8]>,
) -> Result<Head> {
    if old_mtch.is_some_and(|b| b.len() > MAX_V1_LEN) {
        return Err(INVALID.into());
    }
    store(
        tx,
        key,
        expected,
        id,
        Change::Correct { previous: old_mtch },
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io;

    // Fixed test tokens only. Production keys and signatures are exercised
    // separately with the platform provider.
    struct Stub(u8);

    impl Signer for Stub {
        fn public(&self) -> [u8; 64] {
            [self.0; 64]
        }
        fn sign(&self, digest: &Hash) -> io::Result<[u8; 64]> {
            let mut token = [self.0; 64];
            token[..32].copy_from_slice(digest);
            Ok(token)
        }
        fn verify(&self, digest: &Hash, signature: &[u8; 64]) -> bool {
            self.sign(digest).unwrap() == *signature
        }
    }

    fn db() -> Connection {
        let c = Connection::open_in_memory().unwrap();
        c.execute_batch(
            "CREATE TABLE profiles(id INTEGER PRIMARY KEY,steam_id INTEGER,name TEXT);
             CREATE TABLE observations(session BLOB,started INTEGER,match_id INTEGER,profile_id INTEGER);
             CREATE TABLE matches(id INTEGER PRIMARY KEY,game_hash BLOB,game_len INTEGER,saved INTEGER,meta BLOB,mtch BLOB,origin TEXT);
             INSERT INTO profiles VALUES (1,76561198000000000,'Frost');
             INSERT INTO matches VALUES(1,NULL,0,10,x'01',NULL,'live');
             INSERT INTO matches VALUES(2,zeroblob(32),29,20,x'02',x'66','file');",
        )
        .unwrap();
        c
    }

    fn new_observation(c: &Connection) {
        c.execute_batch(
            "INSERT INTO matches VALUES(3,zeroblob(32),30,30,x'03',x'11','live');
             INSERT INTO observations VALUES(zeroblob(16),400,3,1);",
        )
        .unwrap();
    }

    #[test]
    fn legacy_snapshot_and_replay_corrections_never_become_live_observations() -> Result<()> {
        let c = db();
        let k = Stub(1);
        assert!(tip(&c).is_err());
        let root = initialize(&c, &k)?;
        assert_eq!(verify(&c, &k, Head::default())?, root);
        assert!(initialize(&c, &k).is_err());
        assert!(record(&c, &k, root, 1).is_err());
        assert!(record(&c, &k, root, 2).is_err());
        c.execute("UPDATE matches SET mtch=x'12' WHERE id=1", [])?;
        let first = correct(&c, &k, root, 1, None)?;
        new_observation(&c);
        assert!(record(&c, &k, root, 3).is_err());
        assert!(record(&c, &Stub(2), first, 3).is_err());
        assert_eq!(tip(&c)?, first);
        let h = record(&c, &k, first, 3)?;
        assert!(record(&c, &k, h, 3).is_err());
        assert_eq!(verify(&c, &k, root)?, h);
        c.execute("UPDATE matches SET mtch=x'21' WHERE id=3", [])?;
        assert!(correct(&c, &k, h, 3, Some(&[0x01])).is_err());
        let end = correct(&c, &k, h, 3, Some(&[0x11]))?;
        assert_eq!(correct(&c, &k, end, 3, Some(&[0x21]))?, end);
        c.execute("UPDATE profiles SET name='New nickname'", [])?;
        c.execute("DELETE FROM matches WHERE id=2", [])?;
        assert_eq!(verify(&c, &k, end)?, end);
        assert_eq!(verify(&c, &k, Head::default())?, end);
        assert_eq!(
            c.query_row(
                "SELECT group_concat(kind,'') FROM (SELECT kind FROM history_journal ORDER BY seq)",
                [],
                |r| r.get::<_, String>(0)
            )?,
            "0212"
        );
        assert_eq!(
            c.query_row("SELECT mtch FROM history_journal WHERE kind=1", [], |r| r
                .get::<_, Vec<
                u8,
            >>(
                0
            ))?,
            [0x11]
        );
        Ok(())
    }

    #[test]
    fn checks_all_live_fields_omissions_additions_and_rollbacks() -> Result<()> {
        let c = db();
        let k = Stub(1);
        let root = initialize(&c, &k)?;
        new_observation(&c);
        let h = record(&c, &k, root, 3)?;
        c.execute(
            "INSERT INTO matches VALUES(4,NULL,0,40,x'04',x'04','live')",
            [],
        )?;
        c.execute(
            "INSERT INTO observations VALUES(zeroblob(16),500,4,NULL)",
            [],
        )?;
        let end = record(&c, &k, h, 4)?;
        assert_eq!(tip(&c)?, end);
        assert_eq!(verify(&c, &k, h)?, end);
        assert!(verify(&c, &Stub(2), end).is_err());
        assert!(
            verify(
                &c,
                &k,
                Head {
                    seq: h.seq,
                    hash: [9; 32]
                }
            )
            .is_err()
        );

        for tamper in [
            "UPDATE matches SET game_hash=zeroblob(32) WHERE id=4",
            "UPDATE matches SET game_len=1 WHERE id=3",
            "UPDATE matches SET saved=saved+1 WHERE id=3",
            "UPDATE matches SET origin='file' WHERE id=3",
            "UPDATE matches SET origin='live' WHERE id=2",
            "UPDATE matches SET meta=x'11' WHERE id=3",
            "UPDATE matches SET mtch=x'22' WHERE id=3",
            "UPDATE matches SET mtch=x'' WHERE id=1",
            "UPDATE observations SET profile_id=NULL WHERE match_id=3",
            "UPDATE observations SET profile_id=1 WHERE match_id=4",
            "UPDATE observations SET session=randomblob(16) WHERE match_id=3",
            "UPDATE observations SET started=300 WHERE match_id=3",
            "UPDATE profiles SET steam_id=steam_id+1",
            "DELETE FROM profiles",
            "DELETE FROM observations WHERE match_id=3",
            "DELETE FROM matches WHERE id=3",
            "DELETE FROM matches WHERE id=1",
            "DELETE FROM history_legacy",
            "DELETE FROM history_journal WHERE seq=2",
            "UPDATE history_journal SET seq=4 WHERE seq=2",
            "UPDATE history_journal SET previous=zeroblob(32) WHERE seq=2",
            "UPDATE history_journal SET signature=zeroblob(64) WHERE seq=2",
            "UPDATE history_journal SET mtch=x'22' WHERE seq=2",
            "UPDATE history_journal SET kind=2 WHERE seq=2",
            "INSERT INTO observations VALUES(zeroblob(16),410,2,NULL)",
            "INSERT INTO observations VALUES(zeroblob(16),411,3,1)",
            "INSERT INTO observations VALUES(zeroblob(16),412,8,NULL)",
        ] {
            c.execute_batch("SAVEPOINT change")?;
            c.execute(tamper, [])?;
            assert!(verify(&c, &k, end).is_err(), "{tamper}");
            assert!(verify(&c, &k, Head::default()).is_err(), "{tamper}");
            c.execute_batch("ROLLBACK TO change; RELEASE change")?;
        }
        assert_eq!(verify(&c, &k, end)?, end);
        c.execute_batch(
            "DELETE FROM observations WHERE match_id=4;
             DELETE FROM matches WHERE id=4;
             DELETE FROM history_journal WHERE seq=3;",
        )?;
        assert_eq!(verify(&c, &k, root)?, h);
        assert!(verify(&c, &k, end).is_err());
        Ok(())
    }

    #[test]
    fn cannot_sign_over_changed_meta_or_outsize_rows() -> Result<()> {
        let c = db();
        let k = Stub(1);
        let root = initialize(&c, &k)?;
        new_observation(&c);
        for tamper in [
            "UPDATE matches SET meta=zeroblob(16385) WHERE id=3",
            "UPDATE matches SET mtch=zeroblob(65536) WHERE id=3",
            "UPDATE observations SET session=zeroblob(17)",
            "UPDATE matches SET game_hash=zeroblob(33) WHERE id=3",
        ] {
            c.execute_batch("SAVEPOINT change")?;
            c.execute(tamper, [])?;
            assert!(record(&c, &k, root, 3).is_err());
            c.execute_batch("ROLLBACK TO change; RELEASE change")?;
        }
        let entry = record(&c, &k, root, 3)?;
        c.execute("UPDATE matches SET meta=x'99',mtch=x'77' WHERE id=3", [])?;
        assert!(correct(&c, &k, entry, 3, Some(&[0x11])).is_err());
        assert_eq!(tip(&c)?, entry);
        Ok(())
    }
}
