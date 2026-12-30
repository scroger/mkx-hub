//! Read-only diagnostics from locally cached, plaintext Steam depot manifests.
//! Entries do not grant permission to access or modify any game file.
use crate::{
    files::{self, invalid},
    source,
};
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeMap,
    io::{self, ErrorKind, Read},
    path::Path,
    time::{Duration, Instant},
};

const MAX_ACF: u64 = 128 << 10;
const MAX_MANIFEST: u64 = 8 << 20;
const MAX_INPUT: u64 = 32 << 20;
const MAX_DEPOTS: usize = 128;
const MAX_FILES: usize = 32_768;
const TIMEOUT: Duration = Duration::from_secs(5);

// This build overlays older depots. Their copies often differ even when
// lengths match. Without the final manifest they are not a usable baseline.
const BUILD: u64 = 5_780_873;
const FINAL_DEPOT: u32 = 307_784;
const FINAL_ID: u64 = 3_401_281_719_433_326_658;
const FINAL_SHA256: &str = "44ea7a51b5e045c1acf122e70d76a897949122c9226aa70cb4e8beb8ade93809";

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Entry {
    /// Validated relative ASCII name with forward slashes.
    pub path: String,
    pub size: u64,
    /// Steam uses a zero placeholder for some zero-length files.
    pub sha1: [u8; 20],
}

#[derive(Debug, Default)]
pub struct Index {
    /// Number listed by Steam, even if a manifest is absent or unreadable.
    pub depots: usize,
    /// Complete, readable manifests with matching IDs and payload checksums.
    pub cached: usize,
    pub build: u64,
    entries: BTreeMap<String, Slot>,
}

#[derive(Debug)]
struct Slot {
    priority: u64,
    // A tie with different contents stays ambiguous until superseded.
    entry: Option<Entry>,
}

impl Index {
    pub fn lookup(&self, path: &str) -> Option<&Entry> {
        if path.len() > 512 {
            return None;
        }
        self.entries
            .get(&path.replace('\\', "/").to_ascii_lowercase())?
            .entry
            .as_ref()
    }

    pub fn iter(&self) -> impl Iterator<Item = &Entry> {
        self.entries.values().filter_map(|s| s.entry.as_ref())
    }

    fn insert(&mut self, priority: u64, entry: Entry) {
        let slot = self
            .entries
            .entry(entry.path.to_ascii_lowercase())
            .or_insert(Slot {
                priority: 0,
                entry: None,
            });
        if priority > slot.priority {
            slot.priority = priority;
            slot.entry = Some(entry);
        } else if priority == slot.priority
            && let Some(old) = &slot.entry
            && (old.size != entry.size || old.sha1 != entry.sha1)
        {
            slot.entry = None;
        }
    }

    #[cfg(test)]
    pub(crate) fn fixture(entry: Entry) -> Self {
        let mut index = Self {
            depots: 1,
            cached: 1,
            build: BUILD,
            ..Self::default()
        };
        index.insert(1, entry);
        index
    }
}

#[derive(Clone, Copy, Debug)]
struct Depot {
    id: u32,
    manifest: u64,
    size: Option<u64>,
}

fn read(path: &Path, limit: u64) -> io::Result<Vec<u8>> {
    let mut file = files::read(path)?;
    let len = file.metadata()?.len();
    if len == 0 || len > limit {
        return Err(invalid());
    }
    let mut bytes = vec![0; len as usize];
    file.read_exact(&mut bytes)?;
    if file.read(&mut [0])? != 0 {
        return Err(invalid());
    }
    Ok(bytes)
}

