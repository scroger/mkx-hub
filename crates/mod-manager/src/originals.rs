//! Find a known original without trusting a backup's name or its location.
//! Only the digest from the built-in reference can name a stored copy.
use crate::{
    catalog::{self, File},
    files,
};
use std::fs;
use std::io::{self, ErrorKind};
use std::path::{Path, PathBuf};

fn reference(target: &str) -> io::Result<File> {
    catalog::original(target).ok_or_else(|| ErrorKind::InvalidInput.into())
}

fn backup(library: &Path, expected: File) -> PathBuf {
    library.join("backups/originals").join(expected.2)
}

// Probe fixed locations first. Never walk arbitrary descendants of the game
// or hash a whole folder, even when a mod pack contains many lookalike files.
const PACK_LIMIT: usize = 128;
const HASH_LIMIT: usize = 8;

fn subdir(root: &Path, relative: &str) -> Option<PathBuf> {
    let path = root.join(relative);
    if files::directory(&path, false).ok()? {
        return Some(path);
    }
    // A copy on a case-sensitive filesystem may spell a backup folder
    // differently. Validate each parent before enumerating its children.
    #[cfg(not(windows))]
    if files::directory(root, false).ok()? {
        let mut dir = root.to_owned();
        for name in relative.split('/') {
            dir = fs::read_dir(&dir)
                .ok()?
                .take(512)
                .flatten()
                .find(|e| e.file_name().eq_ignore_ascii_case(name))?
                .path();
            if !files::directory(&dir, false).ok()? {
                return None;
            }
        }
        return Some(dir);
    }
    None
}

struct Search<'a> {
    game: &'a Path,
    expected: File,
    hashes_left: usize,
}

impl Search<'_> {
    fn verified(&mut self, path: PathBuf) -> Option<PathBuf> {
        if self.hashes_left == 0 || files::regular(&path).ok()??.len() != self.expected.1 {
            return None;
        }
        self.hashes_left -= 1;
        crate::reference::check(self.game, &path, self.expected).ok()?;
        Some(path)
    }

    fn folder(&mut self, dir: &Path, names: &[&str]) -> Option<PathBuf> {
        if self.hashes_left == 0 || !files::directory(dir, false).ok()? {
            return None;
        }
        for name in names {
            if let Some(path) = self.verified(dir.join(name)) {
                return Some(path);
            }
        }
        // Windows normally resolves case variants directly. Portable copies
        // may preserve a different spelling of the same game asset.
        #[cfg(not(windows))]
        for entry in fs::read_dir(dir).ok()?.take(8192).flatten() {
            let leaf = entry.file_name();
            let Some(name) = leaf.to_str() else { continue };
            if !names.contains(&name)
                && names.iter().any(|n| n.eq_ignore_ascii_case(name))
                && let Some(path) = self.verified(entry.path())
            {
                return Some(path);
            }
        }
        None
    }

    // Backups may be flat or keep the game's Asset directory.
    fn copies(&mut self, root: &Path, relative: &str, name: &str) -> Option<PathBuf> {
        let dir = subdir(root, relative)?;
        self.folder(&dir, &[name])
            .or_else(|| self.folder(&subdir(&dir, "Asset")?, &[name]))
    }
}

