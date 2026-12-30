//! A library copy, the active journal and the files in MKX have independent
//! lifetimes. All paths here belong to disposable installations.
use super::tests::{plugin, skin, write};
use super::*;
use crate::reconcile::{Problem, inventory, repair};
use tempfile::tempdir;

const COSTUME: &str = "Asset/CHAR_Fixture_B.xxx";

fn costume(root: &Path) -> io::Result<(PathBuf, PathBuf, Package)> {
    let game = root.join("game");
    let lib = root.join("store");
    let src = root.join("input").join(COSTUME);
    write(&game.join(COSTUME), &skin(1));
    write(&src, &skin(2));
    let mut items = inspect(&src)?;
    import_reviewed(&src, &lib, &items)?;
    let item = items.remove(0);
    enable(&game, &lib, &item.id, || true)?;
    Ok((game, lib, item))
}

fn review(game: &Path, lib: &Path, p: &Package) -> io::Result<Vec<Problem>> {
    let (mut current, problems) = inventory(game, lib, || true)?;
    assert!(current.pending);
    assert_eq!(problems.len(), 1);
    assert_eq!(problems[0].id(), p.id);
    assert!(problems[0].library_missing());
    refresh(game, lib, &mut current, &[], Discovery::Initial)?;
    let item = current
        .library
        .iter()
        .find(|other| other.id == p.id)
        .unwrap();
    assert_eq!(item.name, p.name);
    assert_eq!(item.files, p.files);
    assert_eq!(item.status, Status::Changed);
    Ok(problems)
}

#[test]
fn missing_custom_copy_keeps_ownership_until_confirmed_rollback() -> io::Result<()> {
    let temp = tempdir()?;
    let (game, lib, p) = costume(temp.path())?;
    let dir = directory(&lib, "library", &p.id)?;
    let saved = temp.path().join("outside");
    fs::rename(&dir, &saved)?;
    let issues = review(&game, &lib, &p)?;
    assert!(issues[0].files_intact());
    assert!(!dir.exists() && has_session(&lib)?);
    assert_eq!(fs::read(game.join(COSTUME))?, skin(2));
    assert!(repair(&game, &lib, &issues, || false).is_err());
    fs::rename(&saved, &dir)?;
    assert!(repair(&game, &lib, &issues, || true).is_err());
    assert!(has_session(&lib)?);
    assert_eq!(fs::read(game.join(COSTUME))?, skin(2));
    fs::rename(&dir, &saved)?;
    let issues = review(&game, &lib, &p)?;
    repair(&game, &lib, &issues, || true)?;
    assert!(!has_session(&lib)? && !dir.exists());
    assert_eq!(fs::read(game.join(COSTUME))?, skin(1));
    assert!(inventory(&game, &lib, || true)?.0.library.is_empty());
    Ok(())
}

#[test]
fn broken_copy_and_manual_game_change_are_independent() -> io::Result<()> {
    let temp = tempdir()?;
    let (game, lib, p) = costume(temp.path())?;
    let dir = directory(&lib, "library", &p.id)?;
    let path = game.join(COSTUME);
    write(&path, &skin(3));
    let (_, before) = inventory(&game, &lib, || true)?;
    assert!(!before[0].library_missing());
    // Same length, different contents. The earlier prompt is now stale even
    // though the bytes in the game have not changed since that prompt.
    write(&dir.join("files").join(COSTUME), &skin(4));
    assert!(repair(&game, &lib, &before, || true).is_err());
    let issues = review(&game, &lib, &p)?;
    assert_eq!(issues[0].changed().collect::<Vec<_>>(), [COSTUME]);
    fs::remove_file(dir.join("manifest"))?;
    let issues = review(&game, &lib, &p)?;
    repair(&game, &lib, &issues, || true)?;
    assert!(!has_session(&lib)?);
    assert_eq!(fs::read(&path)?, skin(3));
    assert_eq!(fs::read(dir.join("files").join(COSTUME))?, skin(4));
    Ok(())
}

#[cfg(unix)]
#[test]
fn linked_library_payload_is_not_followed_during_recovery() -> io::Result<()> {
    let temp = tempdir()?;
    let (game, lib, p) = costume(temp.path())?;
    let payload = directory(&lib, "library", &p.id)?
        .join("files")
        .join(COSTUME);
    let outside = temp.path().join("outside");
    fs::rename(&payload, &outside)?;
    std::os::unix::fs::symlink(&outside, &payload)?;
    let issues = review(&game, &lib, &p)?;
    repair(&game, &lib, &issues, || true)?;
    assert_eq!(fs::read(game.join(COSTUME))?, skin(1));
    assert!(payload.symlink_metadata()?.is_symlink());
    assert_eq!(fs::read(outside)?, skin(2));
    Ok(())
}

