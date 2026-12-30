use super::*;
use std::fs;
use std::io::{self, ErrorKind, Write};
use std::path::{Path, PathBuf};
use tempfile::tempdir;
use zip::{ZipWriter, write::SimpleFileOptions};

fn write(path: &Path, bytes: &[u8]) {
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, bytes).unwrap();
}

#[test]
fn unknown_asi_does_not_inherit_identity_and_scan_makes_no_files() {
    let t = tempdir().unwrap();
    let game = t.path().join("game");
    let store = t.path().join("mods");
    let path = game.join("Binaries/Retail/MKXHook.asi");
    write(&path, b"not the hook");
    let snapshot = scan(&game, &store).unwrap();
    assert!(snapshot.library.is_empty());
    assert_eq!(snapshot.installed.len(), 1);
    assert_eq!(snapshot.installed[0].kind, Kind::Unknown);
    assert_eq!(snapshot.installed[0].status, Status::Changed);
    assert!(!store.exists());
    assert!(adopt(&game, &store, "mkxhook-60", || true).is_err());
    assert_eq!(fs::read(path).unwrap(), b"not the hook");
    assert!(active_code(&game, &store).unwrap().is_empty());
}

#[test]
fn invalid_receipts_and_untrusted_ids_never_grant_access() {
    let t = tempdir().unwrap();
    let game = t.path().join("game");
    let store = t.path().join("mods");
    let path = game.join("Binaries/Retail/MK10.exe");
    write(&path, b"stock");
    write(
        &store.join("sessions/mkxhook/receipt"),
        b"{\"actions\":[\"../../Binaries/Retail/MK10.exe\"]}",
    );
    assert!(restore_all(&game, &store, || true).is_err());
    assert!(active_code(&game, &store).is_err());
    assert!(scan(&game, &store).unwrap().pending);
    assert!(remove(&store, "../../MK10.exe").is_err());
    assert!(enable(&game, &store, "../MK10.exe", || true).is_err());
    assert_eq!(fs::read(path).unwrap(), b"stock");
    assert!(scan(&game, &game.join("cache")).is_err());
}

#[test]
fn preflight_rejects_unsafe_and_unidentified_packages() {
    let t = tempdir().unwrap();
    let archive = t.path().join("bundle.zip");
    let library = t.path().join("library");
    for names in [
        vec!["../bin.asi"],
        vec!["MKXHook.asi"],
        vec!["readme.txt", "README.TXT"],
        vec!["C:/x.asi"],
        vec!["a.org:exe"],
        vec!["console.bat"],
    ] {
        let mut z = ZipWriter::new(fs::File::create(&archive).unwrap());
        for name in names {
            z.start_file(name, SimpleFileOptions::default()).unwrap();
            z.write_all(b"not authorized").unwrap();
        }
        z.finish().unwrap();
        assert!(inspect_zip(&archive).is_err());
        assert!(import_zip(&archive, &library).is_err());
        assert!(!library.exists());
    }
}

#[test]
fn index_corruption_is_preserved_and_rebuild_has_no_game_access() {
    let t = tempdir().unwrap();
    let store = t.path().join("mods");
    let index = store.join("mods.db");
    write(&index, b"unknown database");
    rebuild(&store).unwrap();
    let backup = fs::read_dir(&store)
        .unwrap()
        .flatten()
        .find(|f| f.file_name().to_string_lossy().starts_with("index-backup-"))
        .unwrap();
    assert_eq!(
        fs::read(backup.path().join("mods.db")).unwrap(),
        b"unknown database"
    );
    assert_ne!(fs::read(index).unwrap(), b"unknown database");
}

#[test]
fn busy_guard_and_linked_leaf_are_rejected() {
    let t = tempdir().unwrap();
    let game = t.path().join("game");
    let store = t.path().join("mods");
    fs::create_dir(&game).unwrap();
    assert_eq!(
        enable(&game, &store, "mkxhook", || false)
            .unwrap_err()
            .kind(),
        ErrorKind::WouldBlock
    );
    assert!(!store.exists());
    let _guard = files::lock(&store).unwrap();
    assert!(files::lock(&store).is_err());
    let first = game.join("stock.bin");
    write(&first, b"known");
    fs::hard_link(&first, game.join("second.bin")).unwrap();
    assert!(files::read(&first).is_err());
}

#[cfg(unix)]
#[test]
fn linked_parents_are_never_traversed() {
    let t = tempdir().unwrap();
    let game = t.path().join("game");
    let outside = t.path().join("outside");
    fs::create_dir(&game).unwrap();
    fs::create_dir(&outside).unwrap();
    std::os::unix::fs::symlink(&outside, game.join("Binaries")).unwrap();
    let library = t.path().join("library");
    assert!(scan(&game, &library).is_err());
    assert!(fs::read_dir(outside).unwrap().next().is_none());
}

#[test]
fn catalogue_has_only_fixed_relative_unique_targets_and_paired_hashes() {
    let mut ids = std::collections::BTreeSet::new();
    for r in catalog::all() {
        assert!(ids.insert(r.id));
        let mut targets = std::collections::BTreeSet::new();
        for f in &r.files {
            assert!(targets.insert(f.0.to_ascii_lowercase()));
            assert!(f.0.starts_with("Binaries/Retail/") || f.0.starts_with("Asset/"));
            assert!(!f.0.contains("..") && !f.0.contains(':'));
            for data in [*f, r.installed(*f)] {
                assert!(data.1 > 0);
                assert_eq!(data.2.len(), 64);
                assert!(data.2.bytes().all(|c| c.is_ascii_hexdigit()))
            }
            if f.0.starts_with("Asset/") {
                assert!(catalog::original(f.0).is_some());
            }
        }
    }
}