/// Read only the ACF next to this installation and exact cache files in
/// the Steam client or the game's library. No directory scans or downloads.
/// A bad ACF fails the request. Individual bad depots count as unavailable.
/// A missing final manifest on build 5780873 leaves only coverage counters.
/// The deadline is cooperative and cannot interrupt a blocking OS read.
pub fn load(game: &Path, steam_root: Option<&Path>) -> io::Result<Index> {
    let start = Instant::now();
    let common = game.parent().ok_or_else(invalid)?;
    let apps = common.parent().ok_or_else(invalid)?;
    let library = apps.parent().ok_or_else(invalid)?;
    if !common
        .file_name()
        .is_some_and(|s| s.eq_ignore_ascii_case("common"))
        || !apps
            .file_name()
            .is_some_and(|s| s.eq_ignore_ascii_case("steamapps"))
        || !files::directory(game, false)?
    {
        return Err(invalid());
    }
    let acf = read(&apps.join("appmanifest_307780.acf"), MAX_ACF)?;
    let (build, depots) = installed(&acf, game)?;
    let mut index = Index {
        build,
        depots: depots.len(),
        ..Index::default()
    };
    let mut remaining = MAX_INPUT;
    let mut files_left = MAX_FILES;
    let mut have_final = false;
    for depot in depots {
        let name = format!("{}_{}.manifest", depot.id, depot.manifest);
        let required = build == BUILD && depot.id == FINAL_DEPOT;
        for root in steam_root
            .filter(|&p| p != library)
            .into_iter()
            .chain([library])
        {
            if start.elapsed() >= TIMEOUT {
                return Err(ErrorKind::TimedOut.into());
            }
            let Ok(bytes) = read(
                &root.join("depotcache").join(&name),
                MAX_MANIFEST.min(remaining),
            ) else {
                continue;
            };
            remaining -= bytes.len() as u64;
            if required
                && (depot.manifest != FINAL_ID
                    || files::digest(&Sha256::digest(&bytes)) != FINAL_SHA256)
            {
                continue;
            }
            let Ok((created, entries)) = manifest(&bytes, depot) else {
                continue;
            };
            files_left = files_left.checked_sub(entries.len()).ok_or_else(invalid)?;
            let priority = if required {
                u64::MAX
            } else {
                u64::from(created)
            };
            for entry in entries {
                index.insert(priority, entry);
            }
            have_final |= required;
            index.cached += 1;
            break;
        }
    }
    if start.elapsed() >= TIMEOUT {
        return Err(ErrorKind::TimedOut.into());
    }
    if build == BUILD && !have_final {
        index.entries.clear();
    }
    Ok(index)
}

// Only quoted Steam KeyValues. Do not interpret directives or paths from
// the file. The physical library and game directory come from the caller.
#[derive(Default)]
struct Kv<'a> {
    values: BTreeMap<String, &'a str>,
    groups: BTreeMap<String, Kv<'a>>,
}

fn skip(text: &mut &str) {
    loop {
        *text = text.trim_ascii_start();
        if !text.starts_with("//") {
            return;
        }
        *text = text.split_once('\n').map_or("", |v| v.1);
    }
}

fn quoted<'a>(text: &mut &'a str) -> io::Result<&'a str> {
    let tail = text.strip_prefix('"').ok_or_else(invalid)?;
    let mut escaped = false;
    for (i, b) in tail.bytes().enumerate() {
        if b < 32 || i > 4096 {
            return Err(invalid());
        }
        if b == b'"' && !escaped {
            *text = &tail[i + 1..];
            return Ok(&tail[..i]);
        }
        escaped = !escaped && b == b'\\';
    }
    Err(invalid())
}

fn group<'a>(text: &mut &'a str, depth: u8) -> io::Result<Kv<'a>> {
    if depth > 8 {
        return Err(invalid());
    }
    *text = text.strip_prefix('{').ok_or_else(invalid)?;
    let mut out = Kv::default();
    loop {
        skip(text);
        if let Some(tail) = text.strip_prefix('}') {
            *text = tail;
            return Ok(out);
        }
        let key = quoted(text)?.to_ascii_lowercase();
        if key.is_empty()
            || key.len() > 128
            || key.contains('\\')
            || out.values.contains_key(&key)
            || out.groups.contains_key(&key)
        {
            return Err(invalid());
        }
        skip(text);
        if text.starts_with('{') {
            out.groups.insert(key, group(text, depth + 1)?);
        } else {
            out.values.insert(key, quoted(text)?);
        }
    }
}

