use super::*;
use crate::custom::tests::{archive, plugin, skin, write};
use serde_json::{Value, json};
use tempfile::tempdir;

fn read(dir: &Path) -> io::Result<Value> {
    let bytes = fs::read(dir.join(FORMAT))?;
    assert!(bytes.starts_with(b"{\n  \"format\": 1,"));
    let doc: Value = serde_json::from_slice(&bytes)?;
    for m in doc["files"].as_array().unwrap() {
        let name = m["source"].as_str().unwrap();
        assert!(name.starts_with("files/"));
        normalized(name)?;
        let mut f = files::read(&dir.join(name))?;
        let (_, sha) = files::measure(&mut f, MAX_FILE, &mut io::sink())?;
        assert_eq!(m["sha256"], sha);
    }
    Ok(doc)
}

fn roundtrip(dir: &Path, library: &Path, first: &Package) -> io::Result<Package> {
    let paths = [dir.join(FORMAT)];
    let second = inspect(&paths)?;
    assert_eq!(second.len(), 1);
    assert_eq!(second[0].import_key, first.import_key);
    assert_eq!(second[0].files, first.files);
    assert_eq!(second[0].online, first.online);
    assert_eq!(second[0].runtimes, first.runtimes);
    assert_eq!(second[0].compatibility_note, first.compatibility_note);
    assert_eq!(second[0].requires, first.requires);
    assert_eq!(second[0].name, first.name);
    assert_eq!(inspect(&[dir.to_owned()])?, second);
    import_reviewed(&paths, library, &second)?;
    assert_eq!(review(&paths, library)?.skipped(), 1);
    Ok(second.into_iter().next().unwrap())
}

#[test]
fn custom_copy_preserves_native_review_and_ignores_edits_on_activation() -> io::Result<()> {
    let t = tempdir()?;
    let game = t.path().join("game");
    let lib = t.path().join("lib");
    let target = "Asset/CHAR_Fixture_B.xxx";
    let src = t.path().join("input").join(target);
    write(&src, &skin(2));
    write(&game.join(target), &skin(1));
    let first = review(std::slice::from_ref(&src), &lib)?;
    first.commit(&lib)?;
    let p = &first.additions()[0];
    let dir = directory(&lib, "library", &p.id)?;
    assert_eq!(read(&dir)?["online"], "untested");
    assert!(!src.parent().unwrap().join(FORMAT).exists());
    assert_eq!(roundtrip(&dir, &t.path().join("again"), p)?.id, p.id);
    let name = dir.join(FORMAT);
    let original = fs::read(&name)?;
    write(&name, b"my edited file");
    crate::custom::enable(&game, &lib, &p.id, || true)?;
    assert_eq!(fs::read(game.join(target))?, skin(2));
    crate::custom::disable(&game, &lib, &p.id, || true)?;
    assert!(crate::custom::remove(&lib, &p.id).is_err());
    assert_eq!(fs::read(&name)?, b"my edited file");
    assert_eq!(fs::read(dir.join("files").join(target))?, skin(2));
    write(&name, &original);
    crate::custom::remove(&lib, &p.id)?;
    Ok(())
}

