use super::*;
use std::io::Cursor;
use zip::{ZipWriter, write::SimpleFileOptions};

// Signed once with an ephemeral test key. No test key is trusted in production.
const KEY: &str = r"untrusted comment: minisign public key C601DF9FB34C033
RWQzwDT7+R1gDPZFT9zGIACccC79FoK9oAncmDoZqrRrTLtB+HBl18Gw
";
const SIG: &[u8] = br"untrusted comment: signature from minisign secret key
RUQzwDT7+R1gDHsg/DLn7tgXiohoKEJ2TcMEYJqzVT3OSoF8EzyjX7Ba7riPJiuTGsUzZjnS6LChEyCAbg/brYKeLLIfYrTyGAE=
trusted comment: MKX Hub 1.2.3
kI0FmpAadOXI2kaG17W0m+Uk5L/BCb6vYPPxz9zoOVDL3Tx/hB8NPcEIwhj2sz6CEP48YDy9zT89b6cepRGyCg==
";
const SUMS: &[u8] =
    br"0000000000000000000000000000000000000000000000000000000000000000  MKX-Hub-v1.2.3.zip
1111111111111111111111111111111111111111111111111111111111111111  MKX-Hub-v1.2.3-symbols.zip
";
#[test]
fn signed_manifest_is_bound_to_the_key_and_version() {
    for k in KEYS {
        PublicKey::decode(k).unwrap();
    }
    assert_ne!(KEYS[0], KEYS[1]);
    assert_eq!(
        manifest("1.2.3", SUMS, SIG, &[KEYS[0], KEY]),
        Some(Package::Archive([0; 32]))
    );
    assert!(manifest("1.2.3", SUMS, SIG, &KEYS).is_none());
    assert!(manifest("1.2.4", SUMS, SIG, &[KEY]).is_none());
    let mut changed = SUMS.to_vec();
    changed[0] = b'a';
    assert!(manifest("1.2.3", &changed, SIG, &[KEY]).is_none());
    let forged = String::from_utf8_lossy(SIG).replace("1.2.3", "1.2.4");
    assert!(manifest("1.2.3", SUMS, forged.as_bytes(), &[KEY]).is_none());
    assert!(manifest("1.2.3", SUMS, b"", &[KEY]).is_none());
    assert!(hashes("1.2.3", &[SUMS, SUMS].concat()).is_none());
}

#[test]
fn wrong_key_stops_before_zip() {
    let root = tempfile::tempdir().unwrap();
    let result = prepare(root.path(), "1.2.3", |name, _, out| {
        out.write_all(match name {
            "SHA256SUMS" => SUMS,
            "SHA256SUMS.minisig" => SIG,
            _ => panic!("ZIP requested before verification"),
        })
    });
    assert!(result.is_err());
    assert_eq!(root.path().read_dir().unwrap().count(), 0);
}

fn fixture(first: &str, link: bool, large: bool) -> Vec<u8> {
    let mut zip = ZipWriter::new(Cursor::new(Vec::new()));
    let opt = SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated);
    for (i, name) in FILES.iter().enumerate() {
        let entry = if i == 0 {
            first.to_string()
        } else {
            format!("MKX-Hub-v1.2.3/{name}")
        };
        if link && i == 0 {
            zip.add_symlink(entry, "../target", opt).unwrap();
            continue;
        }
        zip.start_file(entry, opt).unwrap();
        if large && i == 2 {
            zip.write_all(&vec![0; MAX_TEXT as usize + 1]).unwrap();
        } else {
            zip.write_all(name.as_bytes()).unwrap();
        }
    }
    zip.finish().unwrap().into_inner()
}

