use super::*;
use std::io::Write;
use tempfile::tempdir;
use zip::{ZipWriter, write::SimpleFileOptions};

fn write(path: &Path, bytes: &[u8]) {
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, bytes).unwrap();
}

fn manifest(id: &str, path: &str) -> serde_json::Value {
    serde_json::json!({"format":1,"id":id,"name":"A test package","version":"1.0",
        "files":[{"source":"example.xxx","target":path,"action":"replace"}]})
}
fn store_manifest(path: &Path, v: &serde_json::Value) {
    write(&path.join(FORMAT), &serde_json::to_vec_pretty(v).unwrap());
}

#[test]
fn explicit_format_matches_its_folder_and_zip_and_requires_the_approved_bytes() -> io::Result<()> {
    let t = tempdir()?;
    let src = t.path().join("folder");
    let lib = t.path().join("lib");
    let zip = t.path().join("example.zip");
    let base = manifest("demo.costume", "Asset/CHAR_Sonya_A.xxx");
    store_manifest(&src, &base);
    write(&src.join("example.xxx"), b"example");
    let mut z = ZipWriter::new(fs::File::create(&zip)?);
    for f in [FORMAT, "example.xxx"] {
        z.start_file(format!("wrapper/{f}"), SimpleFileOptions::default())?;
        z.write_all(&fs::read(src.join(f))?)?;
    }
    z.finish()?;
    let expected = inspect(std::slice::from_ref(&src))?;
    assert_eq!(expected[0].name, "A test package 1.0");
    assert_eq!(expected, inspect(&[src.join(FORMAT)])?);
    let from_archive = inspect(&[zip])?;
    assert_eq!(expected[0].files, from_archive[0].files);
    assert_eq!(expected[0].sha256, from_archive[0].sha256);
    write(&src.join("example.xxx"), b"changed");
    assert!(import_reviewed(std::slice::from_ref(&src), &lib, &expected).is_err());
    assert!(!lib.exists());
    write(&src.join("example.xxx"), b"example");
    import_reviewed(&[src], &lib, &expected)?;
    let dir = folder(&lib, "library", &expected[0].id)?;
    write(&dir.join("unrelated"), b"mine");
    assert!(remove(&lib, &expected[0].id).is_err());
    assert!(dir.join("files").join(&expected[0].files[0]).is_file());
    fs::remove_file(dir.join("unrelated"))?;
    remove(&lib, &expected[0].id)?;
    assert!(!dir.exists());
    Ok(())
}

#[test]
fn manifest_is_not_a_permission_to_write_arbitrary_files() -> io::Result<()> {
    let t = tempdir()?;
    let src = t.path().join("input");
    write(&src.join("example.xxx"), b"example");
    let input = std::slice::from_ref(&src);
    let target = "Asset/CHAR_Sonya_A.xxx";
    for path in [
        "../other.xxx",
        "Asset/../other.xxx",
        "Asset/aux.xxx",
        "Binaries/Retail/MK10.exe",
        "Binaries/Retail/dinput8.dll",
        "C:/other.xxx",
        "Asset/extra.xxx",
        "Asset/unlisted.xxx",
        "X64TOC.txt",
        "Asset/CHAR_New_Z.xxx",
    ] {
        store_manifest(&src, &manifest("game.pack", path));
        assert!(inspect(input).is_err(), "{path}");
    }
    for key in ["original_sha256", "sha256", "result_sha256", "command"] {
        let mut v = manifest("org.sample", target);
        v["files"][0][key] = serde_json::json!("0".repeat(64));
        store_manifest(&src, &v);
        assert!(inspect(input).is_err(), "{key}");
    }
    let mut v = manifest("org.sample", target);
    v["files"][0]["action"] = serde_json::json!("add");
    store_manifest(&src, &v);
    assert!(inspect(input).is_err());
    Ok(())
}

