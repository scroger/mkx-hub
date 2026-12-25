fn main() {
    // The window exists on Windows only; other targets build an empty binary.
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }
    embed_icon();
    // Task dialogs use explicit action labels instead of ambiguous Yes/No.
    println!("cargo:rustc-link-arg=/MANIFEST:EMBED");
    println!(
        "cargo:rustc-link-arg=/MANIFESTDEPENDENCY:type='win32' name='Microsoft.Windows.Common-Controls' version='6.0.0.0' processorArchitecture='*' publicKeyToken='6595b64144ccf1df' language='*'"
    );
    let config = slint_build::CompilerConfiguration::new()
        .with_style("fluent-dark".into())
        .embed_resources(slint_build::EmbedResourcesKind::EmbedFiles);
    slint_build::compile_with_config("ui/main.slint", config).expect("compile ui/main.slint");
}

// Emit the same RT_ICON and RT_GROUP_ICON records on Windows and cross builds,
// without depending on an SDK resource compiler being in PATH.
fn embed_icon() {
    fn record(res: &mut Vec<u8>, kind: u16, id: u16, data: &[u8]) {
        res.extend_from_slice(&(data.len() as u32).to_le_bytes());
        res.extend_from_slice(&32u32.to_le_bytes());
        for word in [
            0xffff,
            kind,
            0xffff,
            id,
            0,
            0,
            if kind == 0 { 0 } else { 0x1030 },
            0,
            0,
            0,
            0,
            0,
        ] {
            res.extend_from_slice(&word.to_le_bytes());
        }
        res.extend_from_slice(data);
        res.resize(res.len().next_multiple_of(4), 0);
    }

    println!("cargo:rerun-if-changed=launcher.ico");
    let ico = include_bytes!("launcher.ico");
    assert_eq!(ico[..4], [0, 0, 1, 0]);
    let count = u16::from_le_bytes([ico[4], ico[5]]);
    let mut res = Vec::new();
    record(&mut res, 0, 0, &[]);
    let mut group = ico[..6].to_vec();
    for id in 1..=count {
        let start = 6 + usize::from(id - 1) * 16;
        let entry = &ico[start..start + 16];
        let size = u32::from_le_bytes(entry[8..12].try_into().unwrap()) as usize;
        let offset = u32::from_le_bytes(entry[12..].try_into().unwrap()) as usize;
        record(&mut res, 3, id, &ico[offset..offset + size]);
        group.extend_from_slice(&entry[..12]);
        group.extend_from_slice(&id.to_le_bytes());
    }
    record(&mut res, 14, 1, &group);
    let path = std::path::PathBuf::from(std::env::var_os("OUT_DIR").unwrap()).join("launcher.res");
    std::fs::write(&path, res).unwrap();
    println!("cargo:rustc-link-arg-bin=MKX-Hub={}", path.display());
}
