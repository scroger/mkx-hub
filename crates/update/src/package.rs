//! Verify the signed manifest before fetching a package. Only the exact
//! published files can be created, in a new directory beside the launcher.
use minisign_verify::{PublicKey, Signature};
use sha2::{Digest, Sha256};
use std::fs::File;
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::path::Path;
use tempfile::TempDir;

const KEYS: [&str; 2] = [
    include_str!("../../../keys/minisign.pub"),
    include_str!("../../../keys/minisign-backup.pub"),
];
const FILES: [&str; 7] = [
    crate::EXECUTABLE,
    "MKX-Hub.asi",
    "LICENSE",
    "THIRD-PARTY.txt",
    "README.md",
    "README.ru.md",
    "Ultimate-ASI-Loader.bin",
];
const MIB: u64 = 1024 * 1024;
const MAX_BINARIES: u64 = 37 * MIB;
const MAX_ZIP: u64 = MAX_BINARIES + 2 * MIB;
const MAX_SETUP: u64 = 50 * MIB;
const MAX_TEXT: u64 = 512 * 1024;
const INVALID: io::ErrorKind = io::ErrorKind::InvalidData;

#[derive(Debug)]
pub struct Prepared {
    payload: File,
    setup_digest: Option<[u8; 32]>,
    directory: TempDir,
    version: String,
    sums: Vec<u8>,
    signature: Vec<u8>,
    binaries: [[u8; 32]; 2],
}
impl Prepared {
    pub fn path(&self) -> &Path {
        self.directory.path()
    }
    pub fn version(&self) -> &str {
        &self.version
    }

    /// Run only at apply time, never in the background download or cache probe.
    pub(super) fn stage_installer(&mut self) -> io::Result<()> {
        let Some(expected) = self.setup_digest else {
            return Ok(());
        };
        self.payload.rewind()?;
        let path = self.path().join("MKX-Hub.stage.exe");
        let mut out = File::create_new(&path)?;
        let (hash, _) = copy_digest(&mut self.payload, &mut out, MAX_SETUP)?;
        if hash != expected {
            return Err(INVALID.into());
        }
        out.sync_all()?;
        drop(out);
        run_installer(&path, expected)?;
        self.verified_pair(self.path())?;
        Ok(())
    }

    /// Compare the installed pair with the signed package. Keep
    /// both files open without write or delete sharing through Windows startup.
    pub(super) fn verified_pair(&self, root: &Path) -> io::Result<[File; 2]> {
        let mut budget = MAX_BINARIES;
        let mut open = |index: usize| -> io::Result<File> {
            let path = root.join(FILES[index]);
            regular(&path)?;
            let mut options = File::options();
            options.read(true);
            #[cfg(windows)]
            {
                use std::os::windows::fs::OpenOptionsExt;
                use windows_sys::Win32::Storage::FileSystem::FILE_SHARE_READ;
                options.share_mode(FILE_SHARE_READ);
            }
            let mut file = options.open(path)?;
            let (digest, size) = copy_digest(&mut file, &mut io::sink(), budget)?;
            budget -= size;
            if size == 0 || digest != self.binaries[index] {
                return Err(INVALID.into());
            }
            Ok(file)
        };
        Ok([open(0)?, open(1)?])
    }
}

#[cfg(not(windows))]
fn run_installer(_: &Path, _: [u8; 32]) -> io::Result<()> {
    Err(io::ErrorKind::Unsupported.into())
}

#[cfg(windows)]
fn run_installer(path: &Path, expected: [u8; 32]) -> io::Result<()> {
    use std::os::windows::fs::OpenOptionsExt;
    use std::time::{Duration, Instant};
    use windows_sys::Win32::Storage::FileSystem::FILE_SHARE_READ;
    regular(path)?;
    let mut guard = File::options()
        .read(true)
        .share_mode(FILE_SHARE_READ)
        .open(path)?;
    if copy_digest(&mut guard, &mut io::sink(), MAX_SETUP)?.0 != expected {
        return Err(INVALID.into());
    }
    let dir = path.parent().ok_or(INVALID)?;
    // The setup extracts only into this fresh directory beside the hub.
    let mut entries = std::fs::read_dir(dir)?;
    if !dir.is_absolute()
        || entries.next().transpose()?.is_none_or(|e| e.path() != path)
        || entries.next().is_some()
    {
        return Err(INVALID.into());
    }
    let mut child = std::process::Command::new(path)
        .arg("/S")
        .current_dir(dir)
        .stdin(std::process::Stdio::null())
        .spawn()?;
    let start = Instant::now();
    loop {
        if let Some(status) = child.try_wait()? {
            return if status.success() {
                Ok(())
            } else {
                Err(io::Error::other("setup staging failed"))
            };
        }
        if start.elapsed() >= Duration::from_secs(120) {
            let _ = child.kill();
            let _ = child.wait();
            return Err(io::ErrorKind::TimedOut.into());
        }
        std::thread::sleep(Duration::from_millis(40));
    }
}