#[test]
fn binary_budget_includes_the_loader_and_accepts_the_exact_limit() {
    for extra in [0, 1] {
        let mut zip = ZipWriter::new(tempfile::tempfile().unwrap());
        let opt = SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated);
        for name in FILES {
            zip.start_file(format!("MKX-Hub-v1.2.3/{name}"), opt)
                .unwrap();
            let size = match name {
                "MKX-Hub.exe" => MAX_BINARIES - 5 * MIB,
                "MKX-Hub.asi" => 3 * MIB,
                "Ultimate-ASI-Loader.bin" => 2 * MIB + extra,
                _ => 1,
            };
            io::copy(&mut io::repeat(0).take(size), &mut zip).unwrap();
        }
        let dir = tempfile::tempdir().unwrap();
        let mut file = zip.finish().unwrap();
        assert_eq!(unpack(&mut file, dir.path(), "1.2.3").is_ok(), extra == 0);
    }
}

#[test]
fn installed_pair_must_match_the_unpacked_bytes_before_start() {
    use std::fs;
    for changed in [Some(FILES[0]), Some(FILES[1]), None] {
        let parent = tempfile::tempdir().unwrap();
        let root = parent.path().join("MKX Hub");
        let records = parent.path().join("Записи");
        fs::create_dir(&root).unwrap();
        fs::create_dir(&records).unwrap();
        let config = root.join("settings.json");
        let db = root.join("records/archive.db");
        let replay = records.join("match.mkxr");
        fs::create_dir(root.join("records")).unwrap();
        for path in [&config, &db, &replay] {
            fs::write(path, b"preserve").unwrap();
        }
        let directory = tempfile::tempdir_in(&root).unwrap();
        let mut zip = tempfile::tempfile().unwrap();
        zip.write_all(&fixture("MKX-Hub-v1.2.3/MKX-Hub.exe", false, false))
            .unwrap();
        let stage = directory.path().to_owned();
        let binaries = unpack(&mut zip, &stage, "1.2.3").unwrap();
        for name in &FILES[..2] {
            fs::write(root.join(name), b"old!").unwrap();
        }
        let pending = crate::Pending(Prepared {
            directory,
            payload: zip,
            setup_digest: None,
            binaries,
            version: "1.2.3".into(),
            sums: vec![],
            signature: vec![],
        });
        let result = pending
            .apply(
                || {
                    if let Some(name) = changed
                        && !stage.join(FILES[0]).exists()
                    {
                        // Same size, different bytes.
                        fs::write(root.join(name), b"MKX-Hub.dll").unwrap();
                    }
                    true
                },
                |_, _, _| {
                    assert!(changed.is_none(), "changed binary started");
                    #[cfg(windows)]
                    for name in &FILES[..2] {
                        assert!(fs::write(root.join(name), b"bad!").is_err());
                    }
                    true
                },
            )
            .unwrap();
        let expected = if changed.is_some() {
            crate::ResultState::Invalid
        } else {
            crate::ResultState::Installed
        };
        assert_eq!(result, expected);
        for name in &FILES[..2] {
            let bytes = if changed.is_some() { "old!" } else { name };
            assert_eq!(fs::read(root.join(name)).unwrap(), bytes.as_bytes());
        }
        for path in [&config, &db, &replay] {
            assert_eq!(fs::read(path).unwrap(), b"preserve");
        }
    }
}

#[test]
fn fixed_destinations_and_limits() {
    let first = "MKX-Hub-v1.2.3/MKX-Hub.exe";
    for (entry, link, large, ok) in [
        (first, false, false, true),
        ("MKX-Hub-v1.2.3/MKXHub.exe", false, false, false),
        ("../outside", false, false, false),
        ("MKX-Hub-v1.2.3/../settings.json", false, false, false),
        ("MKX-Hub-v1.2.3/records/x", false, false, false),
        ("MKX-Hub-v1.2.3/MKX-Hub.exe:stream", false, false, false),
        (first, true, false, false),
        (first, false, true, false),
    ] {
        let root = tempfile::tempdir().unwrap();
        let dir = tempfile::tempdir_in(root.path()).unwrap();
        let mut file = tempfile::tempfile().unwrap();
        file.write_all(&fixture(entry, link, large)).unwrap();
        assert_eq!(
            unpack(&mut file, dir.path(), "1.2.3").is_ok(),
            ok,
            "{entry}"
        );
        assert_eq!(root.path().read_dir().unwrap().count(), 1);
    }
}

