use super::super::tests::{archive as write_zip, plugin, skin, write};
use super::*;
use tempfile::tempdir;

#[test]
fn loose_choices_keep_one_target_per_asset_and_recheck_bytes() -> io::Result<()> {
    let temp = tempdir()?;
    let source = temp.path().join("assets");
    let library = temp.path().join("library");
    let paths = [
        source.join("CHAR_Sonya_A.xxx"),
        source.join("CHAR_Sonya_A(1).xxx"),
        source.join("char_kitana_b_scriptassets.xxx"),
    ];
    for (n, path) in paths.iter().enumerate() {
        write(path, &skin(n as u8 + 1));
    }
    let mut reversed = paths.clone();
    reversed.reverse();
    let items = inspect_files(&paths)?;
    assert_eq!(items.len(), 3);
    assert_eq!(inspect(&source)?, items);
    assert_eq!(inspect_files(&reversed)?, items);
    assert_eq!(
        items.iter().map(|p| &p.id).collect::<BTreeSet<_>>().len(),
        3
    );
    assert_eq!(
        items
            .iter()
            .filter(|p| p.files == ["Asset/CHAR_Sonya_A.xxx"])
            .count(),
        2
    );
    assert_eq!(
        inspect(&paths[2])?[0].files,
        ["Asset/Char_Kitana_B_ScriptAssets.xxx"]
    );
    write(&paths[0], &skin(4));
    assert!(import_files(&paths, &library, &items).is_err());
    assert!(!library.exists());
    write(&paths[0], &skin(1));
    assert_eq!(import_files(&reversed, &library, &items)?, items);
    assert_eq!(ids(&library, "library")?.len(), 3);
    write(&paths[0], &skin(2));
    let repeated = inspect_files(&paths)?;
    assert_eq!(repeated.len(), 3);
    assert_eq!(
        repeated
            .iter()
            .map(|p| &p.import_key)
            .collect::<BTreeSet<_>>()
            .len(),
        2
    );
    assert!(inspect_files(&[paths[0].clone(), paths[0].clone()]).is_err());
    write(&source.join("CHAR_Kitana_B(1).xxx"), &skin(5));
    assert_eq!(
        inspect(&source.join("CHAR_Kitana_B(1).xxx"))?[0].files,
        ["Asset/CHAR_Kitana_B.xxx"]
    );
    let zip = temp.path().join("aliases.zip");
    write_zip(
        &zip,
        &[
            ("CHAR_Sonya_A.xxx", &skin(1)),
            ("CHAR_Sonya_A(1).xxx", &skin(2)),
        ],
    );
    assert!(inspect(&zip).is_err());
    write_zip(
        &zip,
        &[
            ("CHAR_Sonya_A.xxx", &skin(1)),
            ("other/CHAR_Sonya_A.xxx", &skin(2)),
        ],
    );
    assert!(inspect(&zip).is_err());
    Ok(())
}

#[test]
fn standalone_hook_and_lab_with_companions_are_distinct() -> io::Result<()> {
    let temp = tempdir()?;
    let bin = temp.path().join(catalog::RETAIL);
    let hook = bin.join("MKXHook.asi");
    let ini = bin.join("MKXHook.ini");
    write(&hook, &plugin(1));
    let single = inspect(&hook)?;
    assert_eq!(single[0].kind, Kind::Unknown);
    assert_eq!(single[0].files.len(), 1);
    write(&ini, b"[Options]");
    let pair = inspect_files(&[ini.clone(), hook.clone()])?;
    assert_eq!(pair[0].kind, Kind::Unknown);
    assert_eq!(pair, inspect(&hook)?);
    assert_eq!(pair, inspect(&bin)?);
    let mut bundle = bundle_from_game(temp.path(), "Binaries/Retail/MKXHook.asi")?;
    assert_eq!(bundle.describe()?, pair[0]);
    bundle.parts[0].sha = catalog::find("mkxhook")?.files[0].2.to_owned();
    assert!(bundle.validate().is_err());
    write(&temp.path().join("MKXHook.ini"), b"unrelated");
    assert!(inspect_files(&[hook.clone(), temp.path().join("MKXHook.ini")]).is_err());
    let lab = bin.join("MKXFrameLab.asi");
    let core = bin.join("MKXFrameLab_core.dll");
    let settings = bin.join("MKXFrameLab.ini");
    write(&lab, &plugin(2));
    write(&core, &plugin(3));
    assert!(inspect(&lab).is_err());
    write(&settings, b"Demo=0");
    let parts = [core.clone(), settings, lab.clone()];
    let items = inspect_files(&parts)?;
    assert_eq!(items[0].kind, Kind::Unknown);
    assert_eq!(items, inspect(&lab)?);
    assert_eq!(
        items[0],
        bundle_from_game(temp.path(), "Binaries/Retail/MKXFrameLab.asi")?.describe()?
    );
    let library = temp.path().join("published");
    assert_eq!(import_files(&parts, &library, &items)?, items);
    assert!(inspect_files(&[core]).is_err());
    assert!(inspect_files(&[lab, ini]).is_err());
    Ok(())
}