#[derive(Debug, PartialEq, Eq)]
enum Package {
    Archive([u8; 32]),
    Setup {
        digest: [u8; 32],
        pair: [[u8; 32]; 2],
    },
}

impl Package {
    fn asset(&self, version: &str) -> String {
        match self {
            Self::Archive(_) => format!("MKX-Hub-v{version}.zip"),
            Self::Setup { .. } => format!("MKX-Hub-v{version}-Setup.exe"),
        }
    }

    fn limit(&self) -> u64 {
        match self {
            Self::Archive(_) => MAX_ZIP,
            Self::Setup { .. } => MAX_SETUP,
        }
    }

    fn verify(&self, input: &mut impl Read) -> io::Result<()> {
        let expected = match self {
            Self::Archive(hash) | Self::Setup { digest: hash, .. } => hash,
        };
        let (actual, size) = copy_digest(input, &mut io::sink(), self.limit())?;
        if size == 0 || actual != *expected {
            return Err(INVALID.into());
        }
        Ok(())
    }
}

fn manifest(version: &str, data: &[u8], signature: &[u8], keys: &[&str]) -> Option<Package> {
    if data.len() > 4096 || signature.len() > 4096 {
        return None;
    }
    let text = std::str::from_utf8(signature).ok()?;
    if text.lines().count() != 4 {
        return None;
    }
    let sig = Signature::decode(text).ok()?;
    if !keys
        .iter()
        .any(|key| PublicKey::decode(key).is_ok_and(|k| k.verify(data, &sig, false).is_ok()))
        || sig.trusted_comment() != format!("MKX Hub {version}")
    {
        return None;
    }
    hashes(version, data)
}

// A signed release must describe exactly one format. Never fall back to
// a different download after a failed signature, hash or installer check.
fn hashes(version: &str, data: &[u8]) -> Option<Package> {
    let text = std::str::from_utf8(data).ok()?;
    let prefix = format!("MKX-Hub-v{version}");
    let mut archive = None;
    let mut symbols = None;
    let mut setup = None;
    let mut exe = None;
    let mut asi = None;
    for line in text.strip_suffix('\n').unwrap_or(text).split('\n') {
        let (hex, name) = line.split_once("  ")?;
        if hex.len() != 64
            || !hex
                .bytes()
                .all(|c| c.is_ascii_hexdigit() && !c.is_ascii_uppercase())
        {
            return None;
        }
        let mut digest = [0; 32];
        for (i, byte) in digest.iter_mut().enumerate() {
            *byte = u8::from_str_radix(&hex[2 * i..2 * i + 2], 16).ok()?;
        }
        let slot = match name.strip_prefix(&prefix) {
            Some(".zip") => &mut archive,
            Some("-symbols.zip") => &mut symbols,
            Some("-Setup.exe") => &mut setup,
            None if name == FILES[0] => &mut exe,
            None if name == FILES[1] => &mut asi,
            _ => return None,
        };
        if slot.replace(digest).is_some() {
            return None;
        }
    }
    match (archive, symbols, setup, exe, asi) {
        (Some(hash), Some(_), None, None, None) => Some(Package::Archive(hash)),
        (None, None, Some(digest), Some(a), Some(b)) => Some(Package::Setup {
            digest,
            pair: [a, b],
        }),
        _ => None,
    }
}

struct Limited<'a> {
    output: &'a mut dyn Write,
    remaining: u64,
}
impl Write for Limited<'_> {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        if bytes.len() as u64 > self.remaining {
            return Err(INVALID.into());
        }
        let n = self.output.write(bytes)?;
        self.remaining -= n as u64;
        Ok(n)
    }
    fn flush(&mut self) -> io::Result<()> {
        self.output.flush()
    }
}

/// The transport receives a fixed asset name and byte offset. It must
/// validate the server's Content-Range before appending to a partial package.
pub fn prepare(
    root: &Path,
    version: &str,
    fetch: impl FnMut(&str, u64, &mut dyn Write) -> io::Result<()>,
) -> io::Result<Prepared> {
    stage(root, version, fetch, &KEYS)
}

