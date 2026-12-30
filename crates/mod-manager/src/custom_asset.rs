//! Structural compatibility check only. No package code or compressed resource
//! data is executed, decompressed, repaired, or patched here.
use super::{MAX_FILE, files};
use std::io::{self, BufReader, Read, Seek, SeekFrom};
use std::path::Path;

const MAGIC: u32 = 0x9e2a83c1;
const PREFIX: usize = 165;
const LIMIT: u64 = 512 << 20;
const HEADER: &str = "asset-header";
const LAYOUT: &str = "asset-layout";
const UI: &str = "Asset/UI_I_PERMANENTUI_SCRIPTASSETS.xxx";
#[derive(Debug)]
struct Reason(&'static str);

impl std::fmt::Display for Reason {
    fn fmt(&self, out: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        out.write_str(self.0)
    }
}
impl std::error::Error for Reason {}

pub(super) fn reject(why: &'static str) -> io::Error {
    io::Error::new(io::ErrorKind::Unsupported, Reason(why))
}

pub(super) fn variants() -> io::Error {
    reject("custom-variants")
}

/// A stable, localizable reason. Other errors retain their ordinary I/O kinds.
pub fn asset_error(e: &io::Error) -> Option<&'static str> {
    e.get_ref()?.downcast_ref::<Reason>().map(|r| r.0)
}

fn u32_at(b: &[u8], i: usize) -> u32 {
    u32::from_le_bytes(b[i..i + 4].try_into().unwrap())
}
fn u64_at(b: &[u8], i: usize) -> u64 {
    u64::from_le_bytes(b[i..i + 8].try_into().unwrap())
}

// Only PC MKX package layouts are accepted. Offsets below are
// fixed by the file version and the literal five-byte package folder.
fn prefix(b: &[u8]) -> io::Result<()> {
    if b.len() < PREFIX
        || u32_at(b, 0) != MAGIC
        || u32_at(b, 4) != (677 | (157 << 16))
        || &b[12..16] != b"MK10"
        || u32_at(b, 16) != 80
        || u32_at(b, 20) != 102
        || u32_at(b, 40) != 5
        || &b[44..49] != b"None\0"
    {
        return Err(reject(HEADER));
    }
    match (u32_at(b, 157), u32_at(b, 161)) {
        (2, 1..=2048) => (),
        (0, 0) if u32_at(b, 49) == 0x80008 => (),
        _ => return Err(reject(HEADER)),
    }
    let h = u64::from(u32_at(b, 8));
    for i in [53, 65, 77] {
        let n = u32_at(b, i);
        let at = u64_at(b, i + 4);
        if !(1..=1_000_000).contains(&n) || at < PREFIX as u64 || at >= h || h > LIMIT {
            return Err(reject(HEADER));
        }
    }
    Ok(())
}

pub(super) fn review(b: &[u8], target: &str, size: u64) -> io::Result<()> {
    prefix(b)?;
    let raw = u32_at(b, 157) == 0;
    if raw && (u64::from(u32_at(b, 8)) >= size || size > LIMIT) {
        return Err(reject(HEADER));
    }
    if target.starts_with("Asset/SND_MUS_") {
        let (_, expected, _) = crate::stock::lookup(target).ok_or_else(|| reject(LAYOUT))?;
        if !raw || size != expected {
            return Err(reject(LAYOUT));
        }
    } else if raw && target != UI {
        return Err(reject(LAYOUT));
    }
    Ok(())
}

pub(super) fn verify_variant(b: &[u8], target: &str, sha: &str) -> io::Result<()> {
    if crate::catalog::original(target).is_some_and(|f| f.2 == sha) {
        return Err(reject("asset-original"));
    }
    if target == UI && u32_at(b, 157) == 0 && !super::hash(sha) {
        return Err(reject(LAYOUT));
    }
    Ok(())
}

#[derive(PartialEq, Eq)]
pub(super) struct Layout {
    prefix: [u8; PREFIX],
    logical: u64,
}

pub(super) fn layout(path: &Path) -> io::Result<Layout> {
    let file = files::read(path)?;
    let len = file.metadata()?.len();
    if !(PREFIX as u64..=MAX_FILE).contains(&len) {
        return Err(reject(HEADER));
    }
    let mut input = BufReader::new(file);
    let mut header = [0; PREFIX];
    input.read_exact(&mut header)?;
    prefix(&header)?;
    let count = u32_at(&header, 161) as usize;
    if count == 0 {
        if len <= u64::from(u32_at(&header, 8)) || len > LIMIT {
            return Err(reject(HEADER));
        }
        return Ok(Layout {
            prefix: header,
            logical: len,
        });
    }
    let mut table = vec![0; count * 24];
    input.read_exact(&mut table).map_err(|_| reject(HEADER))?;
    let mut logical = u64_at(&header, 57);
    let mut previous = (PREFIX + table.len()) as u64;
    let mut blocks = 0;
    for chunk in table.as_chunks::<24>().0 {
        let unpacked = u64::from(u32_at(chunk, 8));
        let offset = u64_at(chunk, 12);
        let packed = u64::from(u32_at(chunk, 20));
        if u64_at(chunk, 0) != logical
            || unpacked == 0
            || logical + unpacked > LIMIT
            || offset < previous
            || offset > len
            || packed < 48
            || packed > len - offset
        {
            return Err(reject(HEADER));
        }
        input.seek(SeekFrom::Start(offset))?;
        let mut info = [0; 32];
        input.read_exact(&mut info)?;
        let block = u64_at(&info, 8);
        if u64_at(&info, 0) != u64::from(MAGIC) || block != 131072 || u64_at(&info, 24) != unpacked
        {
            return Err(reject(HEADER));
        }
        let n = unpacked.div_ceil(block);
        let overhead = 32 + 16 * n;
        blocks += n;
        if blocks > 8192 || overhead >= packed || u64_at(&info, 16) != packed - overhead {
            return Err(reject(HEADER));
        }
        let mut stored = packed - overhead;
        let mut left = unpacked;
        for _ in 0..n {
            let mut size = [0; 16];
            input.read_exact(&mut size)?;
            let bytes = u64_at(&size, 0);
            let out = u64_at(&size, 8);
            if bytes == 0 || bytes > stored || out != left.min(block) {
                return Err(reject(HEADER));
            }
            left -= out;
            stored -= bytes;
        }
        if stored != 0 || left != 0 {
            return Err(reject(HEADER));
        }
        previous = offset + packed;
        logical += unpacked;
    }
    if logical < u64::from(u32_at(&header, 8)) {
        return Err(reject(HEADER));
    }
    Ok(Layout {
        prefix: header,
        logical,
    })
}

/// Require the same package identity and logical layout, while permitting
/// recompression to change physical chunk sizes and offsets.
pub fn check_asset(original: &Path, candidate: &Path) -> io::Result<()> {
    compatible(original, candidate)
}

pub(super) fn compatible(original: &Path, candidate: &Path) -> io::Result<()> {
    let old = layout(original)?;
    let new = layout(candidate)?;
    if old == new {
        return Ok(());
    }
    if u32_at(&old.prefix, 157) == 2
        && u32_at(&new.prefix, 157) == 0
        && old.prefix[133..149] == new.prefix[133..149]
        && let Some((_, size, original_hash)) = crate::stock::lookup(UI)
        && files::measure(&mut files::read(original)?, MAX_FILE, &mut io::sink())?
            == (size, original_hash.to_owned())
    {
        return Ok(());
    }
    Err(reject(LAYOUT))
}