#[test]
fn direct_costume_signatures_identify_variants_without_deciding_compatibility() {
    let skins: Vec<_> = catalog::all()
        .iter()
        .filter(|r| r.kind == Kind::Skin)
        .collect();
    assert_eq!(
        skins.iter().map(|r| r.id).collect::<Vec<_>>(),
        ["raiden-b-3d", "raiden-b-texture", "raiden-c", "reptile-n"]
    );
    let mut seen = std::collections::BTreeSet::new();
    for r in skins {
        let f = r.files[0];
        assert!(seen.insert(f.2));
        assert_ne!(catalog::original(f.0).unwrap().2, f.2);
    }
}

#[test]
fn executable_packages_require_a_verified_loader_before_staging() {
    let temp = tempdir().unwrap();
    let game = temp.path().join("game");
    let store = temp.path().join("library");
    fs::create_dir(&game).unwrap();
    for r in catalog::all()
        .iter()
        .filter(|r| r.files.iter().any(|f| f.0.ends_with(".asi")))
    {
        let err = enable(&game, &store, r.id, || true).unwrap_err();
        assert_eq!(err.kind(), ErrorKind::NotFound);
        assert_eq!(err.to_string(), catalog::LOADER);
    }
    let wrong = game.join(catalog::LOADER);
    write(&wrong, b"unrecognized");
    let err = enable(&game, &store, "frame-lab-1", || true).unwrap_err();
    assert_eq!(err.kind(), ErrorKind::InvalidData);
    assert_eq!(fs::read(wrong).unwrap(), b"unrecognized");
    assert!(!store.join("sessions").exists());
    assert!(!game.join("Binaries/Retail/MKXFrameLab.asi").exists());
}

#[test]
fn cancellation_at_publish_preserves_the_original_and_no_partial_file() {
    let temp = tempdir().unwrap();
    let output = temp.path().join("result");
    let spec = catalog::File(
        "result",
        3,
        "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad",
    );
    let err = files::copy_new_when(&b"abc"[..], &output, spec, &|| false).unwrap_err();
    assert_eq!(err.kind(), ErrorKind::WouldBlock);
    assert!(fs::read_dir(temp.path()).unwrap().next().is_none());
    write(&output, b"existing");
    assert!(files::copy_new(&b"abc"[..], &output, spec).is_err());
    assert_eq!(fs::read(output).unwrap(), b"existing");
}

fn copy_resource(src: &Path, game: &Path, file: catalog::File) -> io::Result<()> {
    let output = game.join(file.0);
    if !output.exists() {
        files::copy_new(fs::File::open(src.join(file.0))?, &output, file)?;
    }
    Ok(())
}

fn check_custom_settings(game: &Path, store: &Path) -> io::Result<()> {
    let frame = catalog::find("frame-lab-1")?;
    let hook = catalog::find("mkxhook")?;
    let custom = b"[Player]\r\nUserSetting=1\r\n";
    let mut backups = vec![];
    for r in [frame, hook] {
        let ini = *r.files.iter().find(|&&f| r.user_settings(f)).unwrap();
        let ini_path = game.join(ini.0);
        for &f in &r.files {
            if !r.user_settings(f) {
                files::copy_new(
                    files::read(&library::payload(store, r, f))?,
                    &game.join(f.0),
                    f,
                )?;
            }
        }
        // A missing INI and a changed INI have the same recognizable code,
        // but neither proves ownership or permits a move into the library.
        for bytes in [None, Some(custom.as_slice())] {
            if let Some(data) = bytes {
                write(&ini_path, data);
            }
            let snapshot = scan(game, store)?;
            let known = snapshot.installed.iter().find(|p| p.id == r.id).unwrap();
            assert_eq!(known.status, Status::Installed);
            assert_eq!(known.conflicts, [ini.0]);
            assert!(!snapshot.installed.iter().any(|p| p.kind == Kind::Unknown));
            assert!(adopt(game, store, r.id, || true).is_err());
            assert!(enable(game, store, r.id, || true).is_err());
            assert_eq!(fs::read(&ini_path).ok().as_deref(), bytes);
            files::check(&game.join(r.files[0].0), r.files[0])?;
        }
        if r.kind == Kind::FrameLab {
            write(&game.join(r.files[1].0), b"another core");
            assert!(
                !scan(game, store)?
                    .installed
                    .iter()
                    .any(|p| p.kind == Kind::FrameLab)
            );
        }
        for f in &r.files {
            fs::remove_file(game.join(f.0))?;
        }
        // A matching INI that already existed must remain in place even
        // if the game edits it before shutdown.
        files::copy_new(
            files::read(&library::payload(store, r, ini))?,
            &ini_path,
            ini,
        )?;
        enable(game, store, r.id, || true)?;
        write(&ini_path, custom);
        disable(game, store, r.id, || true)?;
        assert_eq!(fs::read(&ini_path)?, custom);
        fs::remove_file(&ini_path)?;
        enable(game, store, r.id, || true)?;
        fs::remove_file(&ini_path)?;
        disable(game, store, r.id, || true)?;
        assert!(!ini_path.exists());
        enable(game, store, r.id, || true)?;
        write(&ini_path, custom);
        let snap = scan(game, store)?;
        let active = snap.library.iter().find(|p| p.id == r.id).unwrap();
        assert_eq!(active.status, Status::Active);
        assert_eq!(active.conflicts, [ini.0]);
        let (_, digest) = files::measure(&mut custom.as_slice(), 1024, &mut io::sink())?;
        backups.push((
            ini_path.clone(),
            store
                .join("backups/settings")
                .join(r.id)
                .join(digest)
                .join(ini_path.file_name().unwrap()),
        ));
    }

    // A corrupted backup blocks only that INI. Both entry points and the
    // other settings file must be undone regardless.
    write(&backups[0].1, b"unrelated");
    assert!(restore_all(game, store, || true).is_err());
    assert!(scan(game, store)?.pending);
    assert_eq!(fs::read(&backups[0].0)?, custom);
    assert_eq!(fs::read(&backups[0].1)?, b"unrelated");
    assert!(!backups[1].0.exists());
    assert_eq!(fs::read(&backups[1].1)?, custom);
    for r in [frame, hook] {
        assert!(!game.join(r.files[0].0).exists());
    }
    fs::remove_file(&backups[0].1)?;
    restore_all(game, store, || true)?;
    assert!(!has_session(store)?);
    assert!(!backups[0].0.exists());
    assert_eq!(fs::read(&backups[0].1)?, custom);
    Ok(())
}