#[test]
#[ignore = "run with a locally generated, disposable signed release"]
fn local_release() {
    let source = std::path::PathBuf::from(std::env::var_os("MKX_TEST_RELEASE").unwrap());
    let key = std::fs::read_to_string(source.join("test.pub")).unwrap();
    let version = "1.2.3";
    for scenario in ["resume", "restart", "corrupt", "truncated"] {
        let root = tempfile::tempdir().unwrap();
        let mut offsets = vec![];
        let result = stage(
            root.path(),
            version,
            |name, offset, out| {
                let mut data = std::fs::read(source.join(name))?;
                if !name.ends_with(".zip") {
                    return out.write_all(&data);
                }
                offsets.push(offset);
                if scenario == "corrupt" {
                    data[0] ^= 1;
                }
                if offsets.len() == 1 || scenario == "truncated" {
                    out.write_all(&data[..123])?;
                    return Err(io::ErrorKind::UnexpectedEof.into());
                }
                if scenario == "restart" && offset > 0 {
                    return Err(io::ErrorKind::Unsupported.into());
                }
                out.write_all(&data[offset as usize..])
            },
            &[&key],
        );
        if scenario == "corrupt" || scenario == "truncated" {
            assert!(result.is_err());
            if scenario == "truncated" {
                assert_eq!(offsets.len(), 3);
            }
        } else {
            let mut prepared = result.unwrap();
            assert_eq!(prepared.version(), version);
            for name in FILES {
                assert_eq!(
                    std::fs::read(prepared.path().join(name)).unwrap(),
                    std::fs::read(source.join("MKX-Hub-v1.2.3").join(name)).unwrap()
                );
            }
            prepared.queue(root.path()).unwrap();
            drop(prepared);
            let mut prefs = crate::Preferences {
                confirmed: true,
                outcome: crate::Outcome::Available(version.into()),
                ..Default::default()
            };
            let reuse = |p: &crate::Preferences, result: &crate::Outcome| {
                reusable_with_keys(root.path(), p, result, &[&key])
            };
            assert!(reuse(&prefs, &prefs.outcome));
            assert!(!reuse(&prefs, &crate::Outcome::Available("1.2.4".into())));
            assert!(!reuse(&prefs, &crate::Outcome::Current));
            assert!(!reusable(root.path(), &prefs, &prefs.outcome));
            prefs.mode = crate::Mode::Notify;
            assert!(!reuse(&prefs, &crate::Outcome::Failed));
            prefs.mode = crate::Mode::Auto;
            prefs.skipped = Some(version.into());
            assert!(!reuse(&prefs, &crate::Outcome::Failed));
            prefs.skipped = None;
            let offline = crate::Outcome::Failed;
            prefs.record_check(1234, offline.clone(), reuse(&prefs, &offline));
            assert!(prefs.failed_recheck);
            assert_eq!(eligible(&prefs), Some(version));
            let cached = read_pending(root.path(), version, &[&key]).unwrap();
            assert_eq!(cached.version(), version);
            let extracted = cached.path().to_owned();
            let binaries = ["MKX-Hub.exe", "MKX-Hub.asi"];
            for name in binaries {
                std::fs::write(root.path().join(name), name).unwrap();
            }
            let result = crate::Pending(cached)
                .apply(
                    || true,
                    |_, actual, _| {
                        assert_eq!(actual, version);
                        for name in binaries {
                            assert_eq!(
                                std::fs::read(root.path().join(name)).unwrap(),
                                std::fs::read(source.join("MKX-Hub-v1.2.3").join(name)).unwrap()
                            );
                            std::fs::write(extracted.join(name), b"occupied").unwrap();
                        }
                        scenario == "resume"
                    },
                )
                .unwrap();
            if scenario == "resume" {
                assert_eq!(result, crate::ResultState::Installed);
            } else {
                assert_eq!(result, crate::ResultState::RolledBack);
                for name in binaries {
                    assert_eq!(
                        std::fs::read_to_string(root.path().join(name)).unwrap(),
                        name
                    );
                }
            }
            for name in binaries {
                std::fs::remove_file(root.path().join(name)).unwrap();
            }
            assert!(read_pending(root.path(), version, &KEYS).is_err());
            let path = root.path().join(CACHE);
            let mut data = std::fs::read(&path).unwrap();
            *data.last_mut().unwrap() ^= 1;
            std::fs::write(path, data).unwrap();
            assert!(!reuse(&prefs, &offline));
            assert!(!reuse(&prefs, &prefs.outcome));
            assert!(read_pending(root.path(), version, &[&key]).is_err());
            discard(root.path()).unwrap();
            if scenario == "restart" {
                assert_eq!(offsets, [0, 123, 0]);
            } else {
                assert_eq!(offsets, [0, 123]);
            }
        }
        assert_eq!(root.path().read_dir().unwrap().count(), 0);
    }
}