fn locate(game: &Path, library: &Path, expected: File) -> Option<PathBuf> {
    let mut search = Search {
        game,
        expected,
        hashes_left: HASH_LIMIT,
    };
    if let Some(path) = search.verified(backup(library, expected)) {
        return Some(path);
    }
    if !expected.0.starts_with("Asset/") {
        let (relative, name) = expected.0.rsplit_once('/').unwrap_or(("", expected.0));
        for root in [
            "",
            "original_backup_files",
            "~mods/original_backup_files",
            "_mods/vanilla",
            "backup",
            "backups",
        ] {
            let Some(base) = subdir(game, root) else {
                continue;
            };
            if let Some(dir) = subdir(&base, relative)
                && let Some(candidate) = search.folder(
                    &dir,
                    &[name, &format!("{name}.bak"), &format!("{name}.orig")],
                )
            {
                return Some(candidate);
            }
            if !relative.is_empty()
                && let Some(candidate) = search.folder(&base, &[name])
            {
                return Some(candidate);
            }
        }
        return None;
    }
    let name = expected.0.strip_prefix("Asset/")?;
    let stem = name.strip_suffix(".xxx")?;
    if let Some(asset) = subdir(game, "Asset")
        && let Some(path) = search.folder(
            &asset,
            &[
                name,
                &format!("{name}.bak"),
                &format!("{name}.orig"),
                &format!("{stem}.bak"),
                &format!("{stem}.orig"),
                &format!("{stem}.bak.xxx"),
                &format!("{stem}.orig.xxx"),
            ],
        )
    {
        return Some(path);
    }

    let mut packs_left = PACK_LIMIT;
    for location in [
        "",
        "Asset",
        "MKX Mod Manager",
        "MKX-Mod-Manager",
        "MKX-Mod-Manager-main",
        "MKXModManager",
        "MKX_Mod_Manager",
        "mod_manager",
        "mk10_swap",
        "Binaries/Retail",
        "Binaries/Retail/MKX Mod Manager",
        "Binaries/Retail/MKX-Mod-Manager",
    ] {
        let Some(root) = subdir(game, location) else {
            continue;
        };
        if !matches!(location, "" | "Asset" | "Binaries/Retail")
            && let Some(path) = search.copies(&root, "", name)
        {
            return Some(path);
        }
        for dir in [
            "original_backup_files",
            "~mods/original_backup_files",
            "_mods/original_backup_files",
            "backups",
            "backup",
            "originals",
            "vanilla",
        ] {
            if let Some(path) = search.copies(&root, dir, name) {
                return Some(path);
            }
        }
        if packs_left > 0
            && let Some(packs) = subdir(&root, "_mods")
            && let Ok(entries) = fs::read_dir(packs)
        {
            for entry in entries.take(packs_left) {
                packs_left -= 1;
                if let Ok(pack) = entry
                    && let Some(path) = search.copies(&pack.path(), "vanilla", name)
                {
                    return Some(path);
                }
            }
        }
    }
    None
}

/// Read-only discovery. Missing, linked or altered candidates are skipped.
/// The returned path is a hint, so verify its contents again when saving.
pub fn find(game: &Path, library: &Path, target: &str) -> io::Result<Option<PathBuf>> {
    let expected = reference(target)?;
    files::separate(game, library)?;
    Ok(locate(game, library, expected))
}

fn store(library: &Path, expected: File, candidate: &Path) -> io::Result<()> {
    let dest = backup(library, expected);
    if files::regular(&dest)?.is_some() {
        files::check(&dest, expected).map_err(|error| {
            if error.kind() == ErrorKind::InvalidData {
                io::Error::new(ErrorKind::AlreadyExists, "original-backup-changed")
            } else {
                error
            }
        })?;
        if dest != candidate {
            files::check(candidate, expected)?;
        }
        return Ok(());
    }
    let input = files::read(candidate)?;
    if input.metadata()?.len() != expected.1 {
        return Err(files::invalid());
    }
    // copy_new hashes the actual bytes streamed into a temporary file and
    // publishes it only after verification, without replacing an existing file.
    files::copy_new(input, &dest, expected)
}

/// Save an original chosen by the user. The source can have any name.
pub fn save(game: &Path, library: &Path, target: &str, candidate: &Path) -> io::Result<()> {
    // Reject invalid input before the lock can create the library directory.
    reference(target)?;
    files::separate(game, library)?;
    let _guard = files::lock(library)?;
    save_locked(game, library, target, candidate)
}

