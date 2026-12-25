//! The `.mkxr` file: a match recording of the game plus data about the match.
//!
//! ```text
//! "MKXR"  u16 major  u16 minor  u16 header length (bytes, incl. magic)
//! chunk*: [type: 4 ASCII bytes][len: u32 LE][data][crc32(type ++ data): u32 LE]
//! ```
//!
//! CRC detects corruption of individual chunks. It does not authenticate the
//! writer or cover the file header, chunk lengths, order or presence.
//!
//! * `minor` grows with compatible additions, `major` with incompatible changes;
//!   readers refuse a newer `major` and read every older version.
//! * Chunk types starting with an upper-case letter are critical (a reader that
//!   does not know one must refuse the file), lower-case ones may be skipped.
//! * Chunks of format 1.0: `META` (UTF-8 JSON, [`Meta`]), `GAME` (the save file
//!   of the game, byte for byte), optional binary `mtch` after `META`.

use crate::match_data::MatchData;
use crate::recording::RecInfo;
use serde::{Deserialize, Serialize};
use std::fmt;

pub const MAGIC: &[u8; 4] = b"MKXR";
pub const MAJOR: u16 = 1;
pub const MINOR: u16 = 0;
const HEADER_LEN: u16 = 10;
/// Upper bound for any chunk: a recording is well under 10 MB.
const MAX_CHUNK: usize = 64 << 20;

/// One side of the match.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Player {
    /// Recorded nickname. Offline display uses slot labels even for older files with names.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// Steam ID (64-bit, decimal) for online matches.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub steam_id: Option<String>,
}

/// Data about the match (`META` chunk).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Meta {
    /// Version of this JSON schema.
    pub schema: u32,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub favorite: bool,
    /// Launcher/plugin version that wrote the file.
    pub writer: String,
    /// When the match was saved, Unix seconds (UTC).
    pub saved_unix: i64,
    /// Game save slot it came from (`RecentRecording3`).
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub source: String,
    /// P1 and P2.
    pub players: [Player; 2],
    /// Steam ID of the account the match was recorded on (the local player of an
    /// online match); absent in files from older versions.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub recorder: Option<String>,
    /// Summary read from the recording.
    pub info: RecInfo,
}

pub const META_SCHEMA: u32 = 1;

/// Recoverable archive fields, excluding game data.
#[derive(Debug)]
pub struct IndexData {
    pub game_len: u32,
    pub meta: Meta,
    pub match_data: Option<MatchData>,
}

/// A whole `.mkxr` file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Mkxr {
    pub meta: Meta,
    pub match_data: Option<MatchData>,
    /// The save file written by the game, unchanged.
    pub game: Vec<u8>,
}

/// Why a file is not a readable `.mkxr`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MkxrError {
    NotMkxr,
    /// Written by a newer, incompatible format version.
    NewerFormat(u16, u16),
    /// A critical chunk this version does not understand.
    UnknownCritical(String),
    Truncated,
    BadCrc(String),
    TooLarge,
    DuplicateChunk(&'static str),
    MissingChunk(&'static str),
    BadMeta(String),
    BadMatch,
}

impl fmt::Display for MkxrError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NotMkxr => f.write_str("not an .mkxr file"),
            Self::NewerFormat(a, b) => write!(f, "file format {a}.{b} needs a newer MKX Hub"),
            Self::UnknownCritical(t) => write!(f, "chunk {t} needs a newer MKX Hub"),
            Self::Truncated => f.write_str("file is truncated"),
            Self::BadCrc(t) => write!(f, "chunk {t} is damaged"),
            Self::TooLarge => f.write_str("chunk is too large"),
            Self::DuplicateChunk(t) => write!(f, "duplicate {t} chunk"),
            Self::MissingChunk(t) => write!(f, "chunk {t} is missing"),
            Self::BadMatch => write!(f, "invalid mtch block"),
            Self::BadMeta(e) => write!(f, "match data is damaged: {e}"),
        }
    }
}

impl std::error::Error for MkxrError {}

const fn crc32_table() -> [u32; 256] {
    let mut t = [0u32; 256];
    let mut i = 0;
    while i < 256 {
        let mut c = i as u32;
        let mut k = 0;
        while k < 8 {
            c = if c & 1 != 0 {
                0xedb8_8320 ^ (c >> 1)
            } else {
                c >> 1
            };
            k += 1;
        }
        t[i] = c;
        i += 1;
    }
    t
}

static CRC32: [u32; 256] = crc32_table();

