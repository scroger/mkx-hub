//! A decoded match recording: eight streams after `[u32 crc][u32 len]`.
//!
//! Stream 0 holds start-up data (game version, `bgnd_<arena>`, `char_<fighter>_<costume>`,
//! `trait_<fighter><N>`), stream 2 the per-frame fenceposts (`TickCounter` = 0xFF0004).

use serde::{Deserialize, Serialize};
use std::fmt;

/// What the archive keeps about a recording, read from the recording itself.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct RecInfo {
    /// Game version string written by the game (`0.308-05.126703.1`).
    pub version: String,
    /// Arena script name (`AztecCourtyard`).
    pub arena: String,
    /// Fighter script name + costume per side (`cagejr_n`).
    pub fighters: Vec<String>,
    /// Variation trait per side (`cagejr3`).
    pub variations: Vec<String>,
    /// Number of recorded frames (60 per second).
    pub frames: u32,
}

impl RecInfo {
    /// Duration in seconds.
    pub fn seconds(&self) -> u32 {
        self.frames / 60
    }
}

/// Why a recording body could not be parsed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RecError {
    TooShort,
    BadLength,
    BadChecksum,
    InvalidStartup,
    NoFrames,
    StreamOutOfBounds(usize),
    TooFewStreams(usize),
}

impl fmt::Display for RecError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::BadLength => f.write_str("recording length mismatch"),
            Self::BadChecksum => f.write_str("recording checksum mismatch"),
            Self::InvalidStartup => f.write_str("invalid recording start-up data"),
            Self::NoFrames => f.write_str("no recorded frames"),
            Self::TooShort => f.write_str("recording is too short"),
            Self::StreamOutOfBounds(i) => write!(f, "stream {i} runs past the end"),
            Self::TooFewStreams(n) => write!(f, "{n} streams, expected 8"),
        }
    }
}

impl std::error::Error for RecError {}

fn u32_at(b: &[u8], o: usize) -> Option<u32> {
    b.get(o..o + 4)
        .map(|x| u32::from_le_bytes([x[0], x[1], x[2], x[3]]))
}

/// Splits the body into its streams.
pub fn streams(body: &[u8]) -> Result<Vec<&[u8]>, RecError> {
    if body.len() < 12 {
        return Err(RecError::TooShort);
    }
    let payload = &body[8..];
    if payload.len() > crate::MAX_FILE_SIZE || u32_at(body, 4) != Some(payload.len() as u32) {
        return Err(RecError::BadLength);
    }
    if u32_at(body, 0) != Some(crate::save::ue3_crc(payload)) {
        return Err(RecError::BadChecksum);
    }
    split_streams(body)
}

// Replay has already checked the checksum of its immutable body.
pub(crate) fn split_streams(body: &[u8]) -> Result<Vec<&[u8]>, RecError> {
    let mut out = Vec::with_capacity(8);
    let mut o = 8;
    while out.len() < 8 {
        let Some(n) = u32_at(body, o) else { break };
        let n = n as usize;
        let data = body
            .get(o + 4..o + 4 + n)
            .ok_or(RecError::StreamOutOfBounds(out.len()))?;
        out.push(data);
        o += 4 + n;
    }
    if out.len() != 8 {
        return Err(RecError::TooFewStreams(out.len()));
    }
    if o != body.len() {
        return Err(RecError::BadLength);
    }
    Ok(out)
}

/// Length-prefixed ASCII strings of the start-up stream: `[len u32][text][0]`
/// with 3+ printable characters.
fn startup_strings(mut s: &[u8]) -> impl Iterator<Item = &str> {
    std::iter::from_fn(move || {
        while let Some(n) = u32_at(s, 0) {
            if (4..=255).contains(&n)
                && let Some(data) = s.get(4..4 + n as usize)
                && let Some(text) = data.strip_suffix(&[0])
                && text.iter().all(|c| (0x20..=0x7e).contains(c))
                && let Ok(text) = std::str::from_utf8(text)
            {
                s = &s[4 + data.len()..];
                return Some(text);
            }
            s = &s[1..];
        }
        None
    })
}

fn asset_name(s: &str) -> bool {
    (1..=26).contains(&s.len()) && s.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'_')
}