#[test]
fn manual_targets_are_flat_and_legacy_receipts_keep_their_case() -> io::Result<()> {
    let temp = tempdir()?;
    let target = "Asset/Char_Kitana_B_ScriptAssets.xxx";
    write(&temp.path().join(target), &skin(1));
    let mut bundle = bundle_from_game(temp.path(), target)?;
    assert_eq!(bundle.describe()?, inspect(&temp.path().join(target))?[0]);
    bundle.parts[0].target = "Asset/CHAR_KITANA_B_SCRIPTASSETS.xxx".to_owned();
    let id = bundle.id()?;
    bundle.validate()?;
    assert_eq!(bundle.id()?, id);
    for bad in [
        "Asset/../CHAR_A.xxx",
        "Asset/CHAR_A/a.xxx",
        "Asset/CHAR_Sonya_A(1).xxx",
        "Binaries/Retail/nested/Visitor.asi",
        "Binaries/Retail/Visitor.dll",
        "Binaries/Retail/../Visitor.asi",
        "Asset/SND_MUS_DoesNotExist.xxx",
        "Asset/UI_X.xxx",
    ] {
        write(&temp.path().join(bad), &skin(1));
        assert!(bundle_from_game(temp.path(), bad).is_err(), "{bad}");
    }
    Ok(())
}

#[test]
fn unpacked_resource_headers_cannot_relax_character_checks() {
    let mut b = skin(1);
    b[49..53].copy_from_slice(&0x80008u32.to_le_bytes());
    b[157..165].fill(0);
    let target = "Asset/SND_MUS_Cove.xxx";
    let size = crate::stock::lookup(target).unwrap().1;
    assert!(asset::review(&b, target, size).is_ok());
    assert!(asset::review(&b, target, size - 1).is_err());
    assert!(asset::review(&b, "Asset/CHAR_Sonya_A.xxx", size).is_err());
    assert!(
        asset::verify_variant(&b, "Asset/UI_I_PERMANENTUI_SCRIPTASSETS.xxx", "unreviewed").is_err()
    );
    b[161] = 1;
    assert!(asset::review(&b, target, size).is_err());
}