/// CRC-32 (IEEE, as in PNG/zip) over several slices.
fn crc32(parts: &[&[u8]]) -> u32 {
    let mut c = 0xffff_ffffu32;
    for p in parts {
        for &b in *p {
            c = CRC32[((c ^ u32::from(b)) & 0xff) as usize] ^ (c >> 8);
        }
    }
    !c
}

pub(crate) fn push_chunk(out: &mut Vec<u8>, kind: &[u8; 4], data: &[u8]) {
    out.extend_from_slice(kind);
    out.extend_from_slice(&(data.len() as u32).to_le_bytes());
    out.extend_from_slice(data);
    out.extend_from_slice(&crc32(&[kind, data]).to_le_bytes());
}

impl Mkxr {
    /// Serializes the file (always in the current format version).
    pub fn to_bytes(&self) -> Vec<u8> {
        let meta = serde_json::to_vec(&self.meta).unwrap_or_default();
        let mut out = Vec::with_capacity(self.game.len() + meta.len() + 64);
        out.extend_from_slice(MAGIC);
        out.extend_from_slice(&MAJOR.to_le_bytes());
        out.extend_from_slice(&MINOR.to_le_bytes());
        out.extend_from_slice(&HEADER_LEN.to_le_bytes());
        push_chunk(&mut out, b"META", &meta);
        if let Some(data) = &self.match_data {
            push_chunk(&mut out, b"mtch", data.bytes());
        }
        push_chunk(&mut out, b"GAME", &self.game);
        out
    }

    /// Reads only the match data (`META`, the first chunk) from the start of a file —
    /// cheap for listing an archive; the recording itself is not read or checked.
    pub fn read_meta(r: &mut impl std::io::Read) -> Result<Meta, MkxrError> {
        let mut head = [0u8; HEADER_LEN as usize];
        r.read_exact(&mut head).map_err(|_| MkxrError::Truncated)?;
        if &head[..4] != MAGIC {
            return Err(MkxrError::NotMkxr);
        }
        let major = u16::from_le_bytes([head[4], head[5]]);
        if major > MAJOR {
            return Err(MkxrError::NewerFormat(
                major,
                u16::from_le_bytes([head[6], head[7]]),
            ));
        }
        let extra = usize::from(u16::from_le_bytes([head[8], head[9]]))
            .checked_sub(head.len())
            .ok_or(MkxrError::Truncated)?;
        let mut skip = vec![0u8; extra];
        r.read_exact(&mut skip).map_err(|_| MkxrError::Truncated)?;
        let mut ch = [0u8; 8];
        r.read_exact(&mut ch).map_err(|_| MkxrError::Truncated)?;
        if &ch[..4] != b"META" {
            return Err(MkxrError::MissingChunk("META"));
        }
        let len = u32::from_le_bytes([ch[4], ch[5], ch[6], ch[7]]) as usize;
        if len > MAX_CHUNK {
            return Err(MkxrError::TooLarge);
        }
        let mut data = vec![0u8; len + 4];
        r.read_exact(&mut data).map_err(|_| MkxrError::Truncated)?;
        let (data, crc) = data.split_at(len);
        if u32::from_le_bytes([crc[0], crc[1], crc[2], crc[3]]) != crc32(&[b"META", data]) {
            return Err(MkxrError::BadCrc("META".into()));
        }
        serde_json::from_slice(data).map_err(|e| MkxrError::BadMeta(e.to_string()))
    }

    /// Read the metadata and the optional adjacent match block without reading GAME.
    pub fn read_summary(
        r: &mut impl std::io::Read,
    ) -> Result<(Meta, Option<MatchData>), MkxrError> {
        let meta = Self::read_meta(r)?;
        let mut h = [0; 8];
        r.read_exact(&mut h).map_err(|_| MkxrError::Truncated)?;
        if &h[..4] != b"mtch" {
            return Ok((meta, None));
        }
        let len = u32::from_le_bytes([h[4], h[5], h[6], h[7]]) as usize;
        if len > MAX_CHUNK {
            return Err(MkxrError::TooLarge);
        }
        if len == 0 {
            return Err(MkxrError::BadMatch);
        }
        let mut revision = [0];
        r.read_exact(&mut revision)
            .map_err(|_| MkxrError::Truncated)?;
        if revision[0] == 1 && len > crate::match_data::MAX_V1_LEN {
            return Err(MkxrError::BadMatch);
        }
        let mut buf = vec![0; len + 4];
        buf[0] = revision[0];
        r.read_exact(&mut buf[1..])
            .map_err(|_| MkxrError::Truncated)?;
        let (data, crc) = buf.split_at(len);
        if crc32(&[b"mtch", data]).to_le_bytes() != crc {
            return Err(MkxrError::BadCrc("mtch".into()));
        }
        Ok((meta, Some(MatchData::parse(data)?)))
    }