fn number(text: &str) -> io::Result<u64> {
    if text.starts_with('0') || !text.bytes().all(|b| b.is_ascii_digit()) {
        return Err(invalid());
    }
    text.parse().map_err(|_| invalid())
}

fn installed(acf: &[u8], game: &Path) -> io::Result<(u64, Vec<Depot>)> {
    let text = std::str::from_utf8(acf).map_err(|_| invalid())?;
    let mut text = text.strip_prefix('\u{feff}').unwrap_or(text);
    skip(&mut text);
    if !quoted(&mut text)?.eq_ignore_ascii_case("AppState") {
        return Err(invalid());
    }
    skip(&mut text);
    let state = group(&mut text, 0)?;
    skip(&mut text);
    let dir = state.values.get("installdir").ok_or_else(invalid)?;
    if !text.is_empty()
        || state.values.get("appid") != Some(&"307780")
        || dir.contains(['/', '\\', ':'])
        || dir.ends_with(['.', ' '])
        || !game
            .file_name()
            .is_some_and(|s| s.eq_ignore_ascii_case(dir))
    {
        return Err(invalid());
    }
    let build = number(state.values.get("buildid").ok_or_else(invalid)?)?;
    let depots = state.groups.get("installeddepots").ok_or_else(invalid)?;
    if !depots.values.is_empty() || !(1..=MAX_DEPOTS).contains(&depots.groups.len()) {
        return Err(invalid());
    }
    let mut list = Vec::with_capacity(depots.groups.len());
    for (id, fields) in &depots.groups {
        list.push(Depot {
            id: u32::try_from(number(id)?).map_err(|_| invalid())?,
            manifest: number(fields.values.get("manifest").ok_or_else(invalid)?)?,
            size: fields.values.get("size").map(|s| number(s)).transpose()?,
        });
    }
    Ok((build, list))
}

fn take<'a>(bytes: &mut &'a [u8], n: usize) -> io::Result<&'a [u8]> {
    let (value, rest) = bytes.split_at_checked(n).ok_or_else(invalid)?;
    *bytes = rest;
    Ok(value)
}

fn section<'a>(bytes: &mut &'a [u8], tag: u32) -> io::Result<&'a [u8]> {
    if take(bytes, 4)? != tag.to_le_bytes() {
        return Err(invalid());
    }
    let n = u32::from_le_bytes(take(bytes, 4)?.try_into().unwrap());
    take(bytes, n as usize)
}

fn varint(bytes: &mut &[u8]) -> io::Result<u64> {
    let mut n = 0;
    for shift in (0..=63).step_by(7) {
        let (&b, rest) = bytes.split_first().ok_or_else(invalid)?;
        *bytes = rest;
        if shift == 63 && b > 1 {
            return Err(invalid());
        }
        n |= u64::from(b & 127) << shift;
        if b < 128 {
            return Ok(n);
        }
    }
    Err(invalid())
}

enum Wire<'a> {
    Number(u64),
    Bytes(&'a [u8]),
    Fixed,
}

// Walk just one message. Chunk details and other opaque fields are skipped
// by length, never allocated or recursively decoded.
fn fields<'a>(
    mut bytes: &'a [u8],
    mut visit: impl FnMut(u64, Wire<'a>) -> io::Result<()>,
) -> io::Result<()> {
    while !bytes.is_empty() {
        let key = varint(&mut bytes)?;
        if !(8..=u64::from(u32::MAX)).contains(&key) {
            return Err(invalid());
        }
        let value = match key & 7 {
            0 => Wire::Number(varint(&mut bytes)?),
            1 | 5 => {
                take(&mut bytes, if key & 7 == 1 { 8 } else { 4 })?;
                Wire::Fixed
            }
            2 => {
                let n = usize::try_from(varint(&mut bytes)?).map_err(|_| invalid())?;
                Wire::Bytes(take(&mut bytes, n)?)
            }
            _ => return Err(invalid()),
        };
        visit(key >> 3, value)?;
    }
    Ok(())
}