fn stage(
    root: &Path,
    version: &str,
    mut fetch: impl FnMut(&str, u64, &mut dyn Write) -> io::Result<()>,
    keys: &[&str],
) -> io::Result<Prepared> {
    if crate::release_url(version).is_none() || version.contains('+') {
        return Err(INVALID.into());
    }
    let mut small = |name: &str| -> io::Result<Vec<u8>> {
        let mut bytes = Vec::new();
        fetch(
            name,
            0,
            &mut Limited {
                output: &mut bytes,
                remaining: 4096,
            },
        )?;
        Ok(bytes)
    };
    let sums = small("SHA256SUMS")?;
    let signature = small("SHA256SUMS.minisig")?;
    let expected = manifest(version, &sums, &signature, keys).ok_or(INVALID)?;
    let dir = tempfile::Builder::new()
        .prefix(".mkx-update-")
        .tempdir_in(root)?;
    let mut payload = tempfile::tempfile_in(root)?;
    let name = expected.asset(version);
    for attempt in 0..3 {
        let offset = payload.stream_position()?;
        match fetch(
            &name,
            offset,
            &mut Limited {
                output: &mut payload,
                remaining: expected.limit() - offset,
            },
        ) {
            Ok(()) => break,
            Err(e) if attempt == 2 => return Err(e),
            Err(e) if e.kind() == io::ErrorKind::Unsupported && offset != 0 => {
                payload.set_len(0)?;
                payload.rewind()?;
            }
            Err(e)
                if matches!(
                    e.kind(),
                    io::ErrorKind::ConnectionReset
                        | io::ErrorKind::UnexpectedEof
                        | io::ErrorKind::TimedOut
                ) => {}
            Err(e) => return Err(e),
        }
    }
    payload.rewind()?;
    expected.verify(&mut payload)?;
    let (binaries, setup_digest) = match expected {
        Package::Archive(_) => (unpack(&mut payload, dir.path(), version)?, None),
        Package::Setup { digest, pair } => (pair, Some(digest)),
    };
    Ok(Prepared {
        directory: dir,
        binaries,
        version: version.into(),
        sums,
        signature,
        payload,
        setup_digest,
    })
}

fn copy_digest(
    input: &mut impl Read,
    output: &mut impl Write,
    limit: u64,
) -> io::Result<([u8; 32], u64)> {
    let mut input = input.take(limit + 1);
    let mut digest = Sha256::new();
    let mut buf = [0; 65536];
    loop {
        let n = input.read(&mut buf)?;
        if n == 0 {
            break;
        }
        if input.limit() == 0 {
            return Err(INVALID.into());
        }
        digest.update(&buf[..n]);
        output.write_all(&buf[..n])?;
    }
    Ok((digest.finalize().into(), limit + 1 - input.limit()))
}

fn unpack(file: &mut File, dir: &Path, version: &str) -> io::Result<[[u8; 32]; 2]> {
    // Our CI produces ordinary single-disk ZIPs without a comment. Check
    // entry count before the reader allocates or collapses duplicate names.
    file.seek(SeekFrom::End(-22))?;
    let mut end = [0; 22];
    file.read_exact(&mut end)?;
    let count = u16::from_le_bytes([end[10], end[11]]) as usize;
    if &end[..8] != b"PK\x05\x06\0\0\0\0"
        || end[8..10] != end[10..12]
        || end[20..] != [0, 0]
        || !(FILES.len()..=FILES.len() + 1).contains(&count)
    {
        return Err(INVALID.into());
    }
    file.rewind()?;
    let mut archive = zip::ZipArchive::new(file)?;
    if archive.len() != count || archive.offset() != 0 || archive.has_overlapping_files()? {
        return Err(INVALID.into());
    }
    let prefix = format!("MKX-Hub-v{version}/");
    let mut seen = [false; FILES.len()];
    let mut hashes = [[0; 32]; 2];
    let mut binaries = MAX_BINARIES;
    for i in 0..count {
        let mut item = archive.by_index(i)?;
        let path = item.name()?;
        if item.encrypted() || item.is_symlink() || item.name_raw() != path.as_bytes() {
            return Err(INVALID.into());
        }
        if path == prefix && item.is_dir() && item.size() == 0 {
            continue;
        }
        let name = path.strip_prefix(&prefix).ok_or(INVALID)?;
        let index = FILES.iter().position(|&n| n == name).ok_or(INVALID)?;
        let size = item.size();
        let binary = index < 2 || name == "Ultimate-ASI-Loader.bin";
        if seen[index]
            || !item.is_file()
            || size == 0
            || size > if binary { binaries } else { MAX_TEXT }
        {
            return Err(INVALID.into());
        }
        if binary {
            binaries -= size;
        }
        seen[index] = true;
        let mut output = File::create_new(dir.join(FILES[index]))?;
        let written = if let Some(hash) = hashes.get_mut(index) {
            let (digest, n) = copy_digest(&mut item, &mut output, size)?;
            *hash = digest;
            n
        } else {
            io::copy(&mut item.take(size + 1), &mut output)?
        };
        if written != size {
            return Err(INVALID.into());
        }
        output.sync_all()?;
    }
    if !seen.into_iter().all(|v| v) {
        return Err(INVALID.into());
    }
    Ok(hashes)
}

#[cfg(test)]
mod tests;