fn check_variant_selection(game: &Path, store: &Path, replay_zip: &Path) -> io::Result<()> {
    let stock = catalog::find("frame-lab-1")?;
    let replay = catalog::find("frame-lab-replay")?;
    let detached = tempdir()?;
    let standalone = detached.path();
    let review = inspect_zip(replay_zip)?;
    assert_eq!(review.len(), 1);
    assert_eq!(review[0].id, replay.id);
    assert_eq!(review[0].files.len(), 3);
    assert_eq!(replay.files[0], stock.files[0]);
    assert_ne!(replay.files[1], stock.files[1]);
    import_reviewed(replay_zip, standalone, &review)?;
    assert!(!library::folder(standalone, stock).exists());
    let core = game.join(stock.files[1].0);
    let asi = game.join(stock.files[0].0);
    let ini = game.join(catalog::FRAME_INI.0);
    let preferences = b"[Player]\nShowControls=0\n";

    // Replay is a complete deployment, including without a stock INI.
    enable(game, standalone, replay.id, || true)?;
    assert_eq!(active_code(game, standalone)?.len(), 2);
    files::check(&ini, catalog::FRAME_INI)?;
    assert!(!scan(game, standalone)?.pending);
    disable(game, standalone, replay.id, || true)?;
    assert!(!asi.exists() && !core.exists() && !ini.exists());

    // A lone ASI or a modified core cannot grant a variant exchange.
    for &file in &stock.files[..2] {
        files::copy_new(
            files::read(&library::payload(store, stock, file))?,
            &game.join(file.0),
            file,
        )?;
        if file == stock.files[0] {
            assert!(enable(game, standalone, replay.id, || true).is_err());
            assert!(!core.exists());
        }
    }
    write(&ini, preferences);
    let original_asi = fs::metadata(&asi)?.modified()?;
    let original_ini = fs::metadata(&ini)?.modified()?;
    let snap = scan(game, standalone)?;
    assert!(snap.library[0].conflicts.is_empty());
    assert!(snap.installed.iter().any(|p| p.id == stock.id));
    enable(game, standalone, replay.id, || true)?;
    files::check(&core, replay.files[1])?;
    switch_frame_lab(game, standalone, replay.id, stock.id, || true)?;
    files::check(&core, stock.files[1])?;
    assert_eq!(fs::metadata(&asi)?.modified()?, original_asi);
    assert_eq!(fs::metadata(&ini)?.modified()?, original_ini);
    assert_eq!(fs::read(&ini)?, preferences);
    assert!(!has_session(standalone)?);

    // A damaged primary journal cannot grant launch or automatic recovery.
    enable(game, standalone, replay.id, || true)?;
    let journal = install::session(standalone, replay);
    write(&journal.join("receipt"), b"broken");
    assert!(restore_all(game, standalone, || true).is_err());
    assert!(active_code(game, standalone).is_err());
    assert!(scan(game, standalone)?.pending);
    let foreign_game = tempdir()?;
    assert!(recover(foreign_game.path(), standalone, || true).is_err());
    assert_eq!(fs::read_dir(foreign_game.path())?.count(), 0);
    write(&core, b"manually replaced core");
    assert!(recover(game, standalone, || true).is_err());
    assert_eq!(fs::read(&core)?, b"manually replaced core");
    fs::copy(library::payload(standalone, replay, replay.files[1]), &core)?;
    recover(game, standalone, || true)?;
    files::check(&core, stock.files[1])?;
    assert_eq!(fs::read(&ini)?, preferences);

    // Reverse transition, with and without a preexisting preferences file.
    fs::copy(library::payload(standalone, replay, replay.files[1]), &core)?;
    for has_ini in [true, false] {
        if !has_ini {
            fs::remove_file(&ini)?;
        }
        enable(game, store, stock.id, || true)?;
        files::check(&core, stock.files[1])?;
        if has_ini {
            assert_eq!(fs::read(&ini)?, preferences);
        }
        restore_all(game, store, || true)?;
        files::check(&core, replay.files[1])?;
        assert_eq!(ini.exists(), has_ini);
    }
    fs::remove_file(&core)?;
    fs::remove_file(&asi)?;

    // Both managed variants. An invalid target must not disturb the old one.
    enable(game, store, stock.id, || true)?;
    assert!(enable(game, store, replay.id, || true).is_err());
    let current = scan(game, store)?;
    assert_eq!(
        current
            .library
            .iter()
            .find(|p| p.id == replay.id)
            .unwrap()
            .conflicts,
        [replay.files[1].0]
    );
    let payload = library::payload(store, replay, replay.files[1]);
    write(&payload, b"wrong bytes");
    assert!(switch_frame_lab(game, store, stock.id, replay.id, || true).is_err());
    files::check(&core, stock.files[1])?;
    fs::copy(
        library::payload(standalone, replay, replay.files[1]),
        &payload,
    )?;
    assert!(switch_frame_lab(game, store, stock.id, replay.id, || false).is_err());
    for (from, to) in [(stock, replay), (replay, stock)] {
        switch_frame_lab(game, store, from.id, to.id, || true)?;
        files::check(&core, to.files[1])?;
        if to.id == "frame-lab-replay" {
            files::check(&ini, catalog::FRAME_INI)?;
        }
        let snap = scan(game, store)?;
        assert!(!snap.pending);
        assert!(
            snap.library
                .iter()
                .any(|p| p.id == to.id && p.status == Status::Active)
        );
        assert_eq!(active_code(game, store)?.len(), 2);
    }
    restore_all(game, store, || true)?;
    assert!(!asi.exists() && !core.exists() && !ini.exists());
    Ok(())
}