fn make_game(stock: &Path, root: &Path, p: &Package) -> io::Result<()> {
    for name in p.files.iter().map(|n| n.as_str()).chain([catalog::LOADER]) {
        let dest = root.join(name);
        fs::create_dir_all(dest.parent().unwrap())?;
        if stock.join(name).is_file() && !dest.exists() {
            fs::copy(stock.join(name), dest)?;
        }
    }
    Ok(())
}
fn check_clean(root: &Path, p: &Package) -> io::Result<()> {
    for name in &p.files {
        if let Some(base) = catalog::original(name) {
            files::check(&root.join(name), base)?;
        } else {
            assert!(!root.join(name).exists(), "{name}")
        }
    }
    Ok(())
}

#[test]
#[ignore = "reads the supplied fixtures without launching the game or any package code"]
fn compound_packages_round_trip_and_recover_untouched_originals() -> io::Result<()> {
    let stock = PathBuf::from(std::env::var_os("MKX_STOCK_ROOT").unwrap());
    let mods = PathBuf::from(std::env::var_os("MKX_EXTRA_MODS").unwrap()).join("skins");
    let t = tempdir()?;
    let game = t.path().join("game");
    let lib = t.path().join("mods");
    let mut red: Option<String> = None;
    for (name, count) in [
        ("MKX Raiden Red", 1),
        ("MKX_Raiden_Kintsugi", 2),
        ("MKX_Fire", 1),
        ("KILLER", 1),
        ("scorp.zip", 1),
        ("Bright Training", 1),
        ("Human Smoke", 1),
    ] {
        let src = fs::read_dir(&mods)?
            .filter_map(Result::ok)
            .map(|p| p.path())
            .find(|p| p.file_name().unwrap().to_string_lossy().starts_with(name))
            .unwrap();
        let paths = [src];
        let review = inspect(&paths).unwrap_or_else(|e| panic!("review {name}: {e:?}"));
        assert_eq!(review.len(), count);
        let mut categories = review.iter().map(Package::category).collect::<Vec<_>>();
        categories.sort();
        use crate::Category::{Arena, Effect, Skin};
        match name {
            "Bright Training" => assert_eq!(categories, [Arena]),
            "MKX_Fire" | "MKX Raiden Red" => assert_eq!(categories, [Effect]),
            "MKX_Raiden_Kintsugi" => assert_eq!(categories, [Skin, Effect]),
            _ => assert_eq!(categories, [Skin]),
        }
        let installed = import_reviewed(&paths, &lib, &review)
            .unwrap_or_else(|e| panic!("store {name}: {e:?}"));
        assert_eq!(installed, review);
        for p in &review {
            make_game(&stock, &game, p)?;
            if name == "KILLER" {
                assert_eq!(p.files.len(), 10)
            }
            if name == "scorp.zip" {
                assert_eq!(p.files.len(), 2)
            }
            if name == "MKX_Fire" {
                assert!(
                    p.files
                        .iter()
                        .any(|f| f == "Binaries/Retail/z_3dmigoto.asi")
                );
                assert!(!p.files.iter().any(|f| f.ends_with(".dll")))
            }
            assert!(is_package(&p.id));
            enable(&game, &lib, &p.id, || true)
                .unwrap_or_else(|e| panic!("enable {name} {:?}: {e:?}", p.name));
            verify_active(&game, &lib)?;
            for target in &p.files {
                assert!(game.join(target).is_file(), "{target}");
            }
            if name == "MKX_Fire" {
                assert!(enable(&game, &lib, red.as_ref().unwrap(), || true).is_err());
            }
            if name == "MKX Raiden Red" {
                red = Some(p.id.clone())
            }
            if name == "KILLER" {
                assert!(disable(&game, &lib, &p.id, || false).is_err());
                fs::remove_file(folder(&lib, "sessions", &p.id)?.join("receipt"))?;
                assert!(restore_all(&game, &lib, || true, false).is_err());
                restore_all(&game, &lib, || true, true)?;
            } else {
                disable(&game, &lib, &p.id, || true)?;
            }
            check_clean(&game, p)?;
            assert!(!has_session(&lib)?);
            assert!(folder(&lib, "library", &p.id)?.join("package").is_file());
            if name == "KILLER" {
                // A manual copy with a complete library equivalent is removable
                // only when all originals can actually be recovered.
                let dir = folder(&lib, "library", &p.id)?;
                let doc = Document::from_dir(&dir, &p.id)?;
                for m in &doc.files {
                    fs::copy(
                        dir.join("files").join(m.payload_name()),
                        game.join(&m.data.target),
                    )?;
                }
                let target = "Config/Coalesced.ini";
                let (_, _, sha) = stock::lookup(target).unwrap();
                let backup = lib.join("backups/originals").join(sha);
                fs::remove_file(&backup)?;
                let mut scanned = Snapshot::default();
                merge(&game, &lib, &mut scanned)?;
                let manual = scanned.installed.iter().find(|q| q.id == p.id).unwrap();
                assert!(manual.needs_original());
                assert_eq!(manual.conflicts, [target]);
                assert!(detach(&game, &lib, &p.id, || true).is_err());
                assert!(!has_session(&lib)?);
                crate::originals::save(&game, &lib, target, &stock.join(target))?;
                detach(&game, &lib, &p.id, || true)?;
                check_clean(&game, p)?;
            }
            if name == "MKX Raiden Red" {
                let dir = folder(&lib, "library", &p.id)?;
                let doc = Document::from_dir(&dir, &p.id)?;
                for m in &doc.files {
                    let dest = game.join(&m.data.target);
                    fs::create_dir_all(dest.parent().unwrap())?;
                    fs::copy(dir.join("files").join(m.payload_name()), dest)?;
                }
                let mut scanned = crate::scan(&game, &lib)?;
                super::super::merge(&game, &lib, &mut scanned)?;
                merge(&game, &lib, &mut scanned)?;
                super::super::refresh(
                    &game,
                    &lib,
                    &mut scanned,
                    &[],
                    super::super::Discovery::Initial,
                )?;
                assert_eq!(scanned.installed.iter().filter(|q| q.id == p.id).count(), 1);
                detach(&game, &lib, &p.id, || true)?;
                check_clean(&game, p)?;
            }
            if name == "scorp.zip" {
                let script = game.join("MKScript/TRAIT_Scorpion2.mko");
                write(&script, b"foreign");
                assert!(enable(&game, &lib, &p.id, || true).is_err());
                assert_eq!(fs::read(&script)?, b"foreign");
                assert!(!has_session(&lib)?);
            }
        }
    }
    Ok(())
}

