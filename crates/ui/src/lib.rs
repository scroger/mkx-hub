//! UI components and theme shared by the launcher window and the in-game overlay.
#![forbid(unsafe_code)]

use icu_properties::{
    CodePointMapData, CodePointSetData,
    props::{
        DefaultIgnorableCodePoint, Emoji, EmojiModifier, ExtendedPictographic, GeneralCategory,
    },
};
use std::fmt::Write;

/// Convert the active Steam desktop account to the same decimal ID used by players.
/// An empty value is a signed-out or unverified viewer.
pub fn viewer_id(account: u32) -> String {
    if account == 0 {
        return String::new();
    }
    (0x0110_0001_0000_0000_u64 | u64::from(account)).to_string()
}

/// Only a unique, full ID match may identify the viewer. Never infer from names.
pub fn viewer_side(viewer: &str, ids: [Option<&str>; 2]) -> Option<usize> {
    if viewer.is_empty() {
        return None;
    }
    match ids.map(|id| id == Some(viewer)) {
        [true, false] => Some(0),
        [false, true] => Some(1),
        _ => None,
    }
}

/// Render hidden characters without modifying the name used for storage and search.
pub fn display_nickname(name: &str) -> String {
    let categories = CodePointMapData::<GeneralCategory>::new();
    let ignorable = CodePointSetData::new::<DefaultIgnorableCodePoint>();
    let emoji = CodePointSetData::new::<Emoji>();
    let pictographic = CodePointSetData::new::<ExtendedPictographic>();
    let modifier = CodePointSetData::new::<EmojiModifier>();
    let mut label = String::with_capacity(name.len());
    let mut chars = name.chars().peekable();
    let mut previous = None;
    let mut after_picture = false;
    let only_spaces = name.chars().all(char::is_whitespace);
    while let Some(c) = chars.next() {
        // Keep presentation selectors and joiners within visible emoji sequences.
        let selector =
            matches!(c, '\u{fe0e}' | '\u{fe0f}') && previous.is_some_and(|p| emoji.contains(p));
        let joiner = c == '\u{200d}'
            && after_picture
            && chars
                .peek()
                .is_some_and(|&next| pictographic.contains(next));
        let hidden = matches!(
            categories.get(c),
            GeneralCategory::Unassigned | GeneralCategory::Control | GeneralCategory::Format
        ) || ignorable.contains(c)
            || c == '\u{2800}'
            || (c.is_whitespace() && (only_spaces || c != ' '));
        if hidden && !selector && !joiner {
            write!(label, "[U+{:04X}]", c as u32).unwrap();
        } else {
            label.push(c);
        }
        after_picture =
            pictographic.contains(c) || (after_picture && (selector || modifier.contains(c)));
        previous = Some(c);
    }
    label
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn same_replay_follows_the_viewer() {
        let ids = [Some("76561197960265729"), Some("76561197960265730")];
        for (account, side) in [
            (1, Some(0)),
            (2, Some(1)),
            (3, None),
            (0, None),
            (1, Some(0)),
        ] {
            assert_eq!(viewer_side(&viewer_id(account), ids), side);
        }
    }

    #[test]
    fn no_guess_from_partial_duplicate_or_missing_ids() {
        let me = viewer_id(1);
        let id = Some(me.as_str());
        for ids in [
            [None, None],
            [id, id],
            [Some("1"), Some("7656119796026572")],
            [Some(""), None],
        ] {
            assert_eq!(viewer_side(&me, ids), None);
        }
        assert_eq!(viewer_side("", [Some(""), None]), None);
        assert_eq!(viewer_side(&me, [None, id]), Some(1));
    }

    #[test]
    fn hidden_characters_and_fillers() {
        assert_eq!(
            display_nickname("A\u{0378}\u{200b}\u{3164}\u{2800}B"),
            "A[U+0378][U+200B][U+3164][U+2800]B"
        );
        assert_eq!(
            display_nickname("\u{202e}\n\u{e0001}"),
            "[U+202E][U+000A][U+E0001]"
        );
        assert_eq!(display_nickname("  "), "[U+0020][U+0020]");
    }

    #[test]
    fn visible_names_and_emoji() {
        for name in ["Саб Зиро", "e\u{301}", "👩🏽‍💻", "❤️‍🔥", "雪"] {
            assert_eq!(display_nickname(name), name);
        }
        assert_eq!(display_nickname("A\u{200d}B\u{fe0f}"), "A[U+200D]B[U+FE0F]");
    }
}
