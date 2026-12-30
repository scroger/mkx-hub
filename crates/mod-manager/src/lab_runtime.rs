//! Session artifacts created by the original Frame Lab loader and core.
//! Capture never changes the game. Only the exact known core bytes can be
//! returned to a previously occupied DLL slot. No DLL is loaded by the hub.
use crate::{
    Kind,
    catalog::{self, Recipe},
    files::{self, invalid},
    install,
};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    io::{self, ErrorKind, Read},
    path::{Path, PathBuf},
};
use tempfile::NamedTempFile;

const DATA: [&str; 5] = [
    "MKXFrameLab.log",
    "MKXFrameLab_loader.log",
    "MKXFrameLab_layout.ini",
    "MKXFrameLab_movecache.txt",
    "MKXFrameLab_movelist.txt",
];
const MAX_DATA: u64 = 64 << 20;
const MAX_LIVE: usize = 128;
const MAX_RECORD: u64 = 64 << 10;
const CORE: &str = "Binaries/Retail/MKXFrameLab_core.dll";

#[derive(Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
struct Stamp {
    len: u64,
    sha: String,
}

type Inventory = BTreeMap<String, Stamp>;

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Plan {
    version: u8,
    game: String,
    id: String,
    // Binds the rollback inventory to this specific activation, even if
    // this installation has no pre-existing files on successive launches.
    session: String,
    files: Inventory,
}

fn ready(idle: &impl Fn() -> bool) -> io::Result<()> {
    if idle() {
        Ok(())
    } else {
        Err(ErrorKind::WouldBlock.into())
    }
}

fn hash(bytes: &[u8]) -> String {
    files::digest(&Sha256::digest(bytes))
}

fn checked_name(name: &str) -> bool {
    // Match the exact decimal format of the loader, not its broad cleanup
    // wildcard. Reject alternate spellings, path separators and ADS syntax.
    let Some(parts) = name
        .strip_prefix("MKXFrameLab_core.live")
        .and_then(|v| v.strip_suffix(".dll"))
    else {
        return false;
    };
    let Some((generation, ticks)) = parts.split_once('_') else {
        return false;
    };
    let canonical = |v: &str| v.parse::<u32>().is_ok_and(|n| n.to_string() == v);
    canonical(generation) && generation.parse::<i32>().is_ok() && canonical(ticks)
}

fn core(r: &Recipe, stamp: &Stamp) -> bool {
    r.kind == Kind::FrameLab
        && r.files
            .iter()
            .any(|f| f.0 == CORE && f.1 == stamp.len && f.2 == stamp.sha)
}

fn allowed(name: &str, stamp: &Stamp, active: Option<&Recipe>) -> bool {
    if stamp.sha.len() != 64
        || !stamp
            .sha
            .bytes()
            .all(|c| c.is_ascii_digit() || matches!(c, b'a'..=b'f'))
    {
        return false;
    }
    if DATA.contains(&name) {
        return stamp.len <= MAX_DATA;
    }
    checked_name(name)
        && match active {
            Some(r) => core(r, stamp),
            None => catalog::all().iter().any(|r| core(r, stamp)),
        }
}

fn read_record(path: &Path) -> io::Result<Vec<u8>> {
    let mut raw = Vec::new();
    files::read(path)?
        .take(MAX_RECORD + 1)
        .read_to_end(&mut raw)?;
    if raw.len() as u64 > MAX_RECORD {
        return Err(invalid());
    }
    Ok(raw)
}

fn archive(dir: &Path, name: &str, s: &Stamp) -> PathBuf {
    // Repeated hot-reloads may leave identical copies of the same core.
    // Save one inert binary per digest. Its original name is in the plan.
    dir.join("saved")
        .join(&s.sha)
        .join(if DATA.contains(&name) {
            name
        } else {
            "core.bin"
        })
}

fn verify(path: &Path, stamp: &Stamp) -> io::Result<()> {
    let mut file = files::read(path)?;
    if file.metadata()?.len() != stamp.len
        || files::measure(&mut file, stamp.len, &mut io::sink())?.1 != stamp.sha
    {
        return Err(invalid());
    }
    Ok(())
}

fn staged(input: &Path, parent: &Path, limit: u64) -> io::Result<(NamedTempFile, Stamp)> {
    let mut from = files::read(input)?;
    if from.metadata()?.len() > limit {
        return Err(invalid());
    }
    files::directory(parent, true)?;
    let mut tmp = NamedTempFile::new_in(parent)?;
    let (len, sha) = files::measure(&mut from, limit, &mut tmp)?;
    tmp.as_file().sync_all()?;
    Ok((tmp, Stamp { len, sha }))
}