#[test]
fn missing_dependencies_and_missing_originals_are_reported() -> io::Result<()> {
    let t = tempdir()?;
    let game = t.path().join("game");
    let lib = t.path().join("lib");
    let src = t.path().join("input");
    let add = |id: &str, slot: &str, dependencies: &[&str]| -> io::Result<Package> {
        let target = format!("Asset/CHAR_{slot}_A.xxx");
        let p = stock::lookup(&target).unwrap();
        let data = manifest(id, &target);
        let mut v = data;
        v["requires"] = serde_json::json!(dependencies);
        v["files"][0]["original_sha256"] = serde_json::json!(p.2);
        store_manifest(&src, &v);
        write(&src.join("example.xxx"), b"unusable");
        let paths = std::slice::from_ref(&src);
        let mut items = inspect(paths)?;
        import_reviewed(paths, &lib, &items)?;
        Ok(items.remove(0))
    };
    fs::create_dir(&game)?;
    let a = add("a", "Sonya", &[])?;
    let b = add("b", "Raiden", &["a"])?;
    assert_eq!(
        activation_order(&lib, &[b.id.clone(), a.id.clone()])?,
        [a.id.clone(), b.id.clone()]
    );
    assert!(activation_order(&lib, std::slice::from_ref(&b.id)).is_err());
    let mut s = Snapshot::default();
    merge(&game, &lib, &mut s)?;
    assert!(
        s.library
            .iter()
            .find(|p| p.id == b.id)
            .unwrap()
            .conflicts
            .contains(&"requires/a".into())
    );
    assert!(enable(&game, &lib, &a.id, || true).is_err());
    assert!(!has_session(&lib)?);
    Ok(())
}