    /// Index metadata without loading GAME. Playback still requires full validation.
    pub fn read_index(
        r: &mut (impl std::io::Read + std::io::Seek),
        size: u64,
    ) -> Result<IndexData, MkxrError> {
        use std::io::SeekFrom;
        if size > crate::MAX_FILE_SIZE as u64 {
            return Err(MkxrError::TooLarge);
        }
        let (meta, match_data) = Self::read_summary(r)?;
        let mut offset = r.stream_position().map_err(|_| MkxrError::Truncated)?;
        if match_data.is_none() {
            // read_summary consumed the next chunk header while looking for mtch.
            offset = offset.checked_sub(8).ok_or(MkxrError::Truncated)?;
        }
        let mut game_len = None;
        while offset < size {
            r.seek(SeekFrom::Start(offset))
                .map_err(|_| MkxrError::Truncated)?;
            let mut h = [0; 8];
            r.read_exact(&mut h).map_err(|_| MkxrError::Truncated)?;
            let len = u32::from_le_bytes([h[4], h[5], h[6], h[7]]);
            offset += 12 + u64::from(len);
            if offset > size {
                return Err(MkxrError::Truncated);
            }
            match &h[..4] {
                b"META" => return Err(MkxrError::DuplicateChunk("META")),
                b"mtch" => return Err(MkxrError::BadMatch),
                b"GAME" if game_len.is_some() => return Err(MkxrError::DuplicateChunk("GAME")),
                b"GAME" => game_len = Some(len),
                k if k[0].is_ascii_uppercase() => {
                    return Err(MkxrError::UnknownCritical(
                        String::from_utf8_lossy(k).into_owned(),
                    ));
                }
                _ => {}
            }
        }
        Ok(IndexData {
            game_len: game_len.ok_or(MkxrError::MissingChunk("GAME"))?,
            meta,
            match_data,
        })
    }