#[test]
fn cache_requires_consent_and_an_eligible_version() {
    use crate::{Mode, Outcome, Preferences};
    let root = tempfile::tempdir().unwrap();
    let path = root.path().join(CACHE);
    std::fs::write(&path, b"foreign").unwrap();
    let v = "99.0.0".to_owned();
    let mut p = Preferences {
        mode: Mode::Auto,
        confirmed: false,
        outcome: Outcome::Available(v.clone()),
        ..Default::default()
    };
    assert!(pending(root.path(), &p).unwrap().is_none());
    p.confirmed = true;
    assert!(pending(root.path(), &p).is_err());
    p.mode = Mode::Notify;
    assert!(pending(root.path(), &p).unwrap().is_none());
    p.mode = Mode::Auto;
    p.skipped = Some(v.clone());
    assert!(pending(root.path(), &p).unwrap().is_none());
    p.rolled_back = p.skipped.take();
    assert!(pending(root.path(), &p).unwrap().is_none());
    p.outcome = Outcome::Available("0.0.1".into());
    assert!(pending(root.path(), &p).unwrap().is_none());
    assert!(discard(root.path()).is_err());
    assert_eq!(std::fs::read(path).unwrap(), b"foreign");
}

#[test]
fn installer_manifest_requires_the_setup_and_both_exact_binaries() {
    let v = "1.0.0-beta.4";
    let setup = format!("{}  MKX-Hub-v{v}-Setup.exe\n", "aa".repeat(32));
    let exe = format!("{}  MKX-Hub.exe\n", "bb".repeat(32));
    let asi = format!("{}  MKX-Hub.asi\n", "cc".repeat(32));
    let valid = format!("{setup}{exe}{asi}");
    let payload = hashes(v, valid.as_bytes()).unwrap();
    assert_eq!(payload.asset(v), "MKX-Hub-v1.0.0-beta.4-Setup.exe");
    assert_eq!(
        payload,
        Package::Setup {
            digest: [0xaa; 32],
            pair: [[0xbb; 32], [0xcc; 32]]
        }
    );
    assert!(hashes("1.0.0-beta.5", valid.as_bytes()).is_none());
    for bad in [
        format!("{setup}{exe}"),
        format!("{setup}{asi}"),
        format!("{exe}{asi}"),
        format!("{valid}{exe}"),
        format!("{valid}{setup}"),
        format!("{valid}{}  MKX-Hub-v{v}.zip\n", "ff".repeat(32)),
        valid.replace("MKX-Hub.asi", "../MKX-Hub.asi"),
        valid.replace("Setup.exe", "Setup.exe.exe"),
        valid.replace("MKX-Hub.exe", "MKXHub.exe"),
        valid.replace("aa", "AA"),
    ] {
        assert!(hashes(v, bad.as_bytes()).is_none(), "{bad}");
    }
}