#[test]
#[ignore = "MKX_MOD_SAMPLES contains the two Hook archives, read only as data"]
fn partial_deletion_and_manual_return_of_hook_editions() -> io::Result<()> {
    let samples = std::path::PathBuf::from(std::env::var_os("MKX_MOD_SAMPLES").unwrap());
    let temp = tempdir()?;
    let game = temp.path().join("game");
    let lib = temp.path().join("store");
    let live = game.join("Binaries/Retail/MKXHook.asi");
    fs::create_dir_all(live.parent().unwrap())?;
    for (id, name) in [
        ("mkxhook", "mkxhook.zip"),
        ("mkxhook-60", "mkxhook_60only.zip"),
    ] {
        let r = catalog::find(id)?;
        let dir = library::folder(&lib, r);
        let source = library::payload(&lib, r, r.files[0]);
        import_zip(&samples.join(name), &lib)?;
        for &f in &r.files {
            fs::copy(library::payload(&lib, r, f), game.join(f.0))?;
        }
        adopt(&game, &lib, id, || true)?;
        // Simulate an interrupted old deletion after the plugin disappeared.
        fs::remove_file(&source)?;
        let items = scan(&game, &lib)?.library;
        assert!(
            items
                .iter()
                .any(|p| p.id == id && p.status == Status::Incomplete)
        );
        assert!(library::verify(&lib, r).is_err());
        if id == "mkxhook" {
            let ini = library::payload(&lib, r, r.files[1]);
            let backup = fs::read(&ini)?;
            fs::write(&ini, b"personal")?;
            assert!(remove(&lib, id).is_err());
            assert_eq!(fs::read(&ini)?, b"personal");
            fs::write(&ini, backup)?;
        }
        assert!(dir.is_dir());
    }
    let sixty = catalog::find("mkxhook-60")?;
    restore_adopted(&game, &lib, sixty.id, || true)?;
    files::check(&live, sixty.files[0])?;
    remove(&lib, "mkxhook")?;
    assert!(!lib.join("library/mkxhook").exists());
    files::check(&live, sixty.files[0])?;
    let stored = library::payload(&lib, sixty, sixty.files[0]);
    fs::write(&stored, b"do not replace")?;
    assert!(adopt(&game, &lib, sixty.id, || true).is_err());
    assert_eq!(fs::read(&stored)?, b"do not replace");
    files::check(&live, sixty.files[0])?;
    fs::remove_file(&stored)?;
    adopt(&game, &lib, sixty.id, || true)?;
    assert!(!live.exists());
    library::verify(&lib, sixty)?;
    // The automatic discovery path must repair the same situation too.
    restore_adopted(&game, &lib, sixty.id, || true)?;
    fs::remove_file(&stored)?;
    let mut data = scan(&game, &lib)?;
    custom::refresh(&game, &lib, &mut data, &[], custom::Discovery::Rescan)?;
    assert!(data.library.iter().all(|p| p.status != Status::Incomplete));
    files::check(&stored, sixty.files[0])?;
    files::check(&live, sixty.files[0])?;
    adopt(&game, &lib, sixty.id, || true)?;
    assert!(!live.exists());
    remove(&lib, sixty.id)?;
    crate::install::cache_moves(&game, &lib)?;
    assert!(scan(&game, &lib)?.library.is_empty());
    assert!(!lib.join("removed").exists());
    let path = samples.join("mkxhook_60only.zip");
    import_zip(&path, &lib)?;
    library::verify(&lib, sixty)?;
    remove(&lib, sixty.id)?;
    assert!(scan(&game, &lib)?.library.is_empty());
    Ok(())
}

fn check_return_from_backup(game: &Path, store: &Path) -> io::Result<()> {
    for id in ["frame-lab-1", "frame-lab-replay", "mkxhook", "mkxhook-60"] {
        let r = catalog::find(id)?;
        let target = tempdir()?;
        let isolated = target.path();
        let first = game.join(r.files[0].0);
        for &f in &r.files {
            files::copy_new(
                files::read(&library::payload(store, r, f))?,
                &game.join(f.0),
                f,
            )?;
        }
        adopt(game, isolated, id, || true)?;
        let archive = fs::read_dir(isolated.join("backups"))?
            .filter_map(Result::ok)
            .map(|dir| dir.path().join(id))
            .find(|dir| dir.join("previous").is_dir())
            .unwrap();
        // The first preview wrote just this primary receipt.
        fs::remove_file(archive.join("rollback-proof"))?;
        assert_eq!(adopted(game, isolated)?, [id]);
        remove(isolated, id)?;
        assert!(adopted(tempdir()?.path(), isolated)?.is_empty());
        assert!(enable_saved(tempdir()?.path(), isolated, id, || true).is_err());
        let moves = saved_installs(game, isolated)?;
        assert_eq!(moves.len(), 1);
        assert!(moves[0].can_restore() && !moves[0].restore_only);
        assert!(moves[0].package.loader.is_none());
        assert!(enable_saved(game, isolated, id, || false).is_err());
        enable_saved(game, isolated, id, || true)?;
        assert!(has_session(isolated)?);
        assert!(adopted(game, isolated)?.is_empty());
        assert!(!saved_installs(game, isolated)?[0].can_restore());
        disable(game, isolated, id, || true)?;
        assert!(!first.exists());
        assert_eq!(adopted(game, isolated)?, [id]);
        remove(isolated, id)?;
        let saved = archive.join("previous").join(r.files[0].0);
        write(&saved, b"unknown file");
        assert!(adopted(game, isolated)?.is_empty());
        assert!(enable_saved(game, isolated, id, || true).is_err());
        assert!(restore_adopted(game, isolated, id, || true).is_err());
        assert!(!first.exists());
        fs::copy(library::payload(store, r, r.files[0]), &saved)?;
        let blocked = game.join(r.files.last().unwrap().0);
        write(&blocked, b"external modification");
        assert!(enable_saved(game, isolated, id, || true).is_err());
        assert!(restore_adopted(game, isolated, id, || true).is_err());
        assert!(!saved_installs(game, isolated)?[0].can_restore());
        assert_eq!(fs::read(&blocked)?, b"external modification");
        fs::remove_file(&blocked)?;
        assert!(restore_adopted(game, isolated, id, || false).is_err());
        if r.files.len() > 1 {
            fs::copy(library::payload(store, r, r.files[0]), &first)?;
            let moves = saved_installs(game, isolated)?;
            assert!(moves[0].can_restore() && moves[0].restore_only);
            assert!(enable_saved(game, isolated, id, || true).is_err());
            fs::remove_file(&first)?;
            assert!(restore_adopted(game, isolated, id, || !blocked.exists()).is_err());
            assert!(has_session(isolated)?);
            assert!(!first.exists());
            recover(game, isolated, || true)?;
        } else {
            restore_adopted(game, isolated, id, || true)?;
        }
        assert!(!has_session(isolated)?);
        assert!(adopted(game, isolated)?.is_empty());
        for &f in &r.files {
            files::check(&game.join(f.0), f)?;
            fs::remove_file(game.join(f.0))?;
        }
    }
    Ok(())
}