#[test]
#[ignore = "verified loader fixture with inert ASIs in a temporary game directory"]
fn missing_provider_blocks_dependent_without_removing_it_until_confirmation() -> io::Result<()> {
    use crate::reconcile::{inventory, repair};
    let t = tempdir()?;
    let game = t.path().join("game");
    let store = t.path().join("store");
    let bin = PathBuf::from(std::env::var_os("MKX_TEST_LOADER_BIN").unwrap());
    write(&game.join(catalog::LOADER), &fs::read(bin)?);
    let add = |id: &str, requires: &[&str]| -> io::Result<Package> {
        let path = t.path().join(id);
        write(
            &path.join(format!("{id}.asi")),
            &super::super::tests::plugin(1),
        );
        store_manifest(
            &path,
            &serde_json::json!({"format":1,"id":id,"name":id,"version":"1.0",
            "requires":requires,"files":[{"source":format!("{id}.asi"),"target":format!("Binaries/Retail/{id}.asi"),"action":"add"}]}),
        );
        let paths = std::slice::from_ref(&path);
        let mut items = inspect(paths)?;
        import_reviewed(paths, &store, &items)?;
        let p = items.remove(0);
        enable(&game, &store, &p.id, || true)?;
        Ok(p)
    };
    let a = add("base", &[])?;
    let b = add("follower", &["base"])?;
    let c = add("other", &[])?;
    let base = game.join(&a.files[0]);
    let other = game.join(&c.files[0]);
    let follower = game.join(&b.files[0]);
    let bytes = fs::read(&base)?;
    assert!(!inventory(&game, &store, || true)?.0.pending);
    fs::remove_file(&base)?;
    let (view, problems) = inventory(&game, &store, || true)?;
    assert!(view.pending && follower.exists() && other.exists());
    assert_eq!(problems.len(), 1);
    assert_eq!(problems[0].id(), b.id);
    assert!(verify_active(&game, &store).is_err());
    assert_eq!(
        view.library
            .iter()
            .find(|p| p.id == b.id)
            .unwrap()
            .conflicts,
        ["requires/base"]
    );
    enable(&game, &store, &a.id, || true).expect_err("repair is still pending");
    repair(&game, &store, &problems, || true)?;
    assert!(!follower.exists() && other.exists());
    verify_active(&game, &store)?;
    enable(&game, &store, &a.id, || true)?;
    assert_eq!(fs::read(base)?, bytes);
    Ok(())
}

#[test]
fn online_status_is_author_metadata_and_legacy_id_does_not_change() -> io::Result<()> {
    let t = tempdir()?;
    let src = t.path().join("folder");
    let lib = t.path().join("library");
    let mut m = manifest("demo.costume", "Asset/CHAR_Sonya_A.xxx");
    store_manifest(&src, &m);
    write(&src.join("example.xxx"), b"example");
    let paths = std::slice::from_ref(&src);
    let initial = inspect(paths)?;
    assert_eq!(initial[0].online, OnlineStatus::Untested);
    let mut source = Source::open(paths)?;
    let doc = plan::build(&mut source)?.unwrap().remove(0);
    let old_bytes = serde_json::to_string(&doc).unwrap();
    assert!(old_bytes.starts_with("{\"version\""));
    assert!(!old_bytes.contains("online"));
    let old_id = doc.id()?;
    for (name, status) in [
        ("untested", OnlineStatus::Untested),
        ("tested", OnlineStatus::Tested),
        ("not_recommended", OnlineStatus::NotRecommended),
        ("incompatible", OnlineStatus::Incompatible),
    ] {
        m["online"] = serde_json::json!(name);
        store_manifest(&src, &m);
        let item = inspect(paths)?.remove(0);
        assert_eq!(item.online, status);
        assert_eq!(item.id == old_id, status == OnlineStatus::Untested);
        assert_eq!(item.files, initial[0].files);
        assert_eq!(item.kind, initial[0].kind);
        import_reviewed(paths, &lib, std::slice::from_ref(&item))?;
        let restored = Document::from_dir(&folder(&lib, "library", &item.id)?, &item.id)?;
        assert_eq!(restored.describe()?, item);
    }
    for bad in [
        serde_json::json!("allowed"),
        serde_json::json!(true),
        serde_json::Value::Null,
    ] {
        m["online"] = bad;
        store_manifest(&src, &m);
        assert_eq!(
            inspect(paths).unwrap_err().to_string(),
            "bad-package-manifest"
        );
    }
    Ok(())
}