fn once<T>(slot: &mut Option<T>, value: T) -> io::Result<()> {
    if slot.replace(value).is_some() {
        Err(invalid())
    } else {
        Ok(())
    }
}

fn mapping(bytes: &[u8]) -> io::Result<Option<Entry>> {
    let (mut name, mut size, mut flags, mut hash) = (None, None, None, None);
    fields(bytes, |key, value| match (key, value) {
        (1, Wire::Bytes(v)) => once(&mut name, std::str::from_utf8(v).map_err(|_| invalid())?),
        (2, Wire::Number(v)) => once(&mut size, v),
        (3, Wire::Number(v)) => once(&mut flags, v),
        (5, Wire::Bytes(v)) => once(&mut hash, <[u8; 20]>::try_from(v).map_err(|_| invalid())?),
        // Link targets are not part of the supported plaintext format.
        (1..=3 | 5 | 7, _) => Err(invalid()),
        _ => Ok(()),
    })?;
    let name = name.ok_or_else(invalid)?;
    source::normalized(name)?;
    let size = size.unwrap_or(0);
    match flags.unwrap_or(0) {
        64 if size == 0 => return Ok(None),
        0 if !name.ends_with(['/', '\\']) => (),
        _ => return Err(invalid()),
    }
    let sha1 = hash.ok_or_else(invalid)?;
    if size != 0 && sha1 == [0; 20] {
        return Err(invalid());
    }
    Ok(Some(Entry {
        path: name.replace('\\', "/"),
        size,
        sha1,
    }))
}

// Steam stores the CRC-32 of the plaintext payload including its LE length.
// This detects damaged caches, not a publisher signature.
fn crc32(bytes: &[u8]) -> u32 {
    const TABLE: [u32; 256] = {
        let mut table = [0; 256];
        let mut i = 0;
        while i < 256 {
            let mut value = i as u32;
            let mut bit = 0;
            while bit < 8 {
                value = (value >> 1) ^ ((value & 1).wrapping_neg() & 0xedb8_8320);
                bit += 1;
            }
            table[i] = value;
            i += 1;
        }
        table
    };
    !bytes.iter().fold(u32::MAX, |crc, &b| {
        (crc >> 8) ^ TABLE[(crc as u8 ^ b) as usize]
    })
}

fn manifest(bytes: &[u8], depot: Depot) -> io::Result<(u32, Vec<Entry>)> {
    let mut rest = bytes;
    let payload = section(&mut rest, 0x71f6_17d0)?;
    let metadata = section(&mut rest, 0x1f48_12be)?;
    section(&mut rest, 0x1b81_b817)?;
    if rest != 0x32c4_15abu32.to_le_bytes() {
        return Err(invalid());
    }
    let mut meta = [None; 10];
    fields(metadata, |key, value| match (key, value) {
        (1..=9, Wire::Number(n)) => once(&mut meta[key as usize], n),
        (1..=9, _) => Err(invalid()),
        _ => Ok(()),
    })?;
    let created = u32::try_from(meta[3].ok_or_else(invalid)?).map_err(|_| invalid())?;
    if meta[1] != Some(u64::from(depot.id))
        || meta[2] != Some(depot.manifest)
        || created == 0
        || meta[4] != Some(0)
        || meta[9] != Some(u64::from(crc32(&bytes[4..8 + payload.len()])))
    {
        return Err(invalid());
    }
    let mut entries = Vec::new();
    let mut total = 0u64;
    fields(payload, |key, value| {
        if key == 1 {
            let Wire::Bytes(record) = value else {
                return Err(invalid());
            };
            if let Some(entry) = mapping(record)? {
                if entries.len() == MAX_FILES {
                    return Err(invalid());
                }
                total = total.checked_add(entry.size).ok_or_else(invalid)?;
                entries.push(entry);
            }
        }
        Ok(())
    })?;
    if entries.is_empty() || meta[5] != Some(total) || depot.size.is_some_and(|s| s != total) {
        return Err(invalid());
    }
    Ok((created, entries))
}

#[cfg(test)]
#[path = "steam_tests.rs"]
mod tests;