#[test]
fn discovered_asi_is_portable_without_the_local_record_or_any_loader() -> io::Result<()> {
    let t = tempdir()?;
    let game = t.path().join("game");
    let lib = t.path().join("lib");
    let target = "Binaries/Retail/Visitor.asi";
    let code = plugin(1);
    write(&game.join(target), &code);
    write(&game.join("Binaries/Retail/Visitor.ini"), b"value=1");
    let mut snapshot = crate::scan(&game, &lib)?;
    refresh(&game, &lib, &mut snapshot, &[], Discovery::Initial)?;
    let p = &snapshot.installed[0];
    let dir = directory(&lib, "library", &p.id)?;
    let manifest = read(&dir)?;
    assert_eq!(manifest["requires_runtime"], json!(["asi_loader"]));
    assert!(manifest.get("compatibility_note").is_none());
    assert!(!game.join(FORMAT).exists());
    let export = t.path().join("copy.zip");
    archive(
        &export,
        &[
            ("wrapper/mkxmod.json", &fs::read(dir.join(FORMAT))?),
            ("wrapper/files/Binaries/Retail/Visitor.asi", &code),
            ("wrapper/files/Binaries/Retail/Visitor.ini", b"value=1"),
        ],
    );
    assert_eq!(review(&[export], &lib)?.skipped(), 1);
    assert_eq!(roundtrip(&dir, &t.path().join("second"), p)?.id, p.id);
    write(&dir.join("files").join(target), &plugin(2));
    assert!(inspect(&[dir]).is_err());
    assert_eq!(fs::read(game.join(target))?, code);
    Ok(())
}

#[test]
fn author_status_dependencies_and_patch_hashes_survive_a_layout_change() -> io::Result<()> {
    let t = tempdir()?;
    let dir = t.path().join("author");
    let lib = t.path().join("lib");
    let target = "Asset/CHAR_Sonya_A.xxx";
    let manifest = json!({
        "format":1,"id":"example.patch","name":"Example","version":"2",
        "author":"Студия Льда", "homepage":"https://example.org/patch",
        "description":"Новая палитра.\n\nСохраняет исходную модель.",
        "download":"https://files.example.org/get?id=2#latest",
        "online":"not_recommended","compatibility_note":"Use a matching release.",
        "requires":["example.base"],"conflicts":["example.other"],
        "requires_runtime":["asi_loader"],
        "files":[{"source":"input/delta.xdelta","target":target,
            "action":"patch","result_sha256":"a".repeat(64)}]
    });
    write(&dir.join("input/delta.xdelta"), b"inert patch");
    let author = serde_json::to_vec(&manifest)?;
    write(&dir.join(FORMAT), &author);
    let batch = review(std::slice::from_ref(&dir), &lib)?;
    batch.commit(&lib)?;
    assert_eq!(fs::read(dir.join(FORMAT))?, author);
    let p = &batch.additions()[0];
    let copy = folder(&lib, "library", &p.id)?;
    let exported = read(&copy)?;
    for field in [
        "id",
        "name",
        "version",
        "online",
        "compatibility_note",
        "author",
        "description",
        "homepage",
        "download",
        "requires_runtime",
        "requires",
        "conflicts",
    ] {
        assert_eq!(exported[field], manifest[field]);
    }
    let first = &exported["files"][0];
    assert_eq!(first["source"], format!("files/{target}.xdelta"));
    assert_eq!(first["original_sha256"], stock::lookup(target).unwrap().2);
    assert_eq!(first["result_sha256"], "a".repeat(64));
    let again = roundtrip(&copy, &t.path().join("second"), p)?;
    assert_eq!(again.import_key, p.import_key);
    assert_eq!(again.attribution, p.attribution);
    assert_eq!(p.attribution.author, "Студия Льда");
    write(&copy.join(FORMAT), b"foreign");
    assert!(remove(&lib, &p.id).is_err());
    assert_eq!(fs::read(copy.join(FORMAT))?, b"foreign");
    assert_eq!(Document::from_dir(&copy, &p.id)?.describe()?, *p);
    Ok(())
}