#[test]
fn a_manifest_installation_survives_loss_of_its_library_tree() -> io::Result<()> {
    let temp = tempdir()?;
    let (game, lib, other) = costume(temp.path())?;
    let source = temp.path().join("slot");
    let targets = [
        "Asset/CHAR_Example_X.xxx",
        "Asset/CHAR_Example_X.tfc",
        "Asset/CHAR_Example_X_ScriptAssets.xxx",
        "MKScript/CHAR_Example_X.mko",
    ];
    let files: Vec<_> = targets
        .iter()
        .map(|name| {
            write(&source.join(name), b"inert fixture");
            serde_json::json!({"source":name,"target":name,"action":"add"})
        })
        .collect();
    fs::create_dir_all(game.join("MKScript"))?;
    let json = serde_json::json!({"format":1,"id":"example.slot","name":"Example","version":"1","files":files});
    write(&source.join("mkxmod.json"), &serde_json::to_vec(&json)?);
    let paths = [source];
    let mut packages = package::inspect(&paths)?;
    package::import_reviewed(&paths, &lib, &packages)?;
    let p = packages.remove(0);
    package::enable(&game, &lib, &p.id, || true)?;
    let dir = package::folder(&lib, "library", &p.id)?;
    fs::remove_file(dir.join("files").join(targets[0]))?;
    assert!(review(&game, &lib, &p)?[0].files_intact());
    fs::rename(&dir, temp.path().join("outside"))?;
    let issues = review(&game, &lib, &p)?;
    assert!(package::has_session(&lib)? && !dir.exists());
    for path in targets {
        assert_eq!(fs::read(game.join(path))?, b"inert fixture");
    }
    repair(&game, &lib, &issues, || true)?;
    assert!(!package::has_session(&lib)?);
    for path in targets {
        assert!(!game.join(path).exists());
    }
    assert_eq!(fs::read(game.join(COSTUME))?, skin(2));
    disable(&game, &lib, &other.id, || true)?;
    Ok(())
}

#[test]
#[ignore = "catalog and loader fixtures read as data in a disposable game folder"]
fn missing_catalog_copy_and_manual_reimport() -> io::Result<()> {
    let temp = tempdir()?;
    let game = temp.path().join("game");
    let lib = temp.path().join("store");
    let loader = PathBuf::from(std::env::var_os("MKX_TEST_LOADER_BIN").unwrap());
    let source = PathBuf::from(std::env::var_os("MKX_MOD_SAMPLES").unwrap());
    write(&game.join(catalog::LOADER), &fs::read(loader)?);
    let p = crate::import_zip(&source.join("mkxhook.zip"), &lib)?.remove(0);
    let dir = crate::library::folder(&lib, catalog::find(&p.id)?);
    let main = game.join(&p.files[0]);
    let original = fs::read(dir.join("files").join(&p.files[0]))?;
    crate::enable(&game, &lib, &p.id, || true)?;
    fs::remove_file(dir.join("files").join(&p.files[0]))?;
    assert!(review(&game, &lib, &p)?[0].files_intact());
    fs::rename(&dir, temp.path().join("outside"))?;
    let issues = review(&game, &lib, &p)?;
    assert!(crate::has_session(&lib)? && !dir.exists());
    assert_eq!(fs::read(&main)?, original);
    repair(&game, &lib, &issues, || true)?;
    assert!(!crate::has_session(&lib)? && !main.exists());
    let (mut current, _) = inventory(&game, &lib, || true)?;
    refresh(&game, &lib, &mut current, &[], Discovery::Rescan)?;
    assert!(!dir.exists());
    // An actual manual addition is discoverable again, without reinstalling
    // the previous package or assuming ownership of the new file.
    let new_file = game.join(catalog::RETAIL).join("Example.asi");
    write(&new_file, &plugin(1));
    let (mut current, _) = inventory(&game, &lib, || true)?;
    refresh(&game, &lib, &mut current, &[], Discovery::Rescan)?;
    assert!(current.installed.iter().any(|q| is_custom(&q.id)));
    assert_eq!(fs::read(new_file)?, plugin(1));
    assert!(!dir.exists() && !has_session(&lib)?);
    Ok(())
}

#[test]
#[ignore = "uses loader as data for a temporary custom deployment"]
fn missing_plugin_copy_is_not_also_listed_as_an_unknown_manual_plugin() -> io::Result<()> {
    let temp = tempdir()?;
    let game = temp.path().join("game");
    let lib = temp.path().join("library");
    let source = temp.path().join("src/Example.asi");
    let loader = PathBuf::from(std::env::var_os("MKX_TEST_LOADER_BIN").unwrap());
    write(&game.join(catalog::LOADER), &fs::read(loader)?);
    write(&source, &plugin(1));
    let package = import_reviewed(&source, &lib, &inspect(&source)?)?.remove(0);
    enable(&game, &lib, &package.id, || true)?;
    fs::rename(
        directory(&lib, "library", &package.id)?,
        temp.path().join("missing"),
    )?;
    let (active, issues) = inventory(&game, &lib, || true)?;
    assert!(issues[0].library_missing());
    assert_eq!(active.installed.len(), 1);
    assert_eq!(active.installed[0].kind, Kind::Loader);
    write(&game.join(&package.files[0]), &plugin(2));
    let (changed, issues) = inventory(&game, &lib, || true)?;
    assert_eq!(issues[0].changed().count(), 1);
    assert!(changed.installed.iter().any(|q| q.kind == Kind::Unknown));
    Ok(())
}
