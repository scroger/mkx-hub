//! The game's save-file container (`SAVEcrc32`), shared by recordings and profiles.
//!
//! Layout: 9-byte magic, `u32` UE3 CRC of the decoded body, then the body
//! obfuscated with the game's `CDataMarshall` scheme.

use std::fmt;

const MAGICS: [&[u8]; 2] = [b"SAVEcrc32", b"QLOCcrc32"];
/// Size of the file header before the body.
pub const HEADER_LEN: usize = 13;

/// Why a save file could not be decoded.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SaveError {
    /// No `SAVEcrc32` header: not a game save file.
    NotASave,
    /// The CRC does not match: truncated or damaged file.
    BadCrc,
}

impl fmt::Display for SaveError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::NotASave => "not an MKX save file",
            Self::BadCrc => "checksum mismatch (truncated or damaged file)",
        })
    }
}

impl std::error::Error for SaveError {}

const FNV_INIT: u32 = 0x811c_9dc5;
const FNV_PRIME: u32 = 0x0100_0193;

fn fnv1a(b: &[u8]) -> u32 {
    b.iter()
        .fold(FNV_INIT, |h, &c| (h ^ u32::from(c)).wrapping_mul(FNV_PRIME))
}

const fn ue3_table() -> [u32; 256] {
    let mut t = [0u32; 256];
    let mut i = 0;
    while i < 256 {
        let mut c = (i as u32) << 24;
        let mut k = 0;
        while k < 8 {
            c = if c & 0x8000_0000 != 0 {
                (c << 1) ^ 0x04c1_1db7
            } else {
                c << 1
            };
            k += 1;
        }
        t[i] = c;
        i += 1;
    }
    t
}

static UE3_TABLE: [u32; 256] = ue3_table();

/// `appMemCrc` of Unreal Engine 3: MSB-first, polynomial 0x04C11DB7, inverted.
pub fn ue3_crc(b: &[u8]) -> u32 {
    !b.iter().fold(0xffff_ffffu32, |crc, &c| {
        (crc << 8) ^ UE3_TABLE[usize::from((crc >> 24) as u8 ^ c)]
    })
}

/// Undoes the game's `CDataMarshall` obfuscation.
pub fn marshall_decode(data: &[u8]) -> Vec<u8> {
    let mut key = [0u8; 16];
    let mut prev: u8 = 0x5d;
    for (i, k) in key.iter_mut().enumerate() {
        let i8 = i as u8;
        prev = (i8.wrapping_add(1))
            .wrapping_mul((prev << 2) ^ prev)
            .wrapping_add(i8);
        *k = prev;
    }
    let mut buf = data.to_vec();
    let mut chunk_hash: u32 = 0;
    let mut off = 0;
    while off < buf.len() {
        let n = (buf.len() - off).min(4);
        let kh = fnv1a(&key);
        let t = fnv1a(&chunk_hash.to_le_bytes()) as u8;
        let ch = fnv1a(&buf[off..off + n]); // hash of the cipher bytes
        for j in 0..n {
            buf[off + j] ^= (kh >> (8 * (j & 3))) as u8 ^ t;
        }
        chunk_hash = chunk_hash.wrapping_add(fnv1a(&buf[off..off + n]));
        for (i, k) in key.iter_mut().enumerate() {
            *k ^= (ch >> (8 * (i & 3))) as u8;
        }
        off += 4;
    }
    buf
}

/// Returns the plain body of a game save file (the CRC is checked).
pub fn decode_save_file(raw: &[u8]) -> Result<Vec<u8>, SaveError> {
    if raw.len() < HEADER_LEN || !MAGICS.iter().any(|m| raw.starts_with(m)) {
        return Err(SaveError::NotASave);
    }
    let body = marshall_decode(&raw[HEADER_LEN..]);
    let want = u32::from_le_bytes([raw[9], raw[10], raw[11], raw[12]]);
    if ue3_crc(&body) != want {
        return Err(SaveError::BadCrc);
    }
    Ok(body)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ue3_crc_of_empty_and_known() {
        assert_eq!(ue3_crc(b""), 0);
        // MSB-first CRC-32 (CRC-32/BZIP2) of "123456789" is 0xFC891918.
        assert_eq!(ue3_crc(b"123456789"), 0xfc89_1918);
    }

    #[test]
    fn rejects_non_save() {
        assert_eq!(decode_save_file(b"hello"), Err(SaveError::NotASave));
        let mut bad = b"SAVEcrc32\0\0\0\0".to_vec();
        bad.extend_from_slice(&[1, 2, 3, 4]);
        assert_eq!(decode_save_file(&bad), Err(SaveError::BadCrc));
    }
}