fn snapshot(
    game: &Path,
    dir: &Path,
    active: Option<&Recipe>,
    idle: &impl Fn() -> bool,
) -> io::Result<Inventory> {
    let retail = game.join(catalog::RETAIL);
    let mut result = Inventory::new();
    if !files::directory(&retail, false)? {
        return Ok(result);
    }
    let mut names: Vec<_> = DATA.iter().map(|s| s.to_string()).collect();
    for entry in fs::read_dir(&retail)? {
        let name = entry?.file_name().to_string_lossy().into_owned();
        let lower = name.to_ascii_lowercase();
        if !lower.starts_with("mkxframelab_core.live") || !lower.ends_with(".dll") {
            continue;
        }
        // The ASI removes *all* old files matching this wildcard at startup.
        // Never allow an activation to expose unrelated DLLs to that cleanup.
        if !checked_name(&name) {
            if active.is_some() {
                continue;
            }
            return Err(io::Error::new(ErrorKind::AlreadyExists, name));
        }
        if names.len() >= DATA.len() + MAX_LIVE {
            return Err(invalid());
        }
        names.push(name);
    }
    for name in names {
        ready(idle)?;
        let src = retail.join(&name);
        let Some(m) = files::regular(&src)? else {
            continue;
        };
        let data = DATA.contains(&name.as_str());
        // Pre-filter DLLs by size, but never trust a name or size as identity.
        if !data
            && !catalog::all().iter().any(|r| {
                r.kind == Kind::FrameLab && r.files.iter().any(|f| f.0 == CORE && f.1 == m.len())
            })
        {
            if active.is_some() {
                continue;
            }
            return Err(io::Error::new(ErrorKind::AlreadyExists, name));
        }
        let (tmp, stamp) = staged(&src, dir, if data { MAX_DATA } else { m.len() })?;
        if !allowed(&name, &stamp, active) {
            // A new DLL from another source is not owned by this session.
            if active.is_some() {
                continue;
            }
            return Err(io::Error::new(ErrorKind::AlreadyExists, name));
        }
        let dest = archive(dir, &name, &stamp);
        if files::regular(&dest)?.is_none() {
            files::directory(dest.parent().ok_or_else(invalid)?, true)?;
            tmp.persist_noclobber(&dest).map_err(|e| e.error)?;
        }
        verify(&dest, &stamp)?;
        verify(&src, &stamp)?;
        result.insert(name, stamp);
    }
    Ok(result)
}

pub(super) fn capture(
    game: &Path,
    dir: &Path,
    r: &Recipe,
    idle: &impl Fn() -> bool,
) -> io::Result<Option<String>> {
    if r.kind != Kind::FrameLab {
        return Ok(None);
    }
    ready(idle)?;
    files::separate(game, dir)?;
    let path = dir.join("runtime");
    files::directory(&path, true)?;
    let plan = Plan {
        version: 1,
        game: install::identity(game)?,
        id: r.id.to_owned(),
        session: dir
            .file_name()
            .and_then(|s| s.to_str())
            .ok_or_else(invalid)?
            .to_owned(),
        files: snapshot(game, &path, None, idle)?,
    };
    let bytes = serde_json::to_vec(&plan).map_err(io::Error::other)?;
    if bytes.len() as u64 > MAX_RECORD {
        return Err(invalid());
    }
    ready(idle)?;
    files::bytes_new(&path.join("before"), &bytes)?;
    files::bytes_new(&path.join("before-copy"), &bytes)?;
    Ok(Some(hash(&bytes)))
}

fn baseline(dir: &Path, digest: &str) -> io::Result<Plan> {
    for slot in ["before", "before-copy"] {
        if let Ok(raw) = read_record(&dir.join(slot))
            && hash(&raw) == digest
        {
            return serde_json::from_slice(&raw).map_err(|_| invalid());
        }
    }
    Err(invalid())
}