fn check_legacy_replay(game: &Path, store: &Path) -> io::Result<()> {
    let temp = tempdir()?;
    let library = temp.path();
    let replay = catalog::find("frame-lab-replay")?;
    let old = replay.legacy_replay().unwrap();
    let saved = library.join("backups/session-old").join(old.id);
    // An old incomplete library must be repairable by explicit reimport.
    library::store(library, &[(&old, None)], |f, to| {
        files::copy_new(files::read(&library::payload(store, replay, f))?, to, f)
    })?;
    assert!(enable(game, library, replay.id, || true).is_err());
    assert_eq!(scan(game, library)?.library[0].status, Status::Outdated);
    assert!(!game.join(catalog::FRAME_INI.0).exists());
    library::store(library, &[(replay, None)], |f, to| {
        files::copy_new(files::read(&library::payload(store, replay, f))?, to, f)
    })?;
    assert_eq!(library::verify(library, replay)?.files.len(), 3);
    let dll = library::payload(library, replay, replay.files[1]);
    let bytes = fs::read(&dll)?;
    write(&dll, b"wrong");
    assert_eq!(scan(game, library)?.library[0].status, Status::Changed);
    write(&dll, &bytes);
    enable(game, library, replay.id, || true)?;
    files::check(&game.join(catalog::FRAME_INI.0), catalog::FRAME_INI)?;
    restore_all(game, library, || true)?;
    for &f in &old.files {
        files::copy_new(
            files::read(&library::payload(library, &old, f))?,
            &saved.join("previous").join(f.0),
            f,
        )?;
    }
    let data = serde_json::json!({
        "schema":1,"id":old.id,"game":install::identity(game)?,
        "actions":["Adopt","Adopt"]
    });
    write(
        &saved.join("receipt"),
        &install::seal(data.to_string().as_bytes())?,
    );
    write(&saved.join("active"), b"1");
    assert_eq!(adopted(game, library)?, [old.id]);
    assert!(saved_installs(game, library)?[0].restore_only);
    assert!(enable_saved(game, library, old.id, || true).is_err());
    restore_adopted(game, library, old.id, || true)?;
    for &f in &old.files {
        files::check(&game.join(f.0), f)?;
        fs::remove_file(game.join(f.0))?;
    }
    Ok(())
}

fn check_gold_dependency(game: &Path, store: &Path) -> io::Result<()> {
    let red = catalog::find("raiden-red")?;
    let gold = catalog::find("raiden-gold")?;
    let common = red.files[0];
    let config = red.files[1];
    assert_eq!(common.0, catalog::MIGOTO);
    let module = game.join(common.0);
    let ini = game.join(config.0);
    let fixes = game.join("Binaries/Retail/ShaderFixes");
    let cache = game.join("Binaries/Retail/ShaderCache");
    // Gold can use the engine of an inactive Red package in the library.
    enable(game, store, gold.id, || true)?;
    assert!(fixes.is_dir());
    fs::create_dir(&cache)?;
    assert!(enable(game, store, red.id, || true).is_err());
    assert_eq!(active_code(game, store)?.len(), 1);
    files::check(&module, common)?;
    disable(game, store, gold.id, || true)?;
    assert!(!module.exists() && !ini.exists());
    assert!(!fixes.exists() && !cache.exists());
    // No directory metadata existed in the first preview.
    enable(game, store, red.id, || true)?;
    let dir = install::session(store, red);
    let raw = install::unseal(&fs::read(dir.join("receipt"))?)?;
    let mut old: serde_json::Value = serde_json::from_slice(&raw).unwrap();
    old.as_object_mut().unwrap().remove("shader_dirs");
    write(
        &dir.join("receipt"),
        &install::seal(old.to_string().as_bytes())?,
    );
    fs::remove_file(dir.join("rollback-proof"))?;
    fs::create_dir(&cache)?;
    disable(game, store, red.id, || true)?;
    assert!(fixes.is_dir() && cache.is_dir());
    // The same engine and d3dx.ini installed independently are not ours.
    for file in [common, config] {
        files::copy_new(
            files::read(&library::payload(store, red, file))?,
            &game.join(file.0),
            file,
        )?;
    }
    for r in [gold, red] {
        enable(game, store, r.id, || true)?;
        disable(game, store, r.id, || true)?;
        files::check(&module, common)?;
        files::check(&ini, config)?;
        assert!(fixes.is_dir() && cache.is_dir());
    }
    fs::remove_dir(&cache)?;
    fs::remove_dir(&fixes)?;
    enable(game, store, red.id, || true)?;
    write(&cache.join("retained.bin"), b"new cache");
    write(&fixes.join("manual.ini"), b"external");
    disable(game, store, red.id, || true)?;
    assert_eq!(fs::read(fixes.join("manual.ini"))?, b"external");
    assert_eq!(fs::read(cache.join("retained.bin"))?, b"new cache");
    write(&module, b"user file");
    assert!(enable(game, store, gold.id, || true).is_err());
    assert_eq!(fs::read(&module)?, b"user file");
    fs::remove_file(&module)?;
    fs::remove_file(ini)?;
    Ok(())
}