/// The calling operation already owns the library lock.
pub(crate) fn save_locked(
    game: &Path,
    library: &Path,
    target: &str,
    candidate: &Path,
) -> io::Result<()> {
    let expected = reference(target)?;
    files::separate(game, library)?;
    crate::reference::check(game, candidate, expected)?;
    store(library, expected, candidate)
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    // Keep tiny synthetic data local to the search and storage tests.
    // Public entry points always resolve their targets from the real tables.
    const SAMPLE: File = File(
        "Asset/CHAR_Test_A.xxx",
        8,
        "0682c5f2076f099c34cfdd15a9e063849ed437a49677e6fcc5b4198c76575be5",
    );
    const STAGE: &str = "Asset/BGND_TrainingRoom.xxx";

    fn write(path: &Path, bytes: &[u8]) -> io::Result<()> {
        fs::create_dir_all(path.parent().unwrap())?;
        fs::write(path, bytes)
    }

    #[test]
    fn searches_only_known_layouts_and_never_touches_the_game() -> io::Result<()> {
        let t = tempdir()?;
        let game = t.path().join("game");
        let library = t.path().join("library");
        let live = game.join(SAMPLE.0);
        write(&live, b"modified")?;
        write(&game.join("unrelated/nested/CHAR_Test_A.xxx"), b"original")?;
        write(
            &game.join("_mods/my-pack/Asset/CHAR_Test_A.xxx"),
            b"original",
        )?;
        assert!(locate(&game, &library, SAMPLE).is_none());
        for path in [
            "Asset/CHAR_Test_A.xxx.bak",
            "Asset/CHAR_Test_A.orig",
            "Asset/char_test_A.XXX.ORIG",
            "original_backup_files/CHAR_Test_A.xxx",
            "~mods/original_backup_files/Asset/CHAR_Test_A.xxx",
            "_mods/a pack/vanilla/char_test_a.xxx",
            "_mods/a pack/vanilla/Asset/CHAR_Test_A.xxx",
            "MKX-Mod-Manager/original_backup_files/CHAR_Test_A.xxx",
            "MKX-Mod-Manager/Asset/CHAR_Test_A.xxx",
            "MKX Mod Manager/_mods/a pack/vanilla/CHAR_Test_A.xxx",
            "Binaries/Retail/MKX Mod Manager/Backup/Asset/CHAR_Test_A.xxx",
            "ORIGINALS/asset/CHAR_Test_A.XXX",
            "backups/Asset/CHAR_Test_A.xxx",
        ] {
            let source = game.join(path);
            write(&source, b"original")?;
            let found = locate(&game, &library, SAMPLE).expect(path);
            assert_eq!(found.canonicalize()?, source.canonicalize()?);
            fs::remove_file(source)?;
        }
        assert!(!library.exists());
        assert_eq!(fs::read(live)?, b"modified");
        Ok(())
    }

    #[test]
    fn limits_expensive_checks_to_candidates_of_the_right_size() -> io::Result<()> {
        let t = tempdir()?;
        let path = t.path().join("candidate");
        let mut search = Search {
            game: t.path(),
            expected: SAMPLE,
            hashes_left: 1,
        };
        write(&path, b"wrong size")?;
        assert!(search.verified(path.clone()).is_none());
        assert_eq!(search.hashes_left, 1);
        write(&path, b"modified")?;
        assert!(search.verified(path.clone()).is_none());
        write(&path, b"original")?;
        assert!(search.verified(path).is_none());
        Ok(())
    }

    #[test]
    fn verifies_chosen_bytes_again_and_never_clobbers_a_backup() -> io::Result<()> {
        let game = tempdir()?;
        let library = tempdir()?;
        let library = library.path();
        let dest = backup(library, SAMPLE);
        let source = game.path().join("arbitrary name.bin");
        write(&source, b"modified")?;
        assert!(store(library, SAMPLE, &source).is_err());
        assert!(!dest.exists());
        write(&source, b"original")?;
        store(library, SAMPLE, &source)?;
        store(library, SAMPLE, &dest)?;
        write(&game.path().join(SAMPLE.0), b"original")?;
        assert_eq!(locate(game.path(), library, SAMPLE).unwrap(), dest);
        write(&source, b"modified")?;
        assert!(store(library, SAMPLE, &source).is_err());
        assert_eq!(fs::read(&dest)?, b"original");
        write(&dest, b"tampered")?;
        assert_eq!(
            store(library, SAMPLE, &game.path().join(SAMPLE.0))
                .unwrap_err()
                .to_string(),
            "original-backup-changed"
        );
        assert_eq!(fs::read(&dest)?, b"tampered");
        Ok(())
    }

    #[test]
    fn checks_target_roots_and_lock_before_saving() -> io::Result<()> {
        let t = tempdir()?;
        let game = t.path().join("game");
        let library = t.path().join("library");
        let source = game.join("candidate");
        write(&source, b"replacement")?;
        assert_eq!(
            reference("aSSet/bGND_trainingROOM.XXX")?,
            catalog::original(STAGE).unwrap()
        );
        assert_eq!(
            reference("asset/char_sonya_a.xxx")?.0,
            crate::stock::lookup("Asset/CHAR_Sonya_A.xxx").unwrap().0
        );
        for invalid in [
            "Asset/unknown.xxx",
            "../Asset/BGND_TrainingRoom.xxx",
            catalog::LOADER,
        ] {
            assert!(find(&game, &library, invalid).is_err());
            assert!(save(&game, &library, invalid, &source).is_err());
        }
        assert!(save(&game, &game.join("mods"), STAGE, &source).is_err());
        assert!(!game.join("mods").exists());
        assert!(find(&game, &library, STAGE)?.is_none());
        assert!(!library.exists());
        let _guard = files::lock(&library)?;
        assert_eq!(
            save(&game, &library, STAGE, &source).unwrap_err().kind(),
            ErrorKind::WouldBlock
        );
        assert_eq!(
            save_locked(&game, &library, STAGE, &source)
                .unwrap_err()
                .kind(),
            ErrorKind::InvalidData
        );
        assert!(!library.join("backups").exists());
        Ok(())
    }

    #[cfg(unix)]
    #[test]
    fn ignores_linked_packs_sources_and_destinations() -> io::Result<()> {
        use std::os::unix::fs::symlink;
        let t = tempdir()?;
        let game = t.path().join("game");
        let library = t.path().join("library");
        let outside = t.path().join("outside");
        let source = outside.join("vanilla/CHAR_Test_A.xxx");
        write(&source, b"original")?;
        fs::create_dir_all(game.join("_mods"))?;
        fs::create_dir_all(game.join("Asset"))?;
        symlink(&outside, game.join("_mods/linked"))?;
        symlink(&source, game.join(SAMPLE.0))?;
        assert!(locate(&game, &library, SAMPLE).is_none());
        assert!(store(&library, SAMPLE, &game.join(SAMPLE.0)).is_err());
        fs::create_dir(&library)?;
        symlink(&outside, library.join("backups"))?;
        assert!(store(&library, SAMPLE, &source).is_err());
        assert!(!outside.join("originals").exists());
        Ok(())
    }

    #[test]
    #[ignore = "uses a stock asset on a disposable copy"]
    fn stock_copy_round_trip() -> io::Result<()> {
        let source = PathBuf::from(std::env::var_os("MKX_STOCK_ROOT").unwrap()).join(STAGE);
        let t = tempdir()?;
        let game = t.path().join("game");
        let library = t.path().join("library");
        let live = game.join(STAGE);
        write(&live, &fs::read(source)?)?;
        let original = find(&game, &library, STAGE)?.unwrap();
        assert_eq!(original, live);
        assert!(!library.exists());
        let sidecar = game.join("original_backup_files/BGND_TrainingRoom.xxx");
        write(&sidecar, &fs::read(&live)?)?;
        write(&live, b"modded")?;
        assert_eq!(find(&game, &library, STAGE)?.unwrap(), sidecar);
        let chosen = t.path().join("my copy");
        fs::copy(&sidecar, &chosen)?;
        save(&game, &library, &STAGE.to_ascii_uppercase(), &chosen)?;
        let dest = backup(&library, reference(STAGE)?);
        assert_eq!(find(&game, &library, STAGE)?.unwrap(), dest);
        let _guard = files::lock(&library)?;
        save_locked(&game, &library, STAGE, &sidecar)?;
        assert_eq!(fs::read(dest)?, fs::read(sidecar)?);
        assert_eq!(fs::read(live)?, b"modded");
        Ok(())
    }
}
