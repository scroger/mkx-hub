//! Only catalog paths are used for writes. Walk the parents on every change,
//! including recovery. Reject links and ambiguous aliases before opening data.
use crate::catalog::File as Expected;
use sha2::{Digest, Sha256};
use std::fs::{self, File, Metadata, OpenOptions};
use std::io::{self, ErrorKind, Read, Write};
use std::path::{Component, Path};

pub(crate) fn invalid() -> io::Error {
    ErrorKind::InvalidData.into()
}

#[cfg(windows)]
fn link(m: &Metadata) -> bool {
    use std::os::windows::fs::MetadataExt;
    m.file_attributes() & 0x400 != 0
}

#[cfg(not(windows))]
fn link(m: &Metadata) -> bool {
    m.is_symlink()
}

/// Return false for a missing directory, but never treat a dangling link as missing.
pub(crate) fn directory(path: &Path, create: bool) -> io::Result<bool> {
    if !path.is_absolute() {
        return Err(ErrorKind::InvalidInput.into());
    }
    let mut current = std::path::PathBuf::new();
    for component in path.components() {
        match component {
            Component::ParentDir | Component::CurDir => return Err(invalid()),
            #[cfg(windows)]
            Component::Prefix(prefix) if !matches!(prefix.kind(), std::path::Prefix::Disk(_)) => {
                return Err(invalid());
            }
            Component::RootDir | Component::Prefix(_) => {
                current.push(component);
                continue;
            }
            _ => current.push(component),
        }
        let m = match fs::symlink_metadata(&current) {
            Ok(m) => m,
            Err(e) if e.kind() == ErrorKind::NotFound && !create => return Ok(false),
            Err(e) if e.kind() == ErrorKind::NotFound => {
                fs::create_dir(&current)?;
                fs::symlink_metadata(&current)?
            }
            Err(e) => return Err(e),
        };
        if !m.is_dir() || link(&m) {
            return Err(invalid());
        }
    }
    Ok(true)
}

pub(crate) fn separate(game: &Path, library: &Path) -> io::Result<()> {
    let a = game.to_str().ok_or_else(invalid)?.to_lowercase();
    let b = library.to_str().ok_or_else(invalid)?.to_lowercase();
    if Path::new(&a).starts_with(&b) || Path::new(&b).starts_with(&a) {
        return Err(ErrorKind::InvalidInput.into());
    }
    if !directory(game, false)? {
        return Err(ErrorKind::NotFound.into());
    }
    directory(library, false)?;
    Ok(())
}

pub(crate) fn regular(path: &Path) -> io::Result<Option<Metadata>> {
    if !directory(path.parent().ok_or_else(invalid)?, false)? {
        return Ok(None);
    }
    match fs::symlink_metadata(path) {
        Ok(m) if !link(&m) && m.is_file() => {
            #[cfg(unix)]
            {
                use std::os::unix::fs::MetadataExt;
                if m.nlink() != 1 {
                    return Err(invalid());
                }
            }
            Ok(Some(m))
        }
        Ok(_) => Err(invalid()),
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e),
    }
}

fn open(path: &Path, options: &mut OpenOptions) -> io::Result<File> {
    regular(path)?;
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        // FILE_FLAG_OPEN_REPARSE_POINT, FILE_SHARE_READ. The caller rechecks
        // the live handle below rather than trusting a prior directory entry.
        options.custom_flags(0x0020_0000).share_mode(1);
    }
    let f = options.open(path)?;
    #[cfg(windows)]
    mkx_game::history_key::ensure_single_file(&f)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        if !f.metadata()?.is_file() || f.metadata()?.nlink() != 1 {
            return Err(invalid());
        }
    }
    Ok(f)
}

pub(crate) fn read(path: &Path) -> io::Result<File> {
    open(path, File::options().read(true))
}