#[test]
fn one_review_for_repacked_sources_and_distinct_sidecars() -> io::Result<()> {
    let t = tempdir()?;
    let src = t.path().join("Mod A");
    let zip = t.path().join("other-name.zip");
    let lib = t.path().join("library");
    let m = manifest("demo.costume", "Asset/CHAR_Sonya_A.xxx");
    store_manifest(&src, &m);
    write(&src.join("example.xxx"), b"example");
    let code = super::super::tests::plugin(1);
    let other = t.path().join("plugin");
    write(&other.join("Example.asi"), &code);
    write(&other.join("Example.ini"), b"value=1");
    let folder = t.path().join("loose");
    write(&folder.join("Example.asi"), &code);
    write(&folder.join("Example.ini"), b"value=2");
    super::super::tests::archive(
        &zip,
        &[
            ("nested/mkxmod.json", &serde_json::to_vec(&m)?),
            ("nested/example.xxx", b"example"),
        ],
    );
    let first = review(&[src.clone(), zip.clone(), other.clone()], &lib)?;
    assert_eq!(first.additions().len(), 2);
    assert_eq!(first.skipped(), 1);
    assert!(!lib.exists());
    first.commit(&lib)?;
    let duplicate = review(&[zip.clone(), other.join("Example.asi")], &lib)?;
    assert!(duplicate.additions().is_empty());
    assert_eq!(duplicate.skipped(), 2);
    duplicate.commit(&lib)?;
    assert_eq!(list(&lib, "library")?.len(), 1);
    assert_eq!(crate::custom::ids(&lib, "library")?.len(), 1);
    let mixed = review(
        &[
            src,
            folder.join("Example.asi"),
            folder.join("Example.ini"),
            zip,
        ],
        &lib,
    )?;
    assert_eq!(mixed.skipped(), 2);
    assert_eq!(mixed.additions().len(), 1);
    mixed.commit(&lib)?;
    assert_eq!(list(&lib, "library")?.len(), 1);
    assert_eq!(crate::custom::ids(&lib, "library")?.len(), 2);
    Ok(())
}

#[test]
fn renamed_compound_zip_and_numbered_skins_are_not_imported_twice() -> io::Result<()> {
    let t = tempdir()?;
    let a = t.path().join("one.zip");
    let b = t.path().join("two.zip");
    let store = t.path().join("store");
    for path in [&a, &b] {
        super::super::tests::archive(
            path,
            &[
                ("MKScript/TRAIT_Scorpion2.mko", b"data"),
                ("Asset/CHAR_Scorpion_A.xxx", b"costume"),
            ],
        );
    }
    let initial = review(&[a.clone(), b.clone()], &store)?;
    assert_eq!(initial.additions().len(), 1);
    assert_eq!(initial.skipped(), 1);
    initial.commit(&store)?;
    assert!(review(&[b], &store)?.additions().is_empty());
    let first = t.path().join("CHAR_Sonya_A.xxx");
    let copy = t.path().join("CHAR_Sonya_A(1).xxx");
    write(&first, &super::super::tests::skin(1));
    write(&copy, &super::super::tests::skin(1));
    let same = review(&[first.clone(), copy.clone()], &store)?;
    assert_eq!(same.additions().len(), 1);
    assert_eq!(same.skipped(), 1);
    same.commit(&store)?;
    write(&copy, &super::super::tests::skin(2));
    let variants = review(&[first, copy], &store)?;
    assert_eq!(variants.additions().len(), 1);
    assert_eq!(variants.skipped(), 1);
    variants.commit(&store)?;
    assert_eq!(crate::custom::ids(&store, "library")?.len(), 2);
    Ok(())
}