#[test]
fn recursive_shader_inputs_are_reported_without_reading_files() {
    let game = tempdir().unwrap();
    let mods = game.path().join(catalog::RETAIL).join("Mods");
    assert!(!extra_shader_files(game.path()).unwrap());
    write(&mods.join("desktop.ini"), b"test");
    write(&mods.join("DISABLED-Example/mod.ini"), b"disabled");
    assert!(!extra_shader_files(game.path()).unwrap());
    write(&mods.join("example/sub/foo.ini"), b"check");
    assert!(extra_shader_files(game.path()).unwrap());
}

fn fixtures() -> io::Result<(PathBuf, Vec<PathBuf>)> {
    let root = PathBuf::from(std::env::var_os("MKX_MOD_SAMPLES").unwrap());
    let stock = PathBuf::from(std::env::var_os("MKX_STOCK_ROOT").unwrap());
    let mut zips = vec![];
    for dir in [root.clone(), root.join("skins")] {
        for entry in fs::read_dir(dir)? {
            let path = entry?.path();
            if path
                .extension()
                .is_some_and(|s| s.eq_ignore_ascii_case("zip"))
            {
                zips.push(path);
            }
        }
    }
    zips.sort();
    Ok((stock, zips))
}

#[test]
#[ignore = "uses local fixture archives on a disposable copy, never starts the game"]
fn sample_manager_combinations() -> io::Result<()> {
    let (stock, zips) = fixtures()?;
    let t = tempdir()?;
    let game = t.path().join("game");
    let store = t.path().join("library");
    for zip in zips {
        import_zip(&zip, &store)?;
    }
    copy_resource(&stock, &game, catalog::BUNDLED)?;
    let mut states = vec![vec![]];
    // Reflected mixed-radix order visits every possible compatible set
    // exactly once, changing only one family at a time. Large assets toggle
    // least often, just as when switching individual mods between games.
    for family in [
        &["", "frame-lab-1", "frame-lab-replay"][..],
        &["", "mkxhook", "mkxhook-60"],
        &["", "raiden-red", "raiden-gold"],
        &["", "human-smoke"],
        &["", "bright-training"],
    ] {
        let mut preceding = std::mem::take(&mut states);
        for &id in family {
            if !id.is_empty() {
                for f in &catalog::find(id)?.files {
                    if let Some(base) = catalog::original(f.0) {
                        copy_resource(&stock, &game, base)?;
                    }
                }
            }
            states.extend(preceding.iter().cloned().map(|mut row| {
                row.push(id);
                row
            }));
            preceding.reverse();
        }
    }
    assert_eq!(states.len(), 108);
    assert_eq!(
        states
            .iter()
            .collect::<std::collections::BTreeSet<_>>()
            .len(),
        108
    );
    for pair in states.windows(2) {
        let changes: Vec<_> = pair[0]
            .iter()
            .zip(&pair[1])
            .filter(|(a, b)| a != b)
            .collect();
        assert_eq!(changes.len(), 1);
        let (&old, &new) = changes[0];
        if !old.is_empty() {
            disable(&game, &store, old, || true)?;
        }
        if !new.is_empty() {
            enable(&game, &store, new, || true)
                .unwrap_or_else(|e| panic!("could not activate {new} in {:?}: {e}", pair[1]));
        }
        let mut expected = Vec::new();
        for &id in pair[1].iter().filter(|id| !id.is_empty()) {
            let r = catalog::find(id)?;
            for &f in &r.files {
                let target = game.join(f.0);
                let current = r.installed(f);
                if r.kind == Kind::Patch && id != new {
                    assert_eq!(fs::metadata(target)?.len(), current.1);
                } else {
                    files::check(&target, current)?;
                }
                expected.push(f.0.to_owned());
            }
        }
        let mut reserved = install::active_paths(&store)?;
        reserved.sort();
        expected.sort();
        assert_eq!(reserved, expected);
    }
    restore_all(&game, &store, || true)?;
    assert!(!has_session(&store)?);
    for r in catalog::all().iter().filter(|r| r.kind != Kind::Skin) {
        for f in &r.files {
            if let Some(base) = catalog::original(f.0) {
                files::check(&game.join(f.0), base)?;
            } else {
                assert!(!game.join(f.0).exists());
            }
        }
    }
    files::check(&game.join(catalog::LOADER), catalog::BUNDLED)?;
    Ok(())
}