#[test]
fn inferred_shader_roundtrip_still_validates_the_original_dll_shape() -> io::Result<()> {
    let t = tempdir()?;
    let src = t.path().join("effect");
    let lib = t.path().join("lib");
    let mut data = plugin(3);
    data.extend_from_slice(b"3DMigoto ShaderFixes d3dx.ini");
    write(&src.join("d3d11.dll"), &data);
    write(&src.join("d3dx.ini"), b"settings");
    write(&src.join("ShaderFixes/effect.hlsl"), b"inert");
    let batch = review(&[src], &lib)?;
    batch.commit(&lib)?;
    let p = &batch.additions()[0];
    let dir = folder(&lib, "library", &p.id)?;
    assert!(dir.join("files/Binaries/Retail/d3d11.dll").is_file());
    assert!(!dir.join("files").join(catalog::MIGOTO).exists());
    let mut value = read(&dir)?;
    assert_eq!(value["requires_runtime"], json!(["asi_loader", "3dmigoto"]));
    roundtrip(&dir, &t.path().join("again"), p)?;
    let f = value["files"]
        .as_array_mut()
        .unwrap()
        .iter_mut()
        .find(|f| f["target"] == catalog::MIGOTO)
        .unwrap();
    let invalid = plugin(4);
    write(&dir.join(f["source"].as_str().unwrap()), &invalid);
    f["sha256"] = json!(files::digest(&Sha256::digest(invalid)));
    write(&dir.join(FORMAT), &serde_json::to_vec(&value)?);
    let unsafe_copy = review(&[dir], &t.path().join("rejected"))?;
    assert!(unsafe_copy.commit(&t.path().join("rejected")).is_err());
    Ok(())
}

#[test]
fn legacy_numeric_payloads_still_install_verify_and_remove() -> io::Result<()> {
    let t = tempdir()?;
    let lib = t.path().join("lib");
    let game = t.path().join("game");
    let target = "Asset/CHAR_Fixture_B.xxx";
    write(&game.join(target), &skin(1));
    let input = t.path().join("input").join(target);
    write(&input, &skin(2));
    let bundle = input::bundle_from_game(&t.path().join("input"), target)?;
    let id = bundle.id()?;
    let dir = directory(&lib, "library", &id)?;
    write(&dir.join("0"), &skin(2));
    write_sealed(&dir.join("manifest"), &bundle)?;
    crate::custom::enable(&game, &lib, &id, || true)?;
    crate::custom::disable(&game, &lib, &id, || true)?;
    assert_eq!(fs::read(game.join(target))?, skin(1));
    crate::custom::remove(&lib, &id)?;
    let src = t.path().join("old");
    fs::create_dir(game.join("MKScript"))?;
    for path in [
        "Asset/CHAR_New_Z.xxx",
        "Asset/CHAR_New_Z.tfc",
        "Asset/CHAR_New_Z_ScriptAssets.xxx",
        "MKScript/CHAR_New_Z.mko",
    ] {
        write(&src.join(path), path.as_bytes());
    }
    let mut source = Source::open(&[src])?;
    let doc = plan::build(&mut source)?.unwrap().remove(0);
    let id = doc.id()?;
    let dir = folder(&lib, "library", &id)?;
    for (n, m) in doc.files.iter().enumerate() {
        write(&dir.join(n.to_string()), m.data.target.as_bytes());
    }
    write_doc(&dir.join("package"), &doc)?;
    assert_eq!(Document::from_dir(&dir, &id)?, doc);
    assert_eq!(review(&[t.path().join("old")], &lib)?.skipped(), 1);
    enable(&game, &lib, &id, || true)?;
    for m in &doc.files {
        assert_eq!(
            fs::read(game.join(&m.data.target))?,
            m.data.target.as_bytes()
        );
    }
    disable(&game, &lib, &id, || true)?;
    remove(&lib, &id)?;
    assert!(!dir.exists());
    Ok(())
}

