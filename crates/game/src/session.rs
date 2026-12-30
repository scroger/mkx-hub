//! Process-scoped grants. Only the launcher retains the recording events.
//! A stale session file cannot grant access after its process exits.
use std::io::{self, Write};
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
use std::path::{Path, PathBuf};
use windows_sys::Win32::Foundation::{ERROR_ALREADY_EXISTS, GetLastError, WAIT_OBJECT_0};
use windows_sys::Win32::System::Performance::QueryPerformanceCounter;
use windows_sys::Win32::System::Threading::{
    CreateEventW, OpenEventW, SYNCHRONIZATION_SYNCHRONIZE, WaitForSingleObject,
};

#[cfg(not(test))]
const ACCESS: &str = r"Local\MKXHub.GameAccess.v1";
#[cfg(test)]
const ACCESS: &str = r"Local\MKXHub.TestAccess";
#[cfg(test)]
const DESKTOP: &str = r"Local\MKXHub.TestDesktop";
#[cfg(not(test))]
const DESKTOP: &str = r"Local\MKXHub.Desktop.v1";
const FILE: &str = "MKX-Hub.session";

fn wide(name: &str) -> Vec<u16> {
    name.encode_utf16().chain(Some(0)).collect()
}

fn claim(name: &str) -> io::Result<OwnedHandle> {
    let name = wide(name);
    // SAFETY: NUL-terminated name, default security, non-inheritable manual event.
    let h = unsafe { CreateEventW(std::ptr::null(), 1, 1, name.as_ptr()) };
    if h.is_null() {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: read the status before any further Win32 calls.
    let existing = unsafe { GetLastError() } == ERROR_ALREADY_EXISTS;
    // SAFETY: CreateEventW returned an owned, non-null handle.
    let handle = unsafe { OwnedHandle::from_raw_handle(h) };
    if existing {
        return Err(io::ErrorKind::AlreadyExists.into());
    }
    Ok(handle)
}

fn present(name: &str) -> bool {
    // SAFETY: temporary name lives through the call. Only query access is required.
    let h = unsafe { OpenEventW(SYNCHRONIZATION_SYNCHRONIZE, 0, wide(name).as_ptr()) };
    if h.is_null() {
        return false;
    }
    // SAFETY: successful OpenEventW gives us a new handle.
    let handle = unsafe { OwnedHandle::from_raw_handle(h) };
    // SAFETY: live event handle, zero timeout.
    unsafe { WaitForSingleObject(handle.as_raw_handle(), 0) == WAIT_OBJECT_0 }
}

/// Exclusive access lasts until the game exits, including after launcher exit.
pub fn claim_game() -> io::Result<OwnedHandle> {
    claim(ACCESS)
}

// Shared monotonic clock across launcher and game. Never use wall time to
// order a match start against a grant made in another process.
fn ticks() -> i64 {
    let mut time = 0;
    // SAFETY: the counter is written to a live, aligned i64.
    if unsafe { QueryPerformanceCounter(&mut time) } == 0 {
        0
    } else {
        time
    }
}

/// Taken on the game thread before queuing the start event. No file I/O.
#[derive(Clone, Copy, Debug)]
pub struct MatchStart(i64);

impl MatchStart {
    pub fn now() -> Self {
        Self(ticks())
    }

    /// Observation spans permission changes but never launcher restarts.
    pub fn observation(self, dir: &Path) -> Option<([u8; 16], i64)> {
        let session = Session::current(dir)?;
        (session.activated < self.0).then_some((session.id.to_le_bytes(), self.0))
    }

    /// The worker may see a newer session than the one at match start.
    pub fn grant(self, dir: &Path, online: bool) -> Option<RecordingGrant> {
        let session = Session::current(dir)?;
        let since = session.since[usize::from(online)];
        if since <= 0 || since >= self.0 {
            return None;
        }
        let grant = RecordingGrant { session, online };
        grant.valid().then_some(grant)
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Session {
    id: u128,
    activated: i64,
    // Independent start times for local and online permission.
    since: [i64; 2],
}

impl Session {
    fn name(self, purpose: &str) -> String {
        format!(r"Local\MKXHub.{}.{purpose}", self.id)
    }

    pub fn active(id: [u8; 16]) -> bool {
        present(&format!(r"Local\MKXHub.{}.active", u128::from_le_bytes(id)))
    }

    /// The file-creation callback cannot read the session file on the game
    /// thread. Follow the live mode by session ID. This is not a storage grant.
    pub fn recording_enabled(id: [u8; 16], online: bool) -> bool {
        present(&format!(
            r"Local\MKXHub.{}.capture.{online}",
            u128::from_le_bytes(id)
        )) && Self::active(id)
    }

    /// Only disclose local identity to the process holding this session.
    pub fn for_client(self, pid: u32) -> Option<[u8; 16]> {
        (pid != 0 && self.id as u32 == pid).then_some(self.id.to_le_bytes())
    }

    pub fn accepts(self, id: [u8; 16], start: i64) -> bool {
        self.id.to_le_bytes() == id
            && self.id as u32 == std::process::id()
            && self.activated < start
            && start <= ticks()
            && Self::active(id)
    }

    pub fn frame_lab(self) -> bool {
        present(&self.name("frame-lab")) && Self::active(self.id.to_le_bytes())
    }

    #[cfg(feature = "mod-manager")]
    pub fn reviewed_mods(self) -> bool {
        present(&self.name("mods"))
    }

    #[cfg(feature = "mod-manager")]
    pub fn matches_mods(self, fingerprint: &str) -> bool {
        self.reviewed_mods()
            && present(&self.name(&format!("mods.{fingerprint}")))
            && Self::active(self.id.to_le_bytes())
    }

    pub fn dumps_allowed(self) -> bool {
        present(&self.name("active")) && present(&self.name("local-dump"))
    }

    fn permission(self, online: bool) -> String {
        self.name(&format!(
            "record.{online}.{}",
            self.since[usize::from(online)]
        ))
    }

    pub fn current(dir: &Path) -> Option<Self> {
        let text = std::fs::read_to_string(dir.join(FILE)).ok()?;
        let mut fields = text.split_whitespace();
        let session = Self {
            id: fields.next()?.parse().ok()?,
            activated: fields.next()?.parse().ok()?,
            since: [fields.next()?.parse().ok()?, fields.next()?.parse().ok()?],
        };
        (session.activated > 0 && fields.next().is_none() && present(&session.name("active")))
            .then_some(session)
    }

    fn save(self, dir: &Path) -> io::Result<()> {
        let mut file = tempfile::NamedTempFile::new_in(dir)?;
        writeln!(
            file,
            "{} {} {} {}",
            self.id, self.activated, self.since[0], self.since[1]
        )?;
        file.persist(dir.join(FILE)).map_err(|e| e.error)?;
        Ok(())
    }
}

/// A match may finish only under the exact permission it started with.
#[derive(Clone, Copy, Debug)]
pub struct RecordingGrant {
    session: Session,
    online: bool,
}

impl RecordingGrant {
    pub fn valid(self) -> bool {
        present(&self.session.permission(self.online)) && present(&self.session.name("active"))
    }
}

#[derive(Debug)]
pub struct Desktop {
    session: Session,
    _owner: OwnedHandle,
    active: Option<OwnedHandle>,
    dumps: Option<OwnedHandle>,
    lab: Option<OwnedHandle>,
    #[cfg(feature = "mod-manager")]
    reviewed: Option<(OwnedHandle, OwnedHandle)>,
    dir: PathBuf,
    // Paired lifetime: the timestamped grant protects publication, the
    // session-scoped signal reflects changes before the next profile poll.
    permissions: [Option<(OwnedHandle, OwnedHandle)>; 2],
}

impl Desktop {
    /// A desktop process may be checking mods before it can activate the session.
    pub fn reserved() -> bool {
        present(DESKTOP)
    }

    pub fn reserve() -> io::Result<Self> {
        Ok(Self {
            session: Session {
                id: 0,
                activated: 0,
                since: [0; 2],
            },
            _owner: claim(DESKTOP)?,
            active: None,
            dumps: None,
            lab: None,
            #[cfg(feature = "mod-manager")]
            reviewed: None,
            dir: PathBuf::new(),
            permissions: [None, None],
        })
    }

    pub fn allow_frame_lab(&mut self) -> io::Result<()> {
        if self.active.is_none() {
            return Err(io::Error::other("inactive session"));
        }
        self.lab = Some(claim(&self.session.name("frame-lab"))?);
        Ok(())
    }

    pub fn pause(&mut self) {
        #[cfg(feature = "mod-manager")]
        {
            self.reviewed = None;
        }
        self.lab = None;
        self.dumps = None;
        self.active = None;
        self.permissions = [None, None];
    }

    #[cfg(feature = "mod-manager")]
    pub fn allow_mods(&mut self, fingerprint: &str) -> io::Result<()> {
        if self.active.is_none()
            || fingerprint.len() != 64
            || !fingerprint.bytes().all(|b| b.is_ascii_hexdigit())
        {
            return Err(io::ErrorKind::InvalidInput.into());
        }
        self.reviewed = Some((
            claim(&self.session.name("mods"))?,
            claim(&self.session.name(&format!("mods.{fingerprint}")))?,
        ));
        Ok(())
    }

    pub fn activate(&mut self, dir: &Path) -> io::Result<()> {
        self.pause();
        let time = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_err(io::Error::other)?
            .as_nanos();
        let session = Session {
            activated: ticks(),
            id: (time << 32) | u128::from(std::process::id()),
            since: [0; 2],
        };
        if session.activated <= 0 {
            return Err(io::Error::other("session clock unavailable"));
        }
        let active = claim(&session.name("active"))?;
        session.save(dir)?;
        self.dir = dir.to_owned();
        self.session = session;
        self.active = Some(active);
        Ok(())
    }

    /// Separate permission for this active session only, never persisted to disk.
    pub fn allow_dumps(&mut self, on: bool) -> io::Result<()> {
        if !on {
            self.dumps = None;
            return Ok(());
        }
        if self.active.is_none() {
            return Err(io::Error::other("inactive session"));
        }
        if self.dumps.is_none() {
            self.dumps = Some(claim(&self.session.name("local-dump"))?);
        }
        Ok(())
    }

    pub fn configure(&mut self, mode: Option<bool>) -> io::Result<()> {
        if self.active.is_none() {
            return Err(io::Error::other("inactive session"));
        }
        if let Err(e) = self.set_permissions([mode == Some(false), mode.is_some()]) {
            self.permissions = [None, None];
            return Err(e);
        }
        Ok(())
    }

    fn set_permissions(&mut self, enabled: [bool; 2]) -> io::Result<()> {
        let mut changed = false;
        for (i, enable) in enabled.into_iter().enumerate() {
            if enable == self.permissions[i].is_some() {
                continue;
            }
            changed = true;
            if enable {
                let since = ticks();
                if since <= self.session.since[i] {
                    return Err(io::Error::other("recording clock unavailable"));
                }
                self.session.since[i] = since;
                let grant = claim(&self.session.permission(i == 1))?;
                let toggle = claim(&self.session.name(&format!("capture.{}", i == 1)))?;
                self.permissions[i] = Some((toggle, grant));
            } else {
                // Keep the previous tick as a lower bound for reactivation.
                self.permissions[i] = None;
            }
        }
        if changed {
            self.session.save(&self.dir)?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exclusive_session_and_recording_lifetime() {
        let folder = tempfile::tempdir().unwrap();
        let dir = folder.path();
        let start = || MatchStart::now();
        let before = start();
        assert_eq!(Session::current(dir), None);
        let mut desktop = Desktop::reserve().unwrap();
        desktop.activate(dir).unwrap();
        assert!(Desktop::reserve().is_err());
        let session = Session::current(dir).unwrap();
        assert!(session.for_client(std::process::id()).is_some());
        assert_eq!(session.for_client(0), None);
        let id = session.for_client(std::process::id()).unwrap();
        let recording = || [false, true].map(|online| Session::recording_enabled(id, online));
        assert_eq!(recording(), [false, false]);
        assert_eq!(session.for_client(std::process::id().wrapping_add(1)), None);
        assert!(!session.dumps_allowed());
        desktop.allow_dumps(true).unwrap();
        assert!(session.dumps_allowed());
        desktop.allow_dumps(false).unwrap();
        assert!(!session.dumps_allowed());
        desktop.allow_dumps(true).unwrap();
        desktop.activate(dir).unwrap();
        assert!(!session.dumps_allowed() && !Session::current(dir).unwrap().dumps_allowed());
        let access = claim_game().unwrap();
        assert!(claim_game().is_err());
        assert!(start().grant(dir, true).is_none());
        desktop.configure(Some(false)).unwrap();
        assert_eq!(recording(), [false, false], "old session remains revoked");
        let current = Session::current(dir)
            .unwrap()
            .for_client(std::process::id())
            .unwrap();
        let recording = || [false, true].map(|online| Session::recording_enabled(current, online));
        assert_eq!(recording(), [true, true]);
        assert!(before.grant(dir, true).is_none());
        let local = start().grant(dir, false).unwrap();
        let online = start().grant(dir, true).unwrap();
        desktop.configure(Some(true)).unwrap();
        assert_eq!(recording(), [false, true]);
        assert!(!local.valid() && online.valid());
        let delayed_local = start();
        assert!(delayed_local.grant(dir, false).is_none());
        desktop.configure(Some(false)).unwrap();
        assert!(delayed_local.grant(dir, false).is_none());
        assert!(!local.valid() && online.valid());
        assert!(start().grant(dir, false).is_some());
        desktop.configure(None).unwrap();
        assert_eq!(recording(), [false, false]);
        assert!(!online.valid());
        assert!(Session::current(dir).is_some());
        assert!(before.observation(dir).is_none());
        let disabled = start();
        let (id, tick) = disabled.observation(dir).unwrap();
        #[cfg(feature = "mod-manager")]
        {
            let session = Session::current(dir).unwrap();
            assert!(!session.reviewed_mods());
            assert!(desktop.allow_mods("").is_err());
            desktop.allow_mods(&"a".repeat(64)).unwrap();
            assert!(session.matches_mods(&"a".repeat(64)));
            assert!(!session.matches_mods(&"b".repeat(64)));
        }
        assert!(Session::current(dir).unwrap().accepts(id, tick));
        desktop.configure(Some(false)).unwrap();
        assert_eq!(disabled.observation(dir), Some((id, tick)));
        assert!(disabled.grant(dir, true).is_none());
        assert!(!online.valid());
        let delayed = start();
        let prior = delayed.grant(dir, true).unwrap();
        drop(desktop);
        assert!(Session::current(dir).is_none());
        let mut next = Desktop::reserve().unwrap();
        next.activate(dir).unwrap();
        #[cfg(feature = "mod-manager")]
        assert!(!Session::current(dir).unwrap().reviewed_mods());
        assert!(!Session::active(id));
        assert!(disabled.observation(dir).is_none());
        assert!(!Session::current(dir).unwrap().accepts(id, tick));
        next.configure(Some(false)).unwrap();
        assert_eq!(
            recording(),
            [false, false],
            "new launcher cannot renew the old permit"
        );
        assert!(!prior.valid() && delayed.grant(dir, true).is_none());
        assert!(start().grant(dir, true).is_some());
        drop(access);
        assert!(claim_game().is_ok());
    }
}