#[test]
#[ignore = "read-only user assets, published only in a temporary library"]
fn supplied_assets_roundtrip() -> io::Result<()> {
    let mods = PathBuf::from(std::env::var_os("MKX_EXTRA_MODS").unwrap());
    let stock = PathBuf::from(std::env::var_os("MKX_STOCK_ROOT").unwrap());
    let mk9 = PathBuf::from(std::env::var_os("MKX_MK9").unwrap());
    let dir = tempdir()?;
    let library = dir.path().join("library");
    let review = |source: &Path, expected: usize| -> io::Result<()> {
        let items =
            inspect(source).unwrap_or_else(|e| panic!("inspection of {source:?} failed: {e:?}"));
        assert_eq!(items.len(), expected, "{source:?}");
        assert_eq!(import_reviewed(source, &library, &items)?, items);
        for item in &items {
            assert!(is_custom(&item.id) && item.files.len() == 1);
            let target = &item.files[0];
            let (canonical, _, _) = crate::stock::lookup(target).unwrap();
            let candidate = directory(&library, "library", &item.id)?
                .join("files")
                .join(target);
            let original = stock.join(canonical);
            asset::check_asset(&original, &candidate)
                .unwrap_or_else(|e| panic!("layout of {target} differs: {e:?}"));
        }
        Ok(())
    };
    review(&mods.join("ui"), 1)?;
    review(&mods.join("skins/Char_Triborg_A.xxx"), 1)?;
    review(&mods.join("skins/by_midnight"), 33)?;
    for (number, count) in [(1, 5), (2, 4), (3, 4)] {
        review(
            &mods.join(format!(
                "sounds and music/shadow fight/MKXL_SF2_FullTrack_V2_Part{number}.zip"
            )),
            count,
        )?;
    }
    review(&mk9, 15)?;
    let scorp = crate::package::inspect(&[mods.join("skins/scorp.zip")])?;
    assert_eq!(scorp.len(), 1);
    assert_eq!(scorp[0].files.len(), 2);
    assert!(
        scorp[0]
            .files
            .iter()
            .any(|f| f == "MKScript/TRAIT_Scorpion2.mko")
    );
    Ok(())
}

#[test]
#[ignore = "read-only ZIP fixtures, only catalogued files in disposable directories"]
fn supplied_catalog_inputs() -> io::Result<()> {
    let mods = PathBuf::from(std::env::var_os("MKX_EXTRA_MODS").unwrap());
    let mut matched = BTreeSet::new();
    for parent in [mods.clone(), mods.join("skins")] {
        for item in fs::read_dir(parent)? {
            let path = item?.path();
            if !path
                .extension()
                .is_some_and(|ext| ext.eq_ignore_ascii_case("zip"))
            {
                continue;
            }
            let name = path.file_name().unwrap().to_string_lossy();
            let result = inspect(&path);
            if name.starts_with("KILLER KITTY") || name.starts_with("MKX_Fire") {
                let reason = if name.starts_with("MKX_Fire") {
                    "custom-dll"
                } else {
                    "asset-scripts"
                };
                assert_eq!(
                    asset::asset_error(&result.unwrap_err()),
                    Some(reason),
                    "{name}"
                );
                continue;
            }
            if name == "scorp.zip" {
                // Compound script packages go through the general package reader.
                assert!(result.is_err());
                continue;
            }
            let packages = result.unwrap_or_else(|e| panic!("{name}: {e:?}"));
            if is_custom(&packages[0].id) {
                continue;
            }
            let mut input = crate::source::Source::open(&path)?;
            let dir = tempdir()?;
            let root = dir.path().join("unpacked");
            let mut parts = Vec::new();
            for recipe in input.recipes.clone() {
                matched.insert(recipe.id);
                for &f in recipe.files.iter().chain(recipe.loader.iter()) {
                    if recipe.dependency(f) || !input.contains(f) {
                        continue;
                    }
                    let dest = root.join(recipe.id).join(recipe.raw(f));
                    input.extract(f, &dest)?;
                    if matches!(recipe.kind, Kind::Hook | Kind::Hook60 | Kind::FrameLab) {
                        parts.push(dest);
                    }
                }
            }
            assert_eq!(inspect(&root)?, packages);
            if !parts.is_empty() {
                assert_eq!(inspect_files(&parts)?, packages);
                assert_eq!(
                    import_files(&parts, &dir.path().join("store"), &packages)?,
                    packages
                );
                let mut no_loader = packages.clone();
                no_loader[0].loader = None;
                assert_eq!(inspect(&parts[0])?, no_loader);
                assert_eq!(inspect_files(&parts[..1])?, no_loader);
            }
        }
    }
    for id in [
        "raiden-red",
        "raiden-gold",
        "frame-lab-1",
        "frame-lab-replay",
        "mkxhook",
        "mkxhook-60",
    ] {
        assert!(matched.contains(id), "{id}");
    }
    Ok(())
}