#[test]
fn long_shader_description_requires_exact_export_above_authoring_limit() -> io::Result<()> {
    let t = tempdir()?;
    let dir = t.path().join("effect");
    write(&dir.join("files/Binaries/Retail/d3dx.ini"), b"inert");
    for i in 0..550 {
        let name = format!(
            "files/Binaries/Retail/ShaderFixes/{i:03}-{}.txt",
            "a".repeat(155)
        );
        write(&dir.join(name), b"inert");
    }
    let paths = [dir.clone()];
    let mut source = Source::open(&paths)?;
    let doc = plan::build(&mut source)?.unwrap().remove(0);
    let mut manifest = doc.portable()?;
    assert!(manifest.len() > 256 << 10);
    write(&dir.join(FORMAT), &manifest);
    assert_eq!(inspect(&paths)?[0].import_key, doc.import_key()?);
    manifest.push(b' ');
    write(&dir.join(FORMAT), &manifest);
    assert!(inspect(&paths).is_err());
    Ok(())
}

#[test]
fn linked_export_blocks_removal_before_any_file_is_changed() -> io::Result<()> {
    let t = tempdir()?;
    let dir = t.path().join("input");
    let lib = t.path().join("lib");
    write(&dir.join("Visitor.asi"), &plugin(3));
    let batch = review(&[dir], &lib)?;
    batch.commit(&lib)?;
    let id = &batch.additions()[0].id;
    let copy = directory(&lib, "library", id)?;
    let json = copy.join(FORMAT);
    let outside = t.path().join("outside");
    fs::hard_link(&json, &outside)?;
    assert!(crate::custom::remove(&lib, id).is_err());
    assert_eq!(fs::read(&json)?, fs::read(&outside)?);
    assert_eq!(
        fs::read(copy.join("files/Binaries/Retail/Visitor.asi"))?,
        plugin(3)
    );
    Ok(())
}

#[test]
fn every_catalog_description_uses_only_files_kept_with_the_recipe() -> io::Result<()> {
    for recipe in catalog::all() {
        let doc = recipe.document();
        doc.validate()
            .unwrap_or_else(|e| panic!("{}: {e:?}", recipe.id));
        let manifest: Value = serde_json::from_slice(&recipe.portable()?)?;
        assert_eq!(manifest["id"], recipe.id);
        assert_eq!(manifest["online"], "untested");
        let items = manifest["files"].as_array().unwrap();
        assert_eq!(
            items.len(),
            recipe
                .files
                .iter()
                .filter(|&&f| !recipe.dependency(f))
                .count()
        );
        for (m, f) in items
            .iter()
            .zip(recipe.files.iter().filter(|&&f| !recipe.dependency(f)))
        {
            assert_eq!(m["source"], format!("files/{}", recipe.raw(*f)));
            assert_eq!(m["sha256"], f.2);
            assert_eq!(m["target"], f.0);
            if recipe.kind == Kind::Patch {
                assert_eq!(m["result_sha256"], recipe.installed(*f).2);
            }
        }
    }
    Ok(())
}

#[test]
#[ignore = "read-only catalog archives, temporary libraries, no execution"]
fn all_catalog_archives_copy_and_reimport_under_the_same_ids() -> io::Result<()> {
    let source = PathBuf::from(std::env::var_os("MKX_MOD_SAMPLES").unwrap());
    let t = tempdir()?;
    let lib = t.path().join("lib");
    let fresh = t.path().join("fresh");
    for dir in [source.clone(), source.join("skins")] {
        for item in fs::read_dir(dir)? {
            let path = item?.path();
            if path
                .extension()
                .is_some_and(|s| s.eq_ignore_ascii_case("zip"))
            {
                crate::import_zip(&path, &lib)?;
            }
        }
    }
    for r in catalog::all() {
        let p = crate::library::verify(&lib, r)?;
        let dir = crate::library::folder(&lib, r);
        read(&dir)?;
        let imported = roundtrip(&dir, &fresh, &p)?;
        assert_eq!(imported.id, r.id);
        let name = dir.join(FORMAT);
        write(&name, b"my file");
        assert!(crate::remove(&lib, r.id).is_err());
        assert_eq!(fs::read(&name)?, b"my file");
        fs::remove_file(name)?;
        crate::remove(&lib, r.id)?;
        crate::remove(&fresh, r.id)?;
    }
    Ok(())
}