#[test]
#[ignore = "reads the developer's supplied ZIP fixtures and selected stock assets, writes only inside a temporary directory"]
fn sample_archive_lifecycle() -> io::Result<()> {
    let (stock, zips) = fixtures()?;
    let t = tempdir()?;
    let game = t.path().join("game");
    let store = t.path().join("library");
    let real = scan(&stock, &store)?;
    assert!(!store.exists());
    let mut ids = vec![];
    let mut replay_zip = None;
    for zip in &zips {
        let meta = inspect_zip(zip).unwrap_or_else(|e| panic!("inspection of {zip:?}: {e}"));
        let packages = import_zip(zip, &store).unwrap_or_else(|e| panic!("import of {zip:?}: {e}"));
        assert_eq!(meta.len(), packages.len());
        if meta.iter().any(|p| p.id == "frame-lab-replay") {
            replay_zip = Some(zip.as_path());
        }
        ids.extend(packages.iter().map(|p| p.id.clone()));
    }
    assert_eq!(zips.len(), 10);
    assert_eq!(ids.len(), 12);
    assert_ne!(
        real.installed
            .iter()
            .filter(|p| p.kind == Kind::Loader)
            .count(),
        0
    );
    fs::create_dir(&game)?;
    let frame = catalog::find("frame-lab-1")?;
    assert!(enable(&game, &store, frame.id, || true).is_err());
    assert!(!game.join(frame.files[0].0).exists());
    copy_resource(&stock, &game, catalog::BUNDLED)?;
    check_custom_settings(&game, &store)?;
    check_variant_selection(&game, &store, replay_zip.unwrap())?;
    check_return_from_backup(&game, &store)?;
    check_legacy_replay(&game, &store)?;
    check_gold_dependency(&game, &store)?;
    // Cancel after the helper DLL is on disk, before registering the ASI.
    let dll = game.join(frame.files[1].0);
    let interrupted = enable(&game, &store, frame.id, || !dll.exists()).unwrap_err();
    assert_eq!(interrupted.kind(), ErrorKind::WouldBlock);
    assert!(dll.exists());
    assert!(!game.join(frame.files[0].0).exists());
    assert!(scan(&game, &store)?.pending);
    assert!(active_code(&game, &store).is_err());
    assert!(enable(&game, &store, "mkxhook", || true).is_err());
    assert!(restore_all(&game, &store, || false).is_err());
    assert!(dll.exists());
    restore_all(&game, &store, || true)?;
    assert!(!dll.exists());
    assert!(!scan(&game, &store)?.pending);
    enable(&game, &store, frame.id, || true)?;
    assert!(!scan(&game, &store)?.pending);
    write(&game.join(catalog::LOADER), b"changed while active");
    assert!(active_code(&game, &store).is_err());
    assert!(scan(&game, &store)?.pending);
    restore_all(&game, &store, || true)?;
    assert_eq!(
        fs::read(game.join(catalog::LOADER))?,
        b"changed while active"
    );
    fs::remove_file(game.join(catalog::LOADER))?;
    copy_resource(&stock, &game, catalog::BUNDLED)?;
    for r in catalog::all() {
        for file in &r.files {
            if let Some(base) = catalog::original(file.0) {
                copy_resource(&stock, &game, base)?;
            }
        }
    }
    let before = scan(&game, &store)?;
    assert_eq!(before.library.len(), 12);
    for id in &ids {
        let info = catalog::find(id)?;
        if info.kind == Kind::Skin {
            let item = before.library.iter().find(|p| p.id == *id).unwrap();
            assert_eq!(item.status, Status::Ready);
            assert!(item.conflicts.is_empty());
        }
        enable(&game, &store, id, || true).unwrap_or_else(|e| panic!("enable {id}: {e}"));
        for &f in &info.files {
            files::check(&game.join(f.0), info.installed(f))?;
        }
        if id == "mkxhook" {
            assert_eq!(
                active_code(&game, &store)?[0].path,
                "Binaries/Retail/MKXHook.asi"
            );
            assert!(enable(&game, &store, "mkxhook-60", || true).is_err());
            assert!(remove(&store, id).is_err());
        }
        if id == "raiden-red" {
            assert!(enable(&game, &store, "raiden-gold", || true).is_err());
        }
        if id == "raiden-b-3d" {
            let dir = install::session(&store, info);
            let file = info.files[0];
            let target = game.join(file.0);
            // Exercise the same recovery path as a legacy single-receipt installation.
            fs::remove_file(dir.join("rollback-proof"))?;
            write(&dir.join("receipt"), b"torn journal");
            assert!(restore_all(&game, &store, || true).is_err());
            assert!(scan(&game, &store)?.pending);
            write(&target, b"manual changes");
            assert!(recover(&game, &store, || true).is_err());
            assert_eq!(fs::read(&target)?, b"manual changes");
            fs::copy(library::payload(&store, info, file), &target)?;
            let staged = dir.join("next").join(file.0);
            write(&staged, b"corrupt");
            assert!(recover(&game, &store, || true).is_err());
            files::check(&target, file)?;
            fs::copy(&target, &staged)?;
            recover(&game, &store, || true)?;
        } else if id == "human-smoke" {
            let dir = install::session(&store, info);
            let file = info.files[0];
            let base = catalog::original(file.0).unwrap();
            let backup = store.join("backups/originals").join(base.2);
            let target = game.join(file.0);
            fs::remove_file(dir.join("receipt"))?;
            write(&backup, b"corrupt backup");
            assert!(recover(&game, &store, || true).is_err());
            files::check(&target, info.installed(file))?;
            fs::copy(stock.join(file.0), &backup)?;
            recover(&game, &store, || true)?;
        } else if id == "bright-training" {
            // Closing the hub before MKX ever opens must also restore all
            // four assets, without a plugin handshake or a running game.
            restore_all(&game, &store, || true)?;
        } else {
            disable(&game, &store, id, || true).unwrap_or_else(|e| panic!("disable {id}: {e}"));
        }
        assert!(!has_session(&store)?);
        for f in &info.files {
            if let Some(base) = catalog::original(f.0) {
                files::check(&game.join(base.0), base)?;
            } else {
                assert!(!game.join(f.0).exists())
            }
        }
        files::check(&game.join(catalog::LOADER), catalog::BUNDLED)?;
    }
    assert_eq!(fs::read_dir(store.join("backups/originals"))?.count(), 8);
    for &file in &frame.files {
        copy_resource(&library::folder(&store, frame).join("files"), &game, file)?;
    }
    let package = library::folder(&store, frame);
    let extra = package.join("files/Binaries/Retail/notes.txt");
    write(&extra, b"manual");
    assert_eq!(
        remove(&store, frame.id).unwrap_err().to_string(),
        "package-extra-files"
    );
    assert_eq!(fs::read(&extra)?, b"manual");
    library::verify(&store, frame)?;
    fs::remove_file(extra)?;
    remove(&store, frame.id)?;
    assert!(!package.exists());
    assert!(!store.join("removed").exists());
    for &file in &frame.files {
        files::check(&game.join(file.0), file)?;
    }
    adopt(&game, &store, frame.id, || true)?;
    assert!(frame.files.iter().all(|f| !game.join(f.0).exists()));
    enable(&game, &store, frame.id, || true)?;
    let bad = game.join(frame.files[1].0);
    write(&bad, b"replacement");
    assert!(active_code(&game, &store).is_err());
    let snap = scan(&game, &store)?;
    assert!(snap.pending);
    let affected = snap.library.iter().find(|p| p.id == frame.id).unwrap();
    assert_eq!(affected.status, Status::Changed);
    assert_eq!(affected.conflicts, [frame.files[1].0]);
    assert!(restore_all(&game, &store, || true).is_err());
    assert!(!game.join(frame.files[0].0).exists());
    assert_eq!(fs::read(&bad)?, b"replacement");
    fs::copy(library::payload(&store, frame, frame.files[1]), &bad)?;
    restore_all(&game, &store, || true)?;
    restore_all(&game, &store, || true)?;
    let target = game.join("Asset/CHAR_Raiden_B.xxx");
    write(&target, b"unknown update");
    assert!(enable(&game, &store, "raiden-b-3d", || true).is_err());
    assert_eq!(fs::read(target)?, b"unknown update");
    let manifest = library::folder(&store, frame).join("manifest.json");
    write(&manifest, b"{\"id\":\"../../test\"}");
    assert!(enable(&game, &store, frame.id, || true).is_err());
    assert!(!game.join(frame.files[0].0).exists());
    Ok(())
}

