//! Check the Slint source directly, including on hosts without the Windows UI.
use std::collections::BTreeMap;

const THEME: &str = include_str!("../theme.slint");

fn palette() -> BTreeMap<&'static str, &'static str> {
    let mut colors = BTreeMap::new();
    for line in THEME.lines() {
        if let Some(property) = line.trim().strip_prefix("out property <color> ") {
            let (name, value) = property.trim_end_matches(';').split_once(':').unwrap();
            let hex = value.trim().strip_prefix('#').unwrap();
            assert!(matches!(hex.len(), 6 | 8), "invalid color {name}");
            assert!(colors.insert(name, hex).is_none());
        }
    }
    colors
}

// WCAG relative luminance in linear sRGB. Composite a translucent backdrop
// over white to test its brightest possible appearance behind light text.
fn luminance(hex: &str) -> f64 {
    let byte = |i| u8::from_str_radix(&hex[i..i + 2], 16).unwrap() as f64 / 255.0;
    let alpha = if hex.len() == 8 { byte(6) } else { 1.0 };
    let linear = |i| {
        let c = byte(i) * alpha + (1.0 - alpha);
        if c <= 0.04045 {
            c / 12.92
        } else {
            ((c + 0.055) / 1.055).powf(2.4)
        }
    };
    0.2126 * linear(0) + 0.7152 * linear(2) + 0.0722 * linear(4)
}

fn check(foregrounds: &[&str], backgrounds: &[&str], minimum: f64) {
    let colors = palette();
    for fg in foregrounds {
        assert_eq!(colors[fg].len(), 6, "expected opaque foreground {fg}");
        let a = luminance(colors[fg]);
        for bg in backgrounds {
            let b = luminance(colors[bg]);
            let ratio = (a.max(b) + 0.05) / (a.min(b) + 0.05);
            assert!(ratio >= minimum, "{fg} on {bg}: {ratio:.4} < {minimum}");
        }
    }
}

#[test]
fn normal_text_including_small_labels() {
    check(
        &[
            "text",
            "secondary",
            "muted",
            "accent",
            "gold",
            "loss",
            "win",
            "description",
        ],
        &["background", "panel"],
        4.5,
    );
    check(&["metadata"], &["header", "steel"], 4.5);
    check(
        &["text", "secondary", "metadata", "gold", "accent"],
        &["background", "row-alt", "row-hover", "row-selected"],
        4.5,
    );
    check(&["accent"], &["drop-scrim"], 4.5);
}

#[test]
fn selection_marker_and_suggestion_border() {
    check(&["accent"], &["row-selected"], 3.0);
    check(
        &["accent-muted"],
        &["panel", "row-selected", "row-hover", "background"],
        3.0,
    );
}

#[test]
fn controls_and_keyboard_focus() {
    check(
        &["text", "accent"],
        &["control", "control-hover", "selected-control"],
        4.5,
    );
    check(
        &["background"],
        &["accent", "primary-hover", "primary-down"],
        4.5,
    );
    check(
        &["accent", "input-outline"],
        &["background", "panel", "control", "control-hover"],
        3.0,
    );
}

#[test]
fn menu_and_switch_states() {
    check(&["secondary", "accent"], &["background", "control"], 4.5);
    check(
        &["secondary", "accent", "primary-down"],
        &["background", "selected-control", "control-hover"],
        3.0,
    );
}