pub(crate) fn lock(library: &Path) -> io::Result<File> {
    directory(library, true)?;
    let f = open(
        &library.join("manager.lock"),
        File::options()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false),
    );
    // On Windows a second writer may be refused at CreateFile, before
    // try_lock sees the contention (sharing or lock violation).
    #[cfg(windows)]
    let f = f.map_err(|e| match e.raw_os_error() {
        Some(32 | 33) => io::Error::from(ErrorKind::WouldBlock),
        _ => e,
    });
    let f = f?;
    f.try_lock().map_err(|_| ErrorKind::WouldBlock)?;
    Ok(f)
}

pub(crate) fn digest(bytes: &[u8]) -> String {
    use std::fmt::Write as _;
    let mut s = String::with_capacity(64);
    for b in bytes {
        write!(s, "{b:02x}").expect("writing to a string");
    }
    s
}

pub(crate) fn measure(
    input: &mut impl Read,
    max: u64,
    out: &mut impl Write,
) -> io::Result<(u64, String)> {
    measure_with(input, max, out, |_| {})
}

pub(crate) fn measure_with(
    input: &mut impl Read,
    max: u64,
    out: &mut impl Write,
    mut observe: impl FnMut(&[u8]),
) -> io::Result<(u64, String)> {
    let mut h = Sha256::new();
    let mut buf = [0u8; 65536];
    let mut size = 0;
    loop {
        let n = input.read(&mut buf)?;
        if n == 0 {
            break;
        }
        size += n as u64;
        if size > max {
            return Err(invalid());
        }
        observe(&buf[..n]);
        h.update(&buf[..n]);
        out.write_all(&buf[..n])?;
    }
    Ok((size, digest(&h.finalize())))
}

pub(crate) fn check(path: &Path, expected: Expected) -> io::Result<()> {
    let mut f = read(path)?;
    if f.metadata()?.len() != expected.1
        || measure(&mut f, expected.1, &mut io::sink())?.1 != expected.2
    {
        return Err(invalid());
    }
    Ok(())
}

pub(crate) fn read_known(path: &Path, expected: Expected) -> io::Result<Vec<u8>> {
    let mut bytes = Vec::with_capacity(expected.1 as usize);
    let mut f = read(path)?;
    let (size, digest) = measure(&mut f, expected.1, &mut bytes)?;
    if size != expected.1 || digest != expected.2 {
        return Err(invalid());
    }
    Ok(bytes)
}

pub(crate) fn copy_new(input: impl Read, target: &Path, expected: Expected) -> io::Result<()> {
    copy_new_when(input, target, expected, &|| true)
}

pub(crate) fn copy_new_when(
    input: impl Read,
    target: &Path,
    expected: Expected,
    idle: &impl Fn() -> bool,
) -> io::Result<()> {
    let temp = prepared(input, target, expected)?;
    if !idle() {
        return Err(ErrorKind::WouldBlock.into());
    }
    temp.persist_noclobber(target).map_err(|e| e.error)?;
    Ok(())
}

/// Prepare the replacement on the target volume. A corrupt source or an
/// out-of-space write must fail before detaching anything from the game.
pub(crate) fn prepared(
    mut input: impl Read,
    target: &Path,
    expected: Expected,
) -> io::Result<tempfile::NamedTempFile> {
    let parent = target.parent().ok_or_else(invalid)?;
    directory(parent, true)?;
    let mut temp = tempfile::NamedTempFile::new_in(parent)?;
    let (size, digest) = measure(&mut input, expected.1, &mut temp)?;
    if size != expected.1 || digest != expected.2 {
        return Err(invalid());
    }
    temp.as_file().sync_all()?;
    if !directory(parent, false)? {
        return Err(ErrorKind::NotFound.into());
    }
    Ok(temp)
}

pub(crate) fn bytes_new(target: &Path, bytes: &[u8]) -> io::Result<()> {
    let parent = target.parent().ok_or_else(invalid)?;
    directory(parent, true)?;
    let mut temp = tempfile::NamedTempFile::new_in(parent)?;
    temp.write_all(bytes)?;
    temp.as_file().sync_all()?;
    temp.persist_noclobber(target).map_err(|e| e.error)?;
    Ok(())
}
