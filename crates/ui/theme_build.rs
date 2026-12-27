//! Export shared color and size constants without linking Slint into the game.
use std::{env, fs, path::PathBuf};

pub(crate) fn generate(path: &str) {
    println!("cargo:rerun-if-changed={path}");
    let theme = fs::read_to_string(path).unwrap();
    let mut output = String::new();
    for (kind, names) in [
        (
            "color",
            "portrait-edge table-title table-line table-dark profile-steam result-win-fill result-loss-fill result-win-border result-loss-border stat-win stat-loss stat-rate stat-divider background gold text panel panel-outline control selected-control metadata secondary accent steel header row-selected row-hover row-alt win loss search-hit set-outline disabled-text matrix-neutral matrix-empty overview-tint matrix-quiet matrix-poor matrix-negative matrix-even matrix-positive matrix-great",
        ),
        (
            "length",
            "player-popup fighter-popup filter-reset-width notice-width control-height outer-gap small-gap profile-name-size stat-size header-height row-height row-inset column-gap profile-inset matrix-radius home-avatar empty-avatar home-mark account-inset tight-gap date-width date-indent duration-width arena-width result-width result-short result-long selection-width selection-inset row-action-size icon-size stack-inset nick-height score-size body-size caption-size portrait-size trait-size",
        ),
        (
            "duration",
            "highlight-time page-time light-in light-out first-frame notice-timeout",
        ),
        ("float", "page-shade"),
    ] {
        for name in names.split_whitespace() {
            let prefix = format!("out property <{kind}> {name}: ");
            let value = theme
                .lines()
                .find_map(|line| line.trim().strip_prefix(&prefix))
                .and_then(|s| s.strip_suffix(';'))
                .unwrap_or_else(|| panic!("Missing {name} in {path}"));
            let id = name.replace('-', "_").to_uppercase();
            match kind {
                "duration" => {
                    let ms = value
                        .strip_suffix("ms")
                        .and_then(|v| v.parse::<u64>().ok())
                        .filter(|&n| n > 0)
                        .unwrap_or_else(|| panic!("{name}: expected positive milliseconds"));
                    output.push_str(&format!("pub const {id}:std::time::Duration=std::time::Duration::from_millis({ms});\n"));
                }
                "float" => {
                    let shade = value
                        .parse::<f32>()
                        .ok()
                        .filter(|v| (0.0..=1.0).contains(v))
                        .unwrap_or_else(|| panic!("{name}: expected shade between 0 and 1"));
                    output.push_str(&format!("pub const {id}:f32={shade:?};\n"));
                }
                "color" => {
                    let hex = value
                        .strip_prefix('#')
                        .filter(|v| v.len() == 6)
                        .unwrap_or_else(|| panic!("{name}: expected #RRGGBB"));
                    let rgb = [0, 2, 4].map(|i| u8::from_str_radix(&hex[i..i + 2], 16).unwrap());
                    output.push_str(&format!("pub const {id}:[u8;3]={rgb:?};\n"));
                }
                _ => {
                    let px = value
                        .strip_suffix("px")
                        .and_then(|s| s.parse::<usize>().ok())
                        .unwrap_or_else(|| panic!("{name}: expected integer pixels"));
                    output.push_str(&format!("pub const {id}:usize={px};\n"));
                }
            }
        }
    }
    fs::write(
        PathBuf::from(env::var_os("OUT_DIR").unwrap()).join("theme.rs"),
        output,
    )
    .unwrap();
}