#[test]
fn import_skips_only_verified_copies_and_rechecks_before_writing() -> io::Result<()> {
    let t = tempdir()?;
    let lib = t.path().join("store");
    let dir = t.path().join("pack");
    let next = t.path().join("other");
    store_manifest(&dir, &manifest("one", "Asset/CHAR_Sonya_A.xxx"));
    store_manifest(&next, &manifest("two", "Asset/CHAR_Raiden_A.xxx"));
    write(&dir.join("example.xxx"), b"abc");
    write(&next.join("example.xxx"), b"def");
    let paths = [dir.clone(), next.clone()];
    let before = review(&paths, &lib)?;
    write(&next.join("example.xxx"), b"new");
    assert!(before.commit(&lib).is_err());
    assert!(!lib.exists());
    let batch = review(&paths, &lib)?;
    let single = review(std::slice::from_ref(&dir), &lib)?;
    single.commit(&lib)?;
    assert!(batch.commit(&lib).is_err());
    let id = &single.additions()[0].id;
    let payload = folder(&lib, "library", id)?
        .join("files")
        .join(&single.additions()[0].files[0]);
    write(&payload, b"bad");
    let altered = review(&[dir], &lib)?;
    assert_eq!(altered.skipped(), 0);
    assert!(altered.commit(&lib).is_err());
    assert_eq!(fs::read(payload)?, b"bad");
    assert_eq!(list(&lib, "library")?.len(), 1);
    Ok(())
}

#[test]
#[ignore = "reads the two supplied MKXHook archives into a temporary library"]
fn two_hook_versions_survive_repeated_and_mixed_imports() -> io::Result<()> {
    let source = PathBuf::from(std::env::var_os("MKX_MOD_SAMPLES").unwrap());
    let root = tempdir()?;
    let lib = root.path().join("library");
    let archive = source.join("mkxhook.zip");
    let fast = source.join("mkxhook_60only.zip");
    let renamed = root.path().join("Downloaded (1).zip");
    fs::copy(&archive, &renamed)?;
    let first = review(std::slice::from_ref(&archive), &lib)?;
    first.commit(&lib)?;
    let copy = review(&[renamed.clone(), archive], &lib)?;
    assert_eq!(copy.additions().len(), 0);
    assert_eq!(copy.skipped(), 2);
    copy.commit(&lib)?;
    let both = review(&[renamed.clone(), fast.clone()], &lib)?;
    assert_eq!(both.skipped(), 1);
    assert_eq!(both.additions()[0].id, "mkxhook-60");
    both.commit(&lib)?;
    assert_eq!(fs::read_dir(lib.join("library"))?.count(), 2);
    let game = root.path().join("game");
    let loader = PathBuf::from(std::env::var_os("MKX_TEST_LOADER_BIN").unwrap());
    write(&game.join(catalog::LOADER), &fs::read(loader)?);
    crate::enable(&game, &lib, "mkxhook", || true)?;
    let active = game.join("Binaries/Retail/MKXHook.asi");
    let installed = fs::read(&active)?;
    let selection = review(&[fast, renamed, active.clone()], &lib)?;
    assert_eq!(selection.skipped(), 3);
    assert!(selection.additions().is_empty());
    selection.commit(&lib)?;
    assert_eq!(fs::read(&active)?, installed);
    assert!(crate::has_session(&lib)?);
    crate::disable(&game, &lib, "mkxhook", || true)?;
    Ok(())
}

#[test]
fn same_plugin_with_or_without_uninstalled_loader_is_one_copy() -> io::Result<()> {
    let t = tempdir()?;
    let dir = t.path().join("mod");
    let store = t.path().join("lib");
    let code = super::super::tests::plugin(1);
    write(&dir.join("Example.asi"), &code);
    write(&dir.join("dinput8.dll"), b"not an install component");
    let first = review(std::slice::from_ref(&dir), &store)?;
    first.commit(&store)?;
    let loose = review(&[dir.join("Example.asi")], &store)?;
    assert!(loose.additions().is_empty());
    assert_eq!(loose.skipped(), 1);
    write(&dir.join("New.asi"), &super::super::tests::plugin(2));
    let mixed = review(&[dir.join("Example.asi"), dir.join("New.asi")], &store)?;
    assert_eq!(mixed.additions().len(), 1);
    assert_eq!(mixed.skipped(), 1);
    mixed.commit(&store)?;
    assert_eq!(crate::custom::ids(&store, "library")?.len(), 2);
    Ok(())
}