/// Counts frames: `TickCounter` records are found at any offset (online
/// recordings are not 8-byte aligned) and accepted only when the tick grows by one.
pub fn count_frames(fp: &[u8]) -> u32 {
    const MARK: [u8; 4] = [0x04, 0x00, 0xff, 0x00];
    let mut last = 0u32;
    let mut o = 0;
    while o + 8 <= fp.len() {
        if fp[o..o + 4] == MARK && u32_at(fp, o + 4) == Some(last + 1) {
            last += 1;
            o += 8;
        } else {
            o += 1;
        }
    }
    last
}

/// Reads the summary of a decoded recording body.
pub fn parse_recording(body: &[u8]) -> Result<RecInfo, RecError> {
    let st = streams(body)?;
    let mut ri = RecInfo::default();
    // The version is the first field, never an arbitrary string later in the stream.
    if !matches!(u32_at(st[0], 0), Some(4..=32)) {
        return Err(RecError::InvalidStartup);
    }
    for (i, s) in startup_strings(st[0]).enumerate() {
        let l = s.to_ascii_lowercase();
        if i == 0 {
            if u32_at(st[0], 0) != Some(s.len() as u32 + 1)
                || st[0].get(4..4 + s.len()) != Some(s.as_bytes())
                || !s
                    .bytes()
                    .all(|c| c.is_ascii_digit() || matches!(c, b'.' | b'-'))
            {
                return Err(RecError::InvalidStartup);
            }
            ri.version = s.to_string();
        } else if l.starts_with("bgnd_") {
            if ri.arena.is_empty() {
                ri.arena = s[5..].to_string();
            }
        } else if let Some(f) = l.strip_prefix("char_") {
            if !f.ends_with("_scriptassets") && ri.fighters.len() < 2 {
                ri.fighters.push(f.to_string());
            }
        } else if let Some(t) = l.strip_prefix("trait_")
            && !t.ends_with("_scriptassets")
            && ri.variations.len() < 2
        {
            ri.variations.push(t.to_string());
        }
    }
    // Equal names are valid: a mirror match can use the same costume on both sides.
    if ri.version.is_empty()
        || !asset_name(&ri.arena)
        || ri.fighters.len() != 2
        || !ri.fighters.iter().all(|f| asset_name(f))
    {
        return Err(RecError::InvalidStartup);
    }
    ri.frames = count_frames(st[2]);
    if ri.frames == 0 {
        return Err(RecError::NoFrames);
    }
    Ok(ri)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn counts_unaligned_ticks() {
        let mut fp = Vec::new();
        for t in 1..=3u32 {
            fp.extend_from_slice(&[0x04, 0x00, 0xff, 0x00]);
            fp.extend_from_slice(&t.to_le_bytes());
            fp.extend_from_slice(&[0xaa, 0xbb]); // odd-sized record in between
        }
        assert_eq!(count_frames(&fp), 3);
    }

    #[test]
    fn reads_startup_strings() {
        let mut s = Vec::new();
        for t in [
            "0.308-05.126703.1",
            "bgnd_Pit",
            "char_kano_c",
            "trait_kano1",
        ] {
            s.extend_from_slice(&(t.len() as u32 + 1).to_le_bytes());
            s.extend_from_slice(t.as_bytes());
            s.push(0);
        }
        assert_eq!(
            startup_strings(&s).collect::<Vec<_>>(),
            [
                "0.308-05.126703.1",
                "bgnd_Pit",
                "char_kano_c",
                "trait_kano1"
            ]
        );
    }

    /// Real recordings: `MKX_REC_DIR=<folder with RecentRecording copies (.rec)> cargo test`.
    #[test]
    fn real_recordings() {
        let Ok(dir) = std::env::var("MKX_REC_DIR") else {
            return;
        };
        let mut n = 0;
        for e in std::fs::read_dir(dir).unwrap() {
            let p = e.unwrap().path();
            if p.extension().is_none_or(|x| x != "rec") {
                continue;
            }
            let raw = std::fs::read(&p).unwrap();
            let body = crate::decode_save_file(&raw).unwrap();
            let ri = parse_recording(&body).unwrap();
            assert!(ri.version.starts_with("0."), "{p:?}: {ri:?}");
            assert_eq!(ri.fighters.len(), 2, "{p:?}: {ri:?}");
            assert!(!ri.arena.is_empty() && ri.frames > 0, "{p:?}: {ri:?}");
            n += 1;
        }
        assert!(n > 0);
    }
}