fn changes(
    game: &Path,
    dir: &Path,
    r: &Recipe,
    digest: &str,
    idle: &impl Fn() -> bool,
) -> io::Result<Inventory> {
    let path = dir.join("changes");
    if files::regular(&path)?.is_none() {
        let files = snapshot(game, dir, Some(r), idle)?;
        let raw = serde_json::to_vec(&(digest, &files)).map_err(io::Error::other)?;
        let proof = install::seal(&raw)?;
        if proof.len() as u64 > MAX_RECORD {
            return Err(invalid());
        }
        ready(idle)?;
        files::bytes_new(&path, &proof)?;
    }
    // Never reclassify files created or edited after a failed rollback as
    // session artifacts. Reuse the same evidence on each retry.
    let raw = install::unseal(&read_record(&path)?)?;
    let (owner, files): (String, Inventory) =
        serde_json::from_slice(&raw).map_err(|_| invalid())?;
    if owner != digest {
        return Err(invalid());
    }
    Ok(files)
}

pub(super) fn restore(
    game: &Path,
    dir: &Path,
    r: &Recipe,
    digest: Option<&str>,
    idle: &impl Fn() -> bool,
) -> io::Result<()> {
    let Some(digest) = digest else { return Ok(()) };
    if r.kind != Kind::FrameLab {
        return Err(invalid());
    }
    ready(idle)?;
    files::separate(game, dir)?;
    let dir = dir.join("runtime");
    let before = baseline(&dir, digest)?;
    if before.version != 1 || before.game != install::identity(game)? || before.id != r.id {
        return Err(invalid());
    }
    let after = changes(game, &dir, r, digest, idle)?;
    // Validate the entire inventory before touching a single live file.
    // A previous core may be either known variant, a new one must be the
    // exact variant selected by this activation.
    for (items, active) in [(&before.files, None), (&after, Some(r))] {
        for (name, stamp) in items {
            if !allowed(name, stamp, active) {
                return Err(invalid());
            }
            verify(&archive(&dir, name, stamp), stamp)?;
        }
    }
    let retail = game.join(catalog::RETAIL);
    for name in before
        .files
        .keys()
        .chain(after.keys())
        .collect::<BTreeSet<_>>()
    {
        ready(idle)?;
        let target = retail.join(name);
        let original = before.files.get(name);
        let observed = after.get(name);
        let present = files::regular(&target)?.is_some();
        if present && original.is_some_and(|s| verify(&target, s).is_ok()) {
            continue;
        }
        if !present && original.is_none() {
            continue;
        }
        let staged = original
            .map(|s| {
                let (tmp, actual) = staged(&archive(&dir, name, s), &retail, s.len)?;
                if &actual != s || !allowed(name, s, None) {
                    return Err(invalid());
                }
                Ok(tmp)
            })
            .transpose()?;
        ready(idle)?;
        if present {
            let current = observed.ok_or_else(invalid)?;
            install::park_verified(
                &target,
                idle,
                |p| {
                    verify(&archive(&dir, name, current), current)?;
                    verify(p, current)
                },
                staged,
            )?;
        } else if let Some(tmp) = staged {
            tmp.persist_noclobber(&target).map_err(|e| e.error)?;
        }
        if let Some(s) = original {
            verify(&target, s)?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{disable, enable, import_reviewed, inspect_zip, library, restore_all};
    use tempfile::tempdir;

    #[test]
    fn exact_decimal_live_slots_exclude_aliases_and_other_files() {
        for name in [
            "MKXFrameLab_core.live0_191683921.dll",
            "MKXFrameLab_core.live0_0.dll",
            "MKXFrameLab_core.live123_4294967295.dll",
        ] {
            assert!(checked_name(name), "{name}");
        }
        for name in [
            "MKXFrameLab_core.dll",
            "MKXFrameLab_core.live.dll",
            "MKXFrameLab_core.live0_7.dll.bak",
            "MKXFrameLab_core.live1_4294967296.dll",
            "MKXFrameLab_core.live-1_0.dll",
            "MKXFrameLab_core.live1_05.dll",
            "MKXFrameLab_core.live2147483648_10.dll",
            "MKXFrameLab_core.live1_+2.dll",
            "MKXFrameLab_core.live1_12.dll:bad.dll",
            "../MKXFrameLab_core.live0_4.dll",
        ] {
            assert!(!checked_name(name), "{name}");
        }
    }

    #[test]
    fn no_plan_does_not_claim_files_and_other_mods_create_no_plan() -> io::Result<()> {
        let t = tempdir()?;
        let game = t.path().join("game");
        let dir = t.path().join("journal");
        let retail = game.join(catalog::RETAIL);
        fs::create_dir_all(&retail)?;
        fs::write(retail.join(DATA[0]), b"already there")?;
        assert!(capture(&game, &dir, catalog::find("mkxhook")?, &|| true)?.is_none());
        let r = catalog::find("frame-lab-1")?;
        restore(&game, &dir, r, None, &|| true)?;
        assert!(!dir.exists());
        assert_eq!(fs::read(retail.join(DATA[0]))?, b"already there");
        assert_eq!(
            capture(&game, &dir, r, &|| false).unwrap_err().kind(),
            ErrorKind::WouldBlock
        );
        assert!(!dir.exists());
        Ok(())
    }

    #[test]
    fn preserves_settings_and_only_restores_verified_originals_after_interruption() -> io::Result<()>
    {
        let t = tempdir()?;
        let game = t.path().join("game");
        let dir = t.path().join("staging-1");
        let retail = game.join(catalog::RETAIL);
        fs::create_dir_all(&retail)?;
        let r = catalog::find("frame-lab-1")?;
        let layout = retail.join(DATA[2]);
        let log = retail.join(DATA[0]);
        let cache = retail.join(DATA[3]);
        let original = retail.join(DATA[4]);
        let other = retail.join("MKXFrameLab.ini");
        fs::write(&other, b"owned separately")?;
        fs::write(&layout, b"initial")?;
        fs::write(&original, b"old list")?;
        let digest = capture(&game, &dir, r, &|| true)?;
        assert_eq!(fs::read(&layout)?, b"initial");
        fs::write(&layout, b"after")?;
        fs::write(&log, b"session log")?;
        fs::write(&cache, b"cache")?;
        fs::remove_file(&original)?;
        let path = dir.join("runtime");
        fs::write(path.join("before"), b"damaged")?;
        // A plan from another game/edition cannot authenticate this state.
        assert!(
            restore(
                &game,
                &dir,
                catalog::find("frame-lab-replay")?,
                digest.as_deref(),
                &|| true
            )
            .is_err()
        );
        assert!(restore(t.path(), &dir, r, digest.as_deref(), &|| true).is_err());
        assert!(restore(&game, &dir, r, Some("invalid"), &|| true).is_err());
        let interrupted = restore(&game, &dir, r, digest.as_deref(), &|| log.exists());
        assert_eq!(interrupted.unwrap_err().kind(), ErrorKind::WouldBlock);
        assert!(!log.exists());
        assert_eq!(fs::read(&layout)?, b"after");
        fs::write(&layout, b"third-party edit")?;
        fs::write(&log, b"created during retry")?;
        assert!(restore(&game, &dir, r, digest.as_deref(), &|| true).is_err());
        assert_eq!(fs::read(&log)?, b"created during retry");
        assert_eq!(fs::read(&layout)?, b"third-party edit");
        fs::remove_file(&log)?;
        assert!(restore(&game, &dir, r, digest.as_deref(), &|| true).is_err());
        assert_eq!(fs::read(&layout)?, b"third-party edit");
        fs::write(&layout, b"after")?;
        let saved = path.join("saved").join(hash(b"after")).join(DATA[2]);
        fs::write(&saved, b"damaged")?;
        assert!(restore(&game, &dir, r, digest.as_deref(), &|| true).is_err());
        assert_eq!(fs::read(&layout)?, b"after");
        fs::write(&saved, b"after")?;
        for _ in 0..2 {
            restore(&game, &dir, r, digest.as_deref(), &|| true)?;
            assert_eq!(fs::read(&layout)?, b"initial");
            assert_eq!(fs::read(&original)?, b"old list");
            assert_eq!(fs::read(&other)?, b"owned separately");
            assert_eq!(fs::read(&saved)?, b"after");
            assert!(!log.exists() && !cache.exists());
        }
        Ok(())
    }

    #[test]
    fn links_unknown_modules_and_untrusted_paths_never_grant_a_write() -> io::Result<()> {
        let t = tempdir()?;
        let game = t.path().join("game");
        let dir = t.path().join("journal");
        let retail = game.join(catalog::RETAIL);
        fs::create_dir_all(&retail)?;
        let r = catalog::find("frame-lab-replay")?;
        let outside = t.path().join("mine");
        fs::write(&outside, b"keep me")?;
        let link = retail.join(DATA[2]);
        fs::hard_link(&outside, &link)?;
        assert!(capture(&game, &dir, r, &|| true).is_err());
        fs::remove_file(&link)?;
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(&outside, &link)?;
            assert!(capture(&game, &dir, r, &|| true).is_err());
            fs::remove_file(&link)?;
        }
        let unexpected = retail.join("MKXFrameLab_core.live0_0.dll");
        fs::write(&unexpected, b"not the core")?;
        assert!(capture(&game, &dir, r, &|| true).is_err());
        assert_eq!(fs::read(&unexpected)?, b"not the core");
        fs::remove_file(&unexpected)?;
        let digest = capture(&game, &dir, r, &|| true)?;
        fs::hard_link(&outside, &link)?;
        assert!(restore(&game, &dir, r, digest.as_deref(), &|| true).is_err());
        fs::remove_file(&link)?;
        let mut plan = baseline(&dir.join("runtime"), digest.as_ref().unwrap())?;
        plan.files.insert(
            "../../../mine".into(),
            Stamp {
                len: 7,
                sha: hash(b"keep me"),
            },
        );
        let forged = serde_json::to_vec(&plan).unwrap();
        fs::write(dir.join("runtime/before"), &forged)?;
        assert!(restore(&game, &dir, r, Some(&hash(&forged)), &|| true).is_err());
        assert_eq!(fs::read(&outside)?, b"keep me");
        Ok(())
    }

    #[test]
    #[ignore = "read-only copies of both Frame Lab ZIPs; uses the exact core bytes as inert test data"]
    fn sample_lab_runtime() -> io::Result<()> {
        let fixtures = PathBuf::from(std::env::var_os("MKX_MOD_SAMPLES").unwrap());
        let stock = PathBuf::from(std::env::var_os("MKX_STOCK_ROOT").unwrap());
        let root = tempdir()?;
        let game = root.path().join("copy");
        let library = root.path().join("mods");
        for entry in fs::read_dir(fixtures)? {
            let path = entry?.path();
            if path
                .extension()
                .is_none_or(|v| !v.eq_ignore_ascii_case("zip"))
            {
                continue;
            }
            let review = inspect_zip(&path)?;
            if review.iter().any(|r| r.kind == Kind::FrameLab) {
                import_reviewed(&path, &library, &review)?;
            }
        }
        files::copy_new(
            fs::File::open(stock.join(catalog::LOADER))?,
            &game.join(catalog::LOADER),
            catalog::BUNDLED,
        )?;
        let retail = game.join(catalog::RETAIL);
        for id in ["frame-lab-1", "frame-lab-replay"] {
            let r = catalog::find(id)?;
            let previous = r.alternate().unwrap();
            let src = library::payload(&library, r, r.files[1]);
            let prior = library::payload(&library, previous, previous.files[1]);
            let old = retail.join("MKXFrameLab_core.live0_111.dll");
            let new = retail.join("MKXFrameLab_core.live1_191683921.dll");
            let foreign = retail.join("MKXFrameLab_core.live3_44.dll");
            let unrelated = retail.join("Other.live2_443.dll");
            let settings = retail.join(DATA[2]);
            fs::copy(&prior, &old)?;
            fs::write(&settings, b"existing settings")?;
            fs::write(&unrelated, b"unrelated DLL")?;
            enable(&game, &library, id, || true)?;
            // Emulate the loader's cleanup, then its actual new naming scheme.
            fs::remove_file(&old)?;
            fs::copy(&src, &new)?;
            fs::write(&foreign, vec![42; r.files[1].1 as usize])?;
            for name in DATA {
                fs::write(retail.join(name), name)?;
            }
            disable(&game, &library, id, || true)?;
            assert!(!new.exists());
            files::check(&old, previous.files[1])?;
            assert_eq!(fs::read(&settings)?, b"existing settings");
            for name in DATA {
                if name != DATA[2] {
                    assert!(!retail.join(name).exists());
                }
            }
            assert_eq!(fs::read(&unrelated)?, b"unrelated DLL");
            assert_eq!(fs::read(&foreign)?, vec![42; r.files[1].1 as usize]);
            assert!(enable(&game, &library, id, || true).is_err());
            assert!(!retail.join("MKXFrameLab.asi").exists());
            fs::remove_file(&foreign)?;
            enable(&game, &library, id, || true)?;
            fs::copy(&src, &old)?;
            restore_all(&game, &library, || true)?;
            files::check(&old, previous.files[1])?;
            fs::remove_file(&old)?;
        }
        Ok(())
    }
}