#[test]
fn altered_installer_cannot_reach_the_process_or_replacement_step() {
    let root = tempfile::tempdir().unwrap();
    let mut payload = tempfile::tempfile_in(root.path()).unwrap();
    payload.write_all(b"changed").unwrap();
    let directory = tempfile::tempdir_in(root.path()).unwrap();
    let prepared = Prepared {
        directory,
        payload,
        setup_digest: Some(Sha256::digest(b"expected").into()),
        binaries: [[0; 32]; 2],
        signature: vec![],
        sums: vec![],
        version: "1.0.0-beta.4".into(),
    };
    let result = crate::Pending(prepared)
        .apply(|| true, |_, _, _| panic!("unexpected launch"))
        .unwrap();
    assert_eq!(result, crate::ResultState::Invalid);
    assert_eq!(root.path().read_dir().unwrap().count(), 0);
}

#[cfg(windows)]
#[test]
#[ignore = "requires an isolated signed NSIS release fixture"]
fn local_setup_release() {
    use crate::{Pending, ResultState};
    use std::fs;
    let source = std::path::PathBuf::from(std::env::var_os("MKX_TEST_SETUP").unwrap());
    let key = fs::read_to_string(source.join("test.pub")).unwrap();
    let version = "1.0.0-beta.4";
    let installer = "MKX-Hub-v1.0.0-beta.4-Setup.exe";
    let parent = tempfile::tempdir().unwrap();
    let root = parent.path().join("MKX Hub тест");
    fs::create_dir(&root).unwrap();
    let mut attempts = vec![];
    let mut package = stage(
        &root,
        version,
        |name, offset, out| {
            let data = fs::read(source.join(name))?;
            if name != installer {
                assert!(matches!(name, "SHA256SUMS" | "SHA256SUMS.minisig"));
                return out.write_all(&data);
            }
            attempts.push(offset);
            if attempts.len() == 1 {
                out.write_all(&data[..123])?;
                return Err(io::ErrorKind::UnexpectedEof.into());
            }
            out.write_all(&data[offset as usize..])
        },
        &[&key],
    )
    .unwrap();
    assert_eq!(attempts, [0, 123]);
    assert_eq!(package.path().read_dir().unwrap().count(), 0);
    package.queue(&root).unwrap();
    drop(package);
    assert!(read_pending(&root, version, &KEYS).is_err());
    let load = || Pending(read_pending(&root, version, &[&key]).unwrap());
    let deferred = load().apply(|| false, |_, _, _| panic!("busy")).unwrap();
    assert_eq!(deferred, ResultState::Deferred);
    for name in [
        FILES[0],
        FILES[1],
        "settings.json",
        "archive.db",
        "Uninstall.exe",
    ] {
        fs::write(root.join(name), b"keep").unwrap();
    }
    for accept in [false, true] {
        let pending = load();
        let dir = pending.0.path().to_owned();
        let result = pending
            .apply(
                || true,
                |exe, v, _| {
                    assert_eq!(v, version);
                    assert_eq!(exe, root.join(FILES[0]));
                    for name in &FILES[..2] {
                        assert_eq!(
                            fs::read(root.join(name)).unwrap(),
                            fs::read(source.join(name)).unwrap()
                        );
                    }
                    accept
                },
            )
            .unwrap();
        assert!(!dir.exists());
        if accept {
            assert_eq!(result, ResultState::Installed);
        } else {
            assert_eq!(result, ResultState::RolledBack);
            for name in &FILES[..2] {
                assert_eq!(fs::read(root.join(name)).unwrap(), b"keep");
            }
        }
        for name in ["settings.json", "archive.db", "Uninstall.exe"] {
            assert_eq!(fs::read(root.join(name)).unwrap(), b"keep");
        }
    }
    let file = root.join(CACHE);
    let mut bytes = fs::read(&file).unwrap();
    *bytes.last_mut().unwrap() ^= 1;
    fs::write(&file, bytes).unwrap();
    assert!(read_pending(&root, version, &[&key]).is_err());
}