const CACHE: &str = "MKX-Hub.pending";
const MAGIC: &[u8; 8] = b"MKXUPD01";

pub(super) fn regular(path: &Path) -> io::Result<()> {
    let meta = path.symlink_metadata()?;
    if !meta.is_file() {
        return Err(INVALID.into());
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        if meta.file_attributes() & 0x400 != 0 {
            return Err(INVALID.into());
        }
    }
    Ok(())
}

fn open_cache(root: &Path) -> io::Result<File> {
    let path = root.join(CACHE);
    regular(&path)?;
    let mut file = File::open(path)?;
    if file.metadata()?.len() > MAX_SETUP + 8204 {
        return Err(INVALID.into());
    }
    let mut magic = [0; 8];
    file.read_exact(&mut magic)?;
    if &magic != MAGIC {
        return Err(INVALID.into());
    }
    Ok(file)
}

impl Prepared {
    /// Keep the signed bytes, never a path to an unpacked executable.
    pub fn queue(&mut self, root: &Path) -> io::Result<()> {
        let path = root.join(CACHE);
        match path.symlink_metadata() {
            Ok(_) => {
                open_cache(root)?;
            }
            Err(e) if e.kind() == io::ErrorKind::NotFound => (),
            Err(e) => return Err(e),
        }
        let mut file = tempfile::NamedTempFile::new_in(root)?;
        file.write_all(MAGIC)?;
        for data in [&self.sums, &self.signature] {
            file.write_all(&(data.len() as u16).to_le_bytes())?;
            file.write_all(data)?;
        }
        self.payload.rewind()?;
        io::copy(&mut self.payload, &mut file)?;
        file.as_file().sync_all()?;
        file.persist(path).map_err(|e| e.error)?;
        Ok(())
    }
}

pub fn discard(root: &Path) -> io::Result<()> {
    open_cache(root)?;
    std::fs::remove_file(root.join(CACHE))
}

pub fn pending(root: &Path, p: &crate::Preferences) -> io::Result<Option<crate::Pending>> {
    let Some(version) = eligible(p) else {
        return Ok(None);
    };
    read_pending(root, version, &KEYS)
        .map(crate::Pending)
        .map(Some)
}

pub fn queued(root: &Path, p: &crate::Preferences) -> bool {
    eligible(p).is_some() && open_cache(root).is_ok()
}

fn eligible(p: &crate::Preferences) -> Option<&str> {
    if !p.confirmed || p.mode != crate::Mode::Auto {
        return None;
    }
    let crate::Outcome::Available(version) = &p.outcome else {
        return None;
    };
    let current = semver::Version::parse(env!("CARGO_PKG_VERSION")).expect("workspace version");
    let policy = crate::Policy {
        beta: p.beta,
        skipped: p.skipped.as_deref().and_then(|v| v.parse().ok()),
        rolled_back: p.rolled_back.as_deref().and_then(|v| v.parse().ok()),
    };
    policy.latest(
        &current,
        &[crate::Release {
            tag_name: format!("v{version}"),
            draft: false,
            prerelease: false,
        }],
    )?;
    Some(version)
}

fn cache_entry(file: &mut File) -> io::Result<Vec<u8>> {
    let mut size = [0; 2];
    file.read_exact(&mut size)?;
    let n = u16::from_le_bytes(size) as usize;
    if n > 4096 {
        return Err(INVALID.into());
    }
    let mut data = vec![0; n];
    file.read_exact(&mut data)?;
    Ok(data)
}

/// Recheck the queued bytes on the worker without extracting a second copy.
/// Installation still validates the entire package separately.
pub fn reusable(root: &Path, p: &crate::Preferences, result: &crate::Outcome) -> bool {
    reusable_with_keys(root, p, result, &KEYS)
}

fn reusable_with_keys(
    root: &Path,
    p: &crate::Preferences,
    result: &crate::Outcome,
    keys: &[&str],
) -> bool {
    let Some(version) = eligible(p) else {
        return false;
    };
    if result != &crate::Outcome::Failed && result != &p.outcome {
        return false;
    }
    let verify = || -> io::Result<()> {
        let mut file = open_cache(root)?;
        let sums = cache_entry(&mut file)?;
        let signature = cache_entry(&mut file)?;
        let expected = manifest(version, &sums, &signature, keys).ok_or(INVALID)?;
        expected.verify(&mut file)
    };
    verify().is_ok()
}

fn read_pending(root: &Path, version: &str, keys: &[&str]) -> io::Result<Prepared> {
    let mut file = open_cache(root)?;
    stage(
        root,
        version,
        |name, _, out| {
            if name.ends_with(".zip") || name.ends_with("-Setup.exe") {
                io::copy(&mut file, out)?;
            } else {
                out.write_all(&cache_entry(&mut file)?)?;
            }
            Ok(())
        },
        keys,
    )
}
