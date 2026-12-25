//! Read-only observations from the game's recording and round boundaries.

use crate::addr;

/// Match a temporary slot by both name and payload size. A slot can be reused.
pub fn recorded_mode<'a>(slots: &'a [u8], name: &str, size: u32) -> Option<&'a str> {
    let payload = size.checked_sub(8)?;
    if name.is_empty() || payload == 0 {
        return None;
    }
    let (headers, tail) = slots.as_chunks::<{ addr::HEADER_SIZE }>();
    if !tail.is_empty() {
        return None;
    }
    let mut matching = headers.iter().filter(|h| {
        let field = &h[addr::HDR_MATCH_NAME..addr::HDR_DISPLAY_DATE];
        field.split(|b| *b == 0).next() == Some(name.as_bytes())
            && h[addr::HDR_BUFFER_SIZE..] == payload.to_le_bytes()
    });
    let h = matching.next()?;
    if matching.next().is_some() {
        return None;
    }
    let bytes = &h[addr::HDR_MODE..addr::HDR_MATCH_NAME];
    let code = &bytes[..bytes.iter().position(|b| *b == 0)?];
    (code.starts_with(b"GM_")
        && code
            .iter()
            .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit() || *b == b'_'))
    .then(|| std::str::from_utf8(code).ok())?
}

/// Do not expose player addresses outside the game thread.
pub fn winner_side(players: [usize; 2], winner: usize) -> &'static str {
    match (winner, players) {
        (0, _) => "none",
        (w, [p1, p2]) if w == p1 && w != p2 => "P1",
        (w, [p1, p2]) if w == p2 && w != p1 => "P2",
        _ => "unknown",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn checks_slot_name_size_and_ambiguity() {
        let mut h = [0; addr::HEADER_SIZE];
        let name = "RecentRecording2";
        let mode = "GM_PLAYER_MATCH_ON_KOTH";
        h[addr::HDR_MATCH_NAME..][..name.len()].copy_from_slice(name.as_bytes());
        h[addr::HDR_MODE..][..mode.len()].copy_from_slice(mode.as_bytes());
        h[addr::HDR_BUFFER_SIZE..].copy_from_slice(&450u32.to_le_bytes());
        assert_eq!(recorded_mode(&h, name, 458), Some(mode));
        assert_eq!(recorded_mode(&h, name, 450), None);
        assert_eq!(recorded_mode(&h[..100], name, 458), None);
        assert_eq!(recorded_mode(&h, "RecentRecording", 458), None);
        assert_eq!(recorded_mode(&h.repeat(2), name, 458), None);
        h[addr::HDR_MODE] = 0xff;
        assert_eq!(recorded_mode(&h, name, 458), None);
    }
    #[test]
    fn winner_must_match_one_slot() {
        for (ptr, side) in [(0, "none"), (1, "P1"), (2, "P2"), (3, "unknown")] {
            assert_eq!(winner_side([1, 2], ptr), side);
        }
        assert_eq!(winner_side([1, 1], 1), "unknown");
    }
}
