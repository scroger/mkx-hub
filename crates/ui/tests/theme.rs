//! Keep visual constants in the theme. Zero is also used for layout origins.
use std::path::Path;

fn is_style_literal(token: &str) -> bool {
    token.starts_with('#')
        || ["px", "rem", "pt", "ms", "s"].iter().any(|unit| {
            token
                .strip_suffix(unit)
                .and_then(|n| n.parse::<f64>().ok())
                .is_some_and(|n| n != 0.0)
        })
}

fn check_components(dir: &Path) {
    for entry in std::fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            check_components(&path);
        } else if path.extension().is_some_and(|ext| ext == "slint")
            && path.file_name().unwrap() != "theme.slint"
        {
            let source = std::fs::read_to_string(&path).unwrap();
            for (index, line) in source.lines().enumerate() {
                let fragments = line.split('"').step_by(2);
                for fragment in fragments {
                    let (code, comment) = fragment.split_once("//").unwrap_or((fragment, ""));
                    if let Some(token) = code
                        .split(|c: char| !c.is_ascii_alphanumeric() && !matches!(c, '#' | '.'))
                        .find(|token| is_style_literal(token))
                    {
                        panic!("{}:{} move {token} into Theme", path.display(), index + 1);
                    }
                    if !comment.is_empty() {
                        break;
                    }
                }
            }
        }
    }
}

#[test]
fn components_use_theme_for_dimensions_and_hex_colors() {
    let ui = Path::new(env!("CARGO_MANIFEST_DIR"));
    check_components(ui);
    check_components(&ui.join("../../app/ui"));
}
