use super::super::tests::{plugin, write};
use super::*;
use serde_json::json;
use tempfile::tempdir;

fn sample(root: &Path) -> serde_json::Value {
    write(&root.join("Mod.asi"), &plugin(3));
    json!({"format":1,"id":"example.demo","version":"1","name":"Example",
      "files":[{"source":"Mod.asi","target":"Binaries/Retail/Mod.asi","action":"add"}]})
}
fn store(root: &Path, doc: &serde_json::Value) {
    write(&root.join(FORMAT), &serde_json::to_vec(doc).unwrap());
}

#[test]
fn notes_are_plain_text_and_components_are_a_closed_list() -> io::Result<()> {
    let t = tempdir()?;
    let src = t.path().join("input");
    let lib = t.path().join("library");
    let mut doc = sample(&src);
    let paths = std::slice::from_ref(&src);
    store(&src, &doc);
    let old = inspect(paths)?.remove(0);
    assert_eq!(old.runtimes, [Runtime::AsiLoader]);
    assert!(old.compatibility_note.is_empty());
    let note = "Use the standard preset for this variant.";
    doc["compatibility_note"] = json!(note);
    doc["requires_runtime"] = json!(["asi_loader"]);
    store(&src, &doc);
    let batch = review(paths, &lib)?;
    let pack = &batch.additions()[0];
    assert_eq!(pack.compatibility_note, note);
    assert_eq!(pack.runtimes, [Runtime::AsiLoader]);
    batch.commit(&lib)?;
    let saved = folder(&lib, "library", &pack.id)?;
    let json: serde_json::Value = serde_json::from_slice(&fs::read(saved.join(FORMAT))?)?;
    assert_eq!(json["compatibility_note"], note);
    assert_eq!(json["requires_runtime"][0], "asi_loader");
    for invalid in [
        json!(["external.dll"]),
        json!("asi_loader"),
        json!(["asi_loader", "asi_loader"]),
        json!(["3dmigoto"]),
    ] {
        doc["requires_runtime"] = invalid;
        store(&src, &doc);
        assert!(inspect(paths).is_err());
    }
    doc["requires_runtime"] = json!([]);
    for invalid in [
        json!("x\nsecond label"),
        json!("bad\u{202e}name"),
        json!("x".repeat(1025)),
        json!(false),
    ] {
        doc["compatibility_note"] = invalid;
        store(&src, &doc);
        assert!(inspect(paths).is_err());
    }
    Ok(())
}

#[test]
fn effects_need_matching_components_and_never_just_a_dll_name() -> io::Result<()> {
    let t = tempdir()?;
    let src = t.path().join("input");
    let game = t.path().join("game");
    let lib = t.path().join("library");
    fs::create_dir(&game)?;
    write(&src.join("d3dx.ini"), b"example");
    write(&src.join("effect.txt"), b"example");
    let doc = json!({"format":1,"id":"example.effect","version":"1","name":"Effect",
        "requires_runtime":["3dmigoto"],
        "files":[{"source":"effect.txt","target":"Binaries/Retail/ShaderFixes/effect.txt","action":"add"},
            {"source":"d3dx.ini","target":"Binaries/Retail/d3dx.ini","action":"add"}]});
    store(&src, &doc);
    let batch = review(&[src], &lib)?;
    let effect = &batch.additions()[0];
    assert_eq!(effect.runtimes, [Runtime::AsiLoader, Runtime::ThreeDMigoto]);
    batch.commit(&lib)?;
    write(&game.join(catalog::LOADER), b"not a loader");
    let mut data = Snapshot::default();
    merge(&game, &lib, &mut data)?;
    assert!(
        data.library[0]
            .conflicts
            .iter()
            .any(|s| s == "requires/shader-runtime")
    );
    assert!(
        data.library[0]
            .conflicts
            .iter()
            .any(|s| s == catalog::LOADER)
    );
    assert!(enable(&game, &lib, &effect.id, || true).is_err());
    assert!(!game.join("Binaries/Retail/d3dx.ini").exists());
    Ok(())
}