    /// Parses and fully checks a file. Never panics on malformed input.
    pub fn from_bytes(b: &[u8]) -> Result<Self, MkxrError> {
        let u16_at = |o: usize| b.get(o..o + 2).map(|x| u16::from_le_bytes([x[0], x[1]]));
        if b.get(..4) != Some(MAGIC) {
            return Err(MkxrError::NotMkxr);
        }
        let (major, minor) = (
            u16_at(4).ok_or(MkxrError::Truncated)?,
            u16_at(6).ok_or(MkxrError::Truncated)?,
        );
        if major > MAJOR {
            return Err(MkxrError::NewerFormat(major, minor));
        }
        let mut o = usize::from(u16_at(8).ok_or(MkxrError::Truncated)?);
        if o < usize::from(HEADER_LEN) || o > b.len() {
            return Err(MkxrError::Truncated);
        }
        let mut after_meta = false;
        let mut match_data = None;
        let (mut meta, mut game) = (None, None);
        while o < b.len() {
            let head = b.get(o..o + 8).ok_or(MkxrError::Truncated)?;
            let kind: [u8; 4] = [head[0], head[1], head[2], head[3]];
            let name = String::from_utf8_lossy(&kind).into_owned();
            let len = u32::from_le_bytes([head[4], head[5], head[6], head[7]]) as usize;
            if len > MAX_CHUNK {
                return Err(MkxrError::TooLarge);
            }
            let data = b.get(o + 8..o + 8 + len).ok_or(MkxrError::Truncated)?;
            let crc = b
                .get(o + 8 + len..o + 12 + len)
                .ok_or(MkxrError::Truncated)?;
            if u32::from_le_bytes([crc[0], crc[1], crc[2], crc[3]]) != crc32(&[&kind, data]) {
                return Err(MkxrError::BadCrc(name));
            }
            if meta.is_none() && &kind != b"META" {
                return Err(MkxrError::MissingChunk("META"));
            }
            match &kind {
                b"META" if meta.is_some() => return Err(MkxrError::DuplicateChunk("META")),
                b"GAME" if game.is_some() => return Err(MkxrError::DuplicateChunk("GAME")),
                b"META" => {
                    meta = Some(
                        serde_json::from_slice::<Meta>(data)
                            .map_err(|e| MkxrError::BadMeta(e.to_string()))?,
                    )
                }
                b"mtch" => {
                    if !after_meta {
                        return Err(MkxrError::BadMatch);
                    }
                    match_data = Some(MatchData::parse(data)?);
                }
                b"GAME" => game = Some(data.to_vec()),
                k if k[0].is_ascii_uppercase() => return Err(MkxrError::UnknownCritical(name)),
                _ => {} // optional chunk from a newer version
            }
            after_meta = &kind == b"META";
            o += 12 + len;
        }
        Ok(Self {
            match_data,
            meta: meta.ok_or(MkxrError::MissingChunk("META"))?,
            game: game.ok_or(MkxrError::MissingChunk("GAME"))?,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> Mkxr {
        Mkxr {
            meta: Meta {
                schema: META_SCHEMA,
                favorite: false,
                writer: "0.1.0".into(),
                saved_unix: 1_765_300_000,
                source: "RecentRecording3".into(),
                players: [
                    Player {
                        name: Some("Frost".into()),
                        steam_id: Some("76561198000000001".into()),
                    },
                    Player {
                        name: Some("\u{1cbc}".into()),
                        steam_id: Some("76561198000000002".into()),
                    },
                ],
                recorder: Some("76561198000000001".into()),
                info: RecInfo {
                    version: "0.308-05.126703.1".into(),
                    arena: "Pit".into(),
                    fighters: vec!["kano_c".into(), "cagejr_o".into()],
                    variations: vec!["kano1".into(), "cagejr3".into()],
                    frames: 9420,
                },
            },
            match_data: None,
            game: b"SAVEcrc32 pretend body".to_vec(),
        }
    }

    #[test]
    fn match_summary_and_full_reader_agree() {
        let mut m = sample();
        assert_eq!(Mkxr::read_summary(&mut &m.to_bytes()[..]).unwrap().1, None);
        let mut rounds = crate::match_data::LiveRounds::default();
        rounds.observe(1, 2, [0, 1], false);
        rounds.observe(2, 2, [0, 2], true);
        m.match_data = rounds.finish(Some(true), Some("GM_PRIVATE_MATCH_ON_1V1"));
        let mut b = m.to_bytes();
        assert_eq!(Mkxr::read_summary(&mut &b[..]).unwrap().1, m.match_data);
        assert_eq!(Mkxr::from_bytes(&b).unwrap(), m);
        push_chunk(&mut b, b"mtch", &[2]);
        assert_eq!(Mkxr::from_bytes(&b), Err(MkxrError::BadMatch));
        let i = b.windows(4).position(|k| k == b"mtch").unwrap();
        b[i + 8] ^= 1;
        assert!(matches!(
            Mkxr::read_summary(&mut &b[..]),
            Err(MkxrError::BadCrc(_))
        ));
    }

    #[test]
    fn index_and_full_reader_reject_nonadjacent_match_data() {
        let mut file = include_bytes!("../testdata/v1.0-result.mkxr").to_vec();
        let start = file.windows(4).position(|k| k == b"mtch").unwrap();
        let mut extra = Vec::new();
        push_chunk(&mut extra, b"more", b"unknown");
        file.splice(start..start, extra);
        assert_eq!(Mkxr::from_bytes(&file), Err(MkxrError::BadMatch));
        assert!(matches!(
            Mkxr::read_index(&mut std::io::Cursor::new(&file), file.len() as u64),
            Err(MkxrError::BadMatch)
        ));
    }

    #[test]
    fn summary_rejects_bad_revision_one_length_before_allocating_payload() {
        let file = include_bytes!("../testdata/v1.0-result.mkxr");
        let start = file.windows(4).position(|k| k == b"mtch").unwrap();
        let mut prefix = file[..start + 9].to_vec();
        prefix[start + 4..start + 8].copy_from_slice(&554u32.to_le_bytes());
        assert_eq!(
            Mkxr::read_summary(&mut prefix.as_slice()),
            Err(MkxrError::BadMatch)
        );
    }

    #[test]
    fn reads_fixed_v1_containers() {
        // Independent, synthetic container fixtures. GAME is opaque here.
        for (file, expected) in [
            (
                include_bytes!("../testdata/v1.0-basic.mkxr").as_slice(),
                None,
            ),
            (
                include_bytes!("../testdata/v1.0-result.mkxr").as_slice(),
                Some((2, [1, 2])),
            ),
        ] {
            let full = Mkxr::from_bytes(file).unwrap();
            let mut reader = file;
            let (meta, data) = Mkxr::read_summary(&mut reader).unwrap();
            assert_eq!(meta.saved_unix, 42);
            assert_eq!(meta, full.meta);
            assert_eq!(data, full.match_data);
            assert_eq!(data.as_ref().and_then(MatchData::result), expected);
            assert_eq!(full.game, b"synthetic");
            assert!(reader.len() >= full.game.len() + 4);
            for end in 0..file.len() {
                assert!(Mkxr::from_bytes(&file[..end]).is_err());
            }
        }
    }

    #[test]
    fn short_header_is_invalid_for_both_readers() {
        for size in 0..HEADER_LEN {
            let mut file = sample().to_bytes();
            file[8..10].copy_from_slice(&size.to_le_bytes());
            assert_eq!(
                Mkxr::read_summary(&mut &file[..]),
                Err(MkxrError::Truncated)
            );
            assert_eq!(Mkxr::from_bytes(&file), Err(MkxrError::Truncated));
        }
    }

    #[test]
    fn skips_extended_header_in_both_readers() {
        let original = sample();
        let mut file = original.to_bytes();
        file[6..8].copy_from_slice(&1u16.to_le_bytes());
        file[8..10].copy_from_slice(&(HEADER_LEN + 2).to_le_bytes());
        file.splice(10..10, [5, 6]);
        assert_eq!(Mkxr::read_summary(&mut &file[..]).unwrap().0, original.meta);
        assert_eq!(Mkxr::from_bytes(&file).unwrap(), original);
    }

    #[test]
    fn rejects_ambiguous_chunks() {
        for tag in [b"META", b"GAME"] {
            let mut file = sample().to_bytes();
            push_chunk(&mut file, tag, b"second");
            assert!(matches!(
                Mkxr::from_bytes(&file),
                Err(MkxrError::DuplicateChunk(_))
            ));
        }
    }

    #[test]
    fn round_trip() {
        let m = sample();
        assert_eq!(Mkxr::from_bytes(&m.to_bytes()).unwrap(), m);
    }

    #[test]
    fn skips_unknown_optional_chunk_and_refuses_critical() {
        let m = sample();
        let mut b = m.to_bytes();
        push_chunk(&mut b, b"thmb", b"preview");
        assert_eq!(Mkxr::from_bytes(&b).unwrap(), m);
        let mut b = m.to_bytes();
        push_chunk(&mut b, b"MARK", b"x");
        assert_eq!(
            Mkxr::from_bytes(&b),
            Err(MkxrError::UnknownCritical("MARK".into()))
        );
    }

    #[test]
    fn checks_edits_to_every_chunk_payload_and_crc() {
        let original = include_bytes!("../testdata/v1.0-result.mkxr");
        let mut bytes = original.to_vec();
        let mut offset = usize::from(HEADER_LEN);
        for kind in ["META", "mtch", "GAME"] {
            assert_eq!(&bytes[offset..offset + 4], kind.as_bytes());
            let start = offset + 8;
            let len = u32::from_le_bytes(bytes[offset + 4..start].try_into().unwrap()) as usize;
            offset = start + len + 4;
            for at in start..offset {
                bytes[at] ^= 1;
                assert_eq!(
                    Mkxr::from_bytes(&bytes),
                    Err(MkxrError::BadCrc(kind.into())),
                    "{kind} byte {at}"
                );
                // The fast archive reader skips GAME payloads by design.
                if kind != "GAME" {
                    assert!(
                        Mkxr::read_index(&mut std::io::Cursor::new(&bytes), bytes.len() as u64)
                            .is_err(),
                        "{kind} byte {at}"
                    );
                }
                bytes[at] ^= 1;
            }
        }
        assert_eq!(offset, bytes.len());
    }

    #[test]
    fn refuses_newer_major_and_damage() {
        let mut b = sample().to_bytes();
        b[4] = 2;
        assert_eq!(Mkxr::from_bytes(&b), Err(MkxrError::NewerFormat(2, 0)));
        let mut b = sample().to_bytes();
        let last = b.len() - 6;
        b[last] ^= 0xff;
        assert!(matches!(Mkxr::from_bytes(&b), Err(MkxrError::BadCrc(_))));
        let b = sample().to_bytes();
        for cut in [0, 3, 9, 20, b.len() - 1] {
            assert!(Mkxr::from_bytes(&b[..cut]).is_err());
        }
        assert_eq!(Mkxr::from_bytes(b"nope"), Err(MkxrError::NotMkxr));
    }

    #[test]
    fn reads_meta_only() {
        let m = sample();
        let b = m.to_bytes();
        assert_eq!(Mkxr::read_meta(&mut &b[..]).unwrap(), m.meta);
        assert!(Mkxr::read_meta(&mut &b[..15]).is_err());
    }

    #[test]
    fn crc32_matches_standard() {
        assert_eq!(crc32(&[b"123456789"]), 0xcbf4_3926);
    }
}
