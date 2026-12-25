//! Local diagnostics. The desktop and game processes own separate files.
mod context;
mod crash;
pub mod environment;
pub mod loader;
mod paths;
pub use paths::mods;
#[cfg(windows)]
pub mod fault;
pub use crash::{
    RecordingError, Report, StartupIssue, StartupIssues, game_exit, latest_report,
    report_directory, shareable, valid_version,
};
use std::fs::{self, File};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::Mutex;

const LIMIT: usize = 1024 * 1024;

#[derive(Debug, Clone, Copy)]
pub enum Component {
    Launcher,
    Plugin,
}

impl Component {
    fn path(self, root: &Path) -> io::Result<PathBuf> {
        Ok(directory(root)?.join(match self {
            Self::Launcher => "launcher.log",
            Self::Plugin => "plugin.log",
        }))
    }
}

fn regular(path: &Path, directory: bool) -> io::Result<()> {
    let meta = path.symlink_metadata()?;
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        // Reject junctions as well as symlinks.
        if meta.file_attributes() & 0x400 != 0 {
            return Err(io::ErrorKind::InvalidInput.into());
        }
    }
    if (directory && meta.is_dir()) || (!directory && meta.is_file()) {
        Ok(())
    } else {
        Err(io::ErrorKind::InvalidInput.into())
    }
}

/// Never fall back to the working directory (which may be the game folder).
pub fn directory(root: &Path) -> io::Result<PathBuf> {
    if !root.is_absolute() {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    let dir = root.join("logs");
    match fs::create_dir(&dir) {
        Err(e) if e.kind() != io::ErrorKind::AlreadyExists => return Err(e),
        _ => {}
    }
    regular(&dir, true)?;
    Ok(dir)
}

struct Writer {
    path: PathBuf,
    file: File,
    bytes: usize,
}

impl Writer {
    fn start(path: PathBuf) -> io::Result<Self> {
        if path.try_exists()? {
            regular(&path, false)?;
            let previous = path.with_extension("log.old");
            if previous.try_exists()? {
                regular(&previous, false)?;
            }
            // If rotation fails, never truncate the original.
            fs::rename(&path, previous)?;
        }
        let file = File::create_new(&path)?;
        Ok(Self {
            path,
            file,
            bytes: 0,
        })
    }

    fn write(&mut self, line: &str) -> io::Result<()> {
        if line.len() > LIMIT {
            return Ok(());
        }
        if self.bytes + line.len() > LIMIT {
            regular(self.path.parent().unwrap(), true)?;
            *self = Self::start(self.path.clone())?;
        }
        self.file.write_all(line.as_bytes())?;
        self.bytes += line.len();
        Ok(())
    }
}

static LOG: Mutex<Option<Writer>> = Mutex::new(None);

pub fn start(root: &Path, component: Component) -> io::Result<()> {
    context::init();
    crash::install(root, component);
    let mut slot = LOG.lock().map_err(|_| io::ErrorKind::Other)?;
    if slot.is_none() {
        *slot = Some(Writer::start(component.path(root)?)?);
    }
    Ok(())
}

#[cfg(windows)]
pub fn local_time() -> windows_sys::Win32::Foundation::SYSTEMTIME {
    let mut time = windows_sys::Win32::Foundation::SYSTEMTIME::default();
    // SAFETY: the buffer is valid for one SYSTEMTIME.
    unsafe { windows_sys::Win32::System::SystemInformation::GetLocalTime(&mut time) };
    time
}

#[cfg(windows)]
fn timestamp() -> String {
    let t = local_time();
    format!(
        "{:04}-{:02}-{:02} {:02}:{:02}:{:02}.{:03}",
        t.wYear, t.wMonth, t.wDay, t.wHour, t.wMinute, t.wSecond, t.wMilliseconds
    )
}

#[cfg(not(windows))]
fn timestamp() -> String {
    use std::time::SystemTime;
    SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis()
        .to_string()
}

/// Only pass diagnostic events, never user-supplied strings, paths or identities.
pub fn line(message: &str) {
    context::observe(message);
    if let Ok(mut slot) = LOG.lock()
        && let Some(writer) = slot.as_mut()
    {
        let line = format!("{}  {}\n", timestamp(), message.replace(['\n', '\r'], " "));
        if writer.write(&line).is_err() {
            *slot = None;
        }
    }
}

#[macro_export]
macro_rules! log {
    ($($arg:tt)*) => { $crate::line(&format!($($arg)*)) };
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn size_and_session_rotation_keep_two_files_per_component() {
        let tmp = tempfile::tempdir().unwrap();
        let path = Component::Launcher.path(tmp.path()).unwrap();
        let old = path.with_extension("log.old");
        let plugin = Component::Plugin.path(tmp.path()).unwrap();
        let mut other = Writer::start(plugin.clone()).unwrap();
        other.write("game").unwrap();
        let mut writer = Writer::start(path.clone()).unwrap();
        writer.write(&"x".repeat(LIMIT)).unwrap();
        assert!(!old.exists());
        writer.write("тест\n").unwrap();
        assert_eq!(fs::metadata(&old).unwrap().len(), LIMIT as u64);
        assert_eq!(fs::read_to_string(&path).unwrap(), "тест\n");
        drop(writer);
        let mut next = Writer::start(path.clone()).unwrap();
        next.write("new").unwrap();
        next.write(&"y".repeat(LIMIT + 1)).unwrap();
        assert_eq!(fs::read_to_string(&old).unwrap(), "тест\n");
        assert_eq!(fs::read_to_string(&path).unwrap(), "new");
        assert_eq!(fs::read_to_string(plugin).unwrap(), "game");
        assert_eq!(fs::read_dir(path.parent().unwrap()).unwrap().count(), 3);
    }

    #[test]
    fn unavailable_destination_preserves_current_log() {
        let tmp = tempfile::tempdir().unwrap();
        assert!(directory(Path::new("")).is_err());
        let path = Component::Launcher.path(tmp.path()).unwrap();
        fs::write(&path, "original").unwrap();
        fs::create_dir(path.with_extension("log.old")).unwrap();
        assert!(Writer::start(path.clone()).is_err());
        assert_eq!(fs::read_to_string(path).unwrap(), "original");
    }

    #[cfg(unix)]
    #[test]
    fn redirected_folder_is_rejected() {
        let tmp = tempfile::tempdir().unwrap();
        let other = tempfile::tempdir().unwrap();
        std::os::unix::fs::symlink(other.path(), tmp.path().join("logs")).unwrap();
        assert!(directory(tmp.path()).is_err());
    }
}