#[test]
#[ignore = "loader and MKXHook fixtures are only copied as data to temporary directories"]
fn a_verified_catalog_plugin_can_satisfy_a_declared_dependency() -> io::Result<()> {
    let source = PathBuf::from(std::env::var_os("MKX_MOD_SAMPLES").unwrap());
    let loader = PathBuf::from(std::env::var_os("MKX_TEST_LOADER_BIN").unwrap());
    let t = tempdir()?;
    let src = t.path().join("input");
    let lib = t.path().join("library");
    let game = t.path().join("game");
    write(&game.join(catalog::LOADER), &fs::read(loader)?);
    let mut doc = sample(&src);
    doc["requires"] = json!(["mkxhook"]);
    store(&src, &doc);
    let batch = review(&[src], &lib)?;
    batch.commit(&lib)?;
    let id = &batch.additions()[0].id;
    let mut snap = Snapshot::default();
    merge(&game, &lib, &mut snap)?;
    assert_eq!(snap.library[0].conflicts, ["requires/mkxhook"]);
    assert!(enable(&game, &lib, id, || true).is_err());
    crate::import_zip(&source.join("mkxhook.zip"), &lib)?;
    assert!(enable(&game, &lib, id, || true).is_err());
    crate::enable(&game, &lib, "mkxhook", || true)?;
    assert_eq!(
        activation_order(&lib, &[id.clone(), "mkxhook".into()])?,
        ["mkxhook", id.as_str()]
    );
    enable(&game, &lib, id, || true)?;
    verify_active(&game, &lib)?;
    assert!(crate::disable(&game, &lib, "mkxhook", || true).is_err());
    let hook = game.join("Binaries/Retail/MKXHook.asi");
    let original = fs::read(&hook)?;
    write(&hook, &plugin(9));
    assert!(verify_active(&game, &lib).is_err());
    write(&hook, &original);
    disable(&game, &lib, id, || true)?;
    crate::disable(&game, &lib, "mkxhook", || true)?;
    Ok(())
}

#[test]
#[ignore = "uses both Frame Lab fixtures in a temporary game without running them"]
fn dependent_blocks_switching_a_manual_frame_lab() -> io::Result<()> {
    let source = PathBuf::from(std::env::var_os("MKX_MOD_SAMPLES").unwrap());
    let loader = PathBuf::from(std::env::var_os("MKX_TEST_LOADER_BIN").unwrap());
    let temp = tempdir()?;
    let game = temp.path().join("game");
    let lib = temp.path().join("library");
    let src = temp.path().join("source");
    write(&game.join(catalog::LOADER), &fs::read(loader)?);
    let mut count = 0;
    for entry in fs::read_dir(source)? {
        let path = entry?.path();
        if path.is_file()
            && path.extension().is_some_and(|ext| ext == "zip")
            && crate::inspect_zip(&path)?
                .iter()
                .any(|p| p.kind == Kind::FrameLab)
        {
            crate::import_zip(&path, &lib)?;
            count += 1;
        }
    }
    assert_eq!(count, 2);
    let stock = catalog::find("frame-lab-1")?;
    for &file in &stock.files {
        fs::copy(
            crate::library::payload(&lib, stock, file),
            game.join(file.0),
        )?;
    }
    let mut doc = sample(&src);
    doc["requires"] = json!(["frame-lab-1"]);
    store(&src, &doc);
    let batch = review(&[src], &lib)?;
    batch.commit(&lib)?;
    let id = &batch.additions()[0].id;
    enable(&game, &lib, id, || true)?;
    let switch = || crate::enable(&game, &lib, "frame-lab-replay", || true);
    assert_eq!(switch().unwrap_err().to_string(), "dependent-active");
    for &f in &stock.files {
        files::check(&game.join(f.0), f)?;
    }
    verify_active(&game, &lib)?;
    disable(&game, &lib, id, || true)?;
    switch()?;
    crate::disable(&game, &lib, "frame-lab-replay", || true)?;
    for &f in &stock.files {
        files::check(&game.join(f.0), f)?;
    }
    Ok(())
}

