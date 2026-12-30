//! Verified metadata for Steam build 5780873. Each file matched the size and
//! SHA-1 in an installed depot manifest before its SHA-256 was recorded.
//! The table describes originals. It grants no permissions to replace files.

use std::{cmp::Ordering, sync::LazyLock};
use xz2::stream::{Action, Status, Stream};

type Entry = (&'static str, u64, &'static str);

struct Index {
    originals: Vec<Entry>,
    tracked: Vec<Entry>,
}

// One immutable text buffer owns all path and digest strings. The index and
// the small discovery list borrow from it for the lifetime of the process.
static TEXT: LazyLock<String> = LazyLock::new(|| {
    const PACKED: &[u8] = include_bytes!("stock.tsv.xz");
    const BYTES: usize = 400_036;
    let mut decoder = Stream::new_stream_decoder(1 << 20, 0).expect("stock XZ decoder");
    let mut bytes = vec![0; BYTES + 1];
    let status = decoder
        .process(PACKED, &mut bytes, Action::Finish)
        .expect("embedded stock metadata");
    assert_eq!(status, Status::StreamEnd);
    assert_eq!(decoder.total_in(), PACKED.len() as u64);
    assert_eq!(decoder.total_out(), BYTES as u64);
    bytes.truncate(BYTES);
    String::from_utf8(bytes).expect("stock metadata encoding")
});

// The XZ stream contains sorted tab-separated rows with the game-relative
// path, byte length, SHA-256 and a flag for automatic discovery.
static INDEX: LazyLock<Index> = LazyLock::new(|| {
    let mut originals = Vec::with_capacity(3811);
    let mut tracked = Vec::with_capacity(252);
    for row in TEXT.lines() {
        let (path, rest) = row.split_once('\t').expect("stock path");
        let (size, rest) = rest.split_once('\t').expect("stock size");
        let (sha, flag) = rest.split_once('\t').expect("stock digest");
        let entry = (path, size.parse().expect("stock byte length"), sha);
        originals.push(entry);
        if flag == "1" {
            tracked.push(entry);
        }
    }
    Index { originals, tracked }
});

fn compare(a: &str, b: &str) -> Ordering {
    a.as_bytes()
        .iter()
        .map(u8::to_ascii_lowercase)
        .cmp(b.as_bytes().iter().map(u8::to_ascii_lowercase))
}

/// Canonical relative path, byte length and lowercase SHA-256 of an original.
/// Only an exact game-relative path is accepted, ignoring ASCII case.
pub fn lookup(target: &str) -> Option<(&'static str, u64, &'static str)> {
    let entries = originals();
    entries
        .binary_search_by(|entry| compare(entry.0, target))
        .ok()
        .map(|index| entries[index])
}

/// All verified originals, including localizations regardless of the active language.
pub fn originals() -> &'static [(&'static str, u64, &'static str)] {
    &INDEX.originals
}

/// Only the asset slots monitored by automatic discovery.
pub fn assets() -> &'static [(&'static str, u64, &'static str)] {
    &INDEX.tracked
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn originals_have_unique_case_insensitive_targets() {
        assert_eq!(originals().len(), 3811);
        assert!(
            originals()
                .windows(2)
                .all(|pair| compare(pair[0].0, pair[1].0).is_lt())
        );
        for &entry @ (path, size, sha) in originals() {
            assert!(path.split('/').all(|c| !matches!(c, "" | "." | "..")));
            assert!(path.is_ascii() && !path.contains([':', '\\']));
            assert!(size > 0 && sha.len() == 64);
            assert!(sha.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f')));
            assert_eq!(lookup(&path.to_ascii_uppercase()), Some(entry));
        }
        for path in [
            "CHAR_Sonya_A.xxx",
            "Asset/CHAR_Sonya_A(1).xxx",
            "Asset/../Asset/CHAR_Sonya_A.xxx",
            "Asset/CHAR_Jason_B.xxx",
        ] {
            assert!(lookup(path).is_none());
        }
    }

    #[test]
    fn discovery_stays_limited_to_the_supported_slots() {
        let expected = originals().iter().copied().filter(|(path, _, _)| {
            let path = path.to_ascii_lowercase();
            path.ends_with(".xxx")
                && (path.starts_with("asset/char_")
                    || path.starts_with("asset/snd_mus_")
                    || path.starts_with("asset/bgnd_trainingroom")
                    || matches!(
                        path.as_str(),
                        "asset/ui_i_permanentui_scriptassets.xxx" | "asset/ui_ps_arenaselect.xxx"
                    ))
        });
        assert_eq!(assets().len(), 252);
        assert!(expected.eq(assets().iter().copied()));
    }

    #[test]
    fn all_shipped_localization_tables_are_available_together() {
        for language in [
            "ENG", "ESP", "FRA", "GER", "ITA", "POL", "POR", "RUS", "SPA",
        ] {
            assert!(lookup(&format!("Localization/Coalesced.{language}")).is_some());
        }
        for path in [
            "Config/Coalesced.ini",
            "X64TOC.txt",
            "X64TOCClear.txt",
            "MKScript/MK10OnlineTweaks.mko",
        ] {
            assert!(lookup(path).is_some(), "{path}");
        }
    }
}