#[test]
#[ignore = "uses copied loader fixtures as data only"]
fn sample_loader_switch_and_failure_recovery() -> io::Result<()> {
    use crate::loader::{self, State};
    let (stock, zips) = fixtures()?;
    let bundle = stock.join(catalog::LOADER);
    for legacy in zips.iter().filter(|z| {
        z.file_name()
            .unwrap()
            .to_string_lossy()
            .to_ascii_lowercase()
            .starts_with("mkxhook")
    }) {
        for bound in [true, false] {
            let tmp = tempdir()?;
            let game = tmp.path().join("game");
            let lib = tmp.path().join("mods");
            let p = import_zip(legacy, &lib)?.remove(0);
            let dll = game.join(catalog::LOADER);
            let ini = game.join(catalog::RETAIL).join("dinput8.ini");
            let data = fs::read(
                lib.join("loaders")
                    .join(format!("{}.dll", p.loader.as_ref().unwrap())),
            )?;
            write(&dll, &data);
            if bound {
                write(&ini, b"owner config");
            }
            assert_eq!(loader::state(&game, &lib)?, State::Legacy);
            assert!(loader::use_bundled(&game, &lib, &bundle, || false).is_err());
            assert!(loader::use_bundled(&game, &lib, &dll, || true).is_err());
            assert_eq!(fs::read(&dll)?, data);
            loader::use_bundled(&game, &lib, &bundle, || true)?;
            assert_eq!(loader::state(&game, &lib)?, State::Replaced);
            files::check(&dll, catalog::BUNDLED)?;
            if !bound {
                write(&ini, b"added by user");
                assert!(loader::needs_disconnect(&game, &lib)?);
                assert!(loader::restore(&game, &lib, || true).is_err());
                assert_eq!(fs::read(&ini)?, b"added by user");
                fs::remove_file(&ini)?;
            }
            enable(&game, &lib, &p.id, || true)?;
            assert!(loader::restore(&game, &lib, || true).is_err());
            disable(&game, &lib, &p.id, || true)?;
            // A working installation must not block recovery of a missing
            // loader. The backup and any configuration stay unchanged.
            enable(&game, &lib, &p.id, || true)?;
            fs::remove_file(&dll)?;
            let missing = loader::review(&game, &lib)?;
            assert_eq!(missing, loader::Change::Missing);
            assert!(loader::reconcile(&game, &lib, &bundle, &missing, || false).is_err());
            assert!(
                loader::reconcile(
                    &game,
                    &lib,
                    &lib.join("backups/previous-loader/original.bin"),
                    &missing,
                    || true
                )
                .is_err()
            );
            assert!(!dll.exists());
            loader::reconcile(&game, &lib, &bundle, &missing, || true)?;
            assert_eq!(loader::state(&game, &lib)?, State::Replaced);
            assert!(!scan(&game, &lib)?.pending);
            assert!(has_session(&lib)?);
            disable(&game, &lib, &p.id, || true)?;
            let marker = lib.join("backups/previous-loader/receipt");
            write(&marker, b"torn");
            write(&dll, b"file from another installer");
            assert!(loader::restore(&game, &lib, || true).is_err());
            assert_eq!(fs::read(&dll)?, b"file from another installer");
            fs::remove_file(&dll)?;
            assert_eq!(loader::state(&game, &lib)?, State::Interrupted);
            loader::restore(&game, &lib, || true)?;
            assert_eq!(fs::read(&dll)?, data);
            loader::use_bundled(&game, &lib, &bundle, || true)?;
            write(&dll, b"manual loader");
            let change = loader::review(&game, &lib)?;
            write(&dll, b"other loader");
            assert!(loader::reconcile(&game, &lib, &bundle, &change, || true).is_err());
            loader::reconcile(&game, &lib, &bundle, &loader::review(&game, &lib)?, || true)?;
            assert_eq!(loader::state(&game, &lib)?, State::Foreign);
            assert_eq!(fs::read(&dll)?, b"other loader");
            assert!(!loader::has_backup(&lib)?);
            if bound {
                assert_eq!(fs::read(&ini)?, b"owner config");
            }
        }
    }
    Ok(())
}