#[test]
fn attribution_is_optional_and_cannot_replace_an_approved_link() -> io::Result<()> {
    let t = tempdir()?;
    let src = t.path().join("input");
    let lib = t.path().join("library");
    let paths = std::slice::from_ref(&src);
    let mut doc = sample(&src);
    store(&src, &doc);
    let plain = inspect(paths)?.remove(0);
    assert!(plain.attribution.empty());
    doc["author"] = json!("Nova Studio");
    doc["homepage"] = json!("https://example.org/mods/12");
    store(&src, &doc);
    let original = review(paths, &lib)?;
    let pack = &original.additions()[0];
    assert_eq!(pack.attribution.author, "Nova Studio");
    assert!(pack.attribution.download.is_empty());
    assert_eq!(pack.import_key, plain.import_key);
    doc["download"] = json!("https://cdn.example.org/mod.zip");
    store(&src, &doc);
    assert!(original.commit(&lib).is_err());
    let accepted = review(paths, &lib)?;
    accepted.commit(&lib)?;
    doc["homepage"] = json!("https://another.example.org/mod");
    store(&src, &doc);
    let duplicate = review(paths, &lib)?;
    assert_eq!(duplicate.skipped(), 1);
    assert!(duplicate.additions().is_empty());
    let mut snapshot = Snapshot::default();
    let game = t.path().join("game");
    fs::create_dir(&game)?;
    merge(&game, &lib, &mut snapshot)?;
    let saved = &snapshot.library[0];
    assert_eq!(saved.attribution.homepage, "https://example.org/mods/12");
    assert_eq!(
        saved.attribution.download,
        "https://cdn.example.org/mod.zip"
    );
    remove(&lib, &saved.id)?;
    Ok(())
}

#[test]
fn links_must_be_https_website_addresses() -> io::Result<()> {
    let t = tempdir()?;
    let src = t.path().join("input");
    let paths = std::slice::from_ref(&src);
    let mut doc = sample(&src);
    for value in [
        "/local",
        "file:///C:/test",
        "steam://run/0",
        "http://example.org/",
        "https://user:pass@example.org/files",
        "https://@example.org/",
        "https://example.org/\n",
        "https:///example.org",
        "https://example.org/a b",
        "https://example.org\\file",
        "https://127.0.0.1/",
        "https://[::1]/",
        "https://example.org/\u{202e}text",
        "https://localhost/",
    ] {
        assert!(web_link(value).is_none());
        for key in ["homepage", "download"] {
            doc[key] = json!(value);
            store(&src, &doc);
            assert!(inspect(paths).is_err());
            doc.as_object_mut().unwrap().remove(key);
        }
    }
    assert!(web_link("https://example.org/путь?версия=новая#files").is_some());
    assert!(web_link(&format!("https://example.org/{}", "a".repeat(2048))).is_none());
    for name in [
        json!("   "),
        json!("text\nline"),
        json!("bad\u{202e}"),
        json!("a".repeat(193)),
        json!(["A", "B"]),
    ] {
        doc["author"] = name;
        store(&src, &doc);
        assert!(inspect(paths).is_err());
    }
    Ok(())
}

#[test]
fn description_is_plain_optional_text_and_not_a_new_install() -> io::Result<()> {
    let t = tempdir()?;
    let src = t.path().join("input");
    let lib = t.path().join("library");
    let paths = std::slice::from_ref(&src);
    let mut doc = sample(&src);
    store(&src, &doc);
    let before = inspect(paths)?.remove(0);
    doc["description"] = json!("");
    store(&src, &doc);
    assert_eq!(inspect(paths)?[0], before);

    let text = "Светлая арена.\r\n\r\nLighting changes only. https://example.org/info";
    doc["description"] = json!(text);
    store(&src, &doc);
    let batch = review(paths, &lib)?;
    let pack = &batch.additions()[0];
    assert_eq!(pack.attribution.description, text);
    assert!(pack.attribution.homepage.is_empty() && pack.attribution.download.is_empty());
    assert_eq!(pack.import_key, before.import_key);
    doc["description"] = json!("Another note");
    store(&src, &doc);
    assert!(batch.commit(&lib).is_err());
    let saved = review(paths, &lib)?;
    saved.commit(&lib)?;
    doc["description"] = json!(text);
    store(&src, &doc);
    assert_eq!(review(paths, &lib)?.skipped(), 1);
    let copy = folder(&lib, "library", &saved.additions()[0].id)?;
    let value: serde_json::Value = serde_json::from_slice(&fs::read(copy.join(FORMAT))?)?;
    assert_eq!(value["description"], "Another note");

    doc["description"] = json!("Я".repeat(2048));
    store(&src, &doc);
    assert!(inspect(paths).is_ok());
    for bad in [
        json!("Я".repeat(2049)),
        json!("\n "),
        json!("a\u{0}b"),
        json!("a\u{202e}b"),
        json!("a\rb"),
        json!(["one", "two"]),
        json!(false),
    ] {
        doc["description"] = bad;
        store(&src, &doc);
        assert!(inspect(paths).is_err());
    }
    Ok(())
}
