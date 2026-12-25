//! Local account obtained from the game. No identity fields are added to shared files.
use std::path::{Path, PathBuf};

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) struct Account(mkx_record::history::SteamId, u32);
impl std::fmt::Debug for Account {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Account(<local>)")
    }
}

impl Account {
    pub(crate) fn id(self) -> mkx_record::history::SteamId {
        self.0
    }

    pub(crate) fn from_steam_id(id: u64) -> Option<Self> {
        mkx_record::history::SteamId::try_from(id)
            .ok()
            .map(|id| Self(id, 0))
    }

    pub(crate) fn unchanged(self, current: Option<Self>) -> bool {
        current == Some(self)
    }

    pub(crate) fn recording(self, steam: &Path, slot: &str) -> Option<PathBuf> {
        let digit = slot.strip_prefix("RecentRecording")?.as_bytes();
        if !matches!(digit, [b'0'..=b'9']) {
            return None;
        }
        let mut path = steam.to_owned();
        for part in [
            "userdata",
            &(self.id().get() as u32).to_string(),
            "307780",
            "remote",
            "user",
            slot,
        ] {
            path.push(part);
            // Do not follow a redirected slot or account folder into another profile.
            match path.symlink_metadata() {
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => continue,
                Err(_) => return None,
                Ok(md) => {
                    if md.is_symlink() {
                        return None;
                    }
                    #[cfg(windows)]
                    {
                        use std::os::windows::fs::MetadataExt;
                        use windows_sys::Win32::Storage::FileSystem::FILE_ATTRIBUTE_REPARSE_POINT;
                        if md.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
                            return None;
                        }
                    }
                }
            }
        }
        Some(path)
    }
}

/// Read the identity from the game's already initialized Steam context.
/// No separate initialization, login or shutdown.
#[cfg(windows)]
pub(crate) fn current() -> Option<Account> {
    static EPOCH: Epoch = Epoch(std::sync::atomic::AtomicU64::new(0));
    EPOCH.track(read_current())
}

/// A change and return to the same account between two save callbacks must
/// invalidate the claim too. Both the pipe worker and the callbacks sample it.
#[derive(Default)]
struct Epoch(std::sync::atomic::AtomicU64);

impl Epoch {
    fn track(&self, user: Option<Account>) -> Option<Account> {
        use std::sync::atomic::Ordering::Relaxed;
        let number = user.map_or(0, |a| a.id().get() as u32);
        let mut old = self.0.load(Relaxed);
        while old as u32 != number {
            let new = ((old >> 32).wrapping_add(1) << 32) | u64::from(number);
            match self.0.compare_exchange_weak(old, new, Relaxed, Relaxed) {
                Ok(_) => {
                    old = new;
                    break;
                }
                Err(observed) => old = observed,
            }
        }
        user.map(|a| Account(a.id(), (old >> 32) as u32))
    }
}

#[cfg(windows)]
fn read_current() -> Option<Account> {
    use windows_sys::Win32::System::LibraryLoader::{GetModuleHandleA, GetProcAddress};
    // SAFETY: the supported game imports this library for its entire lifetime.
    // SteamUser may still be null while the client is starting.
    unsafe {
        let module = GetModuleHandleA(c"steam_api64.dll".as_ptr().cast());
        if module.is_null() {
            return None;
        }
        let proc = GetProcAddress(module, c"SteamUser".as_ptr().cast())?;
        let user: unsafe extern "system" fn() -> *mut SteamUser = core::mem::transmute(proc);
        read_user(user())
    }
}

#[cfg(any(windows, test))]
#[repr(C)]
struct SteamUser {
    methods: *const UserMethods,
}

#[cfg(any(windows, test))]
#[repr(C)]
struct UserMethods {
    handle: usize,
    logged_on: usize,
    // SteamUser017, Microsoft x64 C++ ABI: CSteamID uses a result pointer.
    get_id: Option<unsafe extern "system" fn(*mut SteamUser, *mut u64) -> *mut u64>,
}

/// # Safety
/// The pointer must be null or a live SteamUser017 object.
#[cfg(any(windows, test))]
unsafe fn read_user(user: *mut SteamUser) -> Option<Account> {
    let mut id = 0;
    // SAFETY: caller supplies the game interface. Both pointers are checked
    // before use, and id is an aligned, writable CSteamID-sized buffer.
    unsafe {
        let get_id = user.as_ref()?.methods.as_ref()?.get_id?;
        let result = get_id(user, &mut id);
        if !core::ptr::eq(result, &id) {
            return None;
        }
    }
    Account::from_steam_id(id)
}

#[cfg(test)]
mod tests {
    use super::*;
    const BASE: u64 = 0x0110_0001_0000_0000;
    const SLOT: &str = "RecentRecording5";

    #[test]
    fn change_back_or_loss_of_identity_invalidates_an_ongoing_match() {
        let track = Epoch::default();
        let a = Account::from_steam_id(BASE + 7);
        let b = Account::from_steam_id(BASE + 42);
        assert!(track.track(None).is_none());
        let first = track.track(a).unwrap();
        assert!(first.unchanged(track.track(a)));
        assert!(!first.unchanged(track.track(b)));
        let back = track.track(a).unwrap();
        assert_ne!(first, back);
        assert_eq!(first.id(), back.id());
        assert!(!back.unchanged(track.track(None)));
        assert!(!back.unchanged(track.track(a)));
    }

    #[test]
    fn reject_invalid_users_and_slot_paths() {
        for id in [0, 7, BASE, 0x0170_0000_0000_0001, 0x0110_0002_0000_0001] {
            assert_eq!(Account::from_steam_id(id), None);
        }
        let account = Account::from_steam_id(BASE + 10).unwrap();
        for invalid in [
            "",
            "RecentRecording",
            "RecentRecording10",
            "RecentRecording5/other",
            "../RecentRecording0",
            r"RecentRecording5\x",
            "RecentRecording5:foo",
        ] {
            assert!(account.recording(Path::new("."), invalid).is_none());
        }
        assert!(!format!("{account:?}").contains("10"));
    }

    #[test]
    fn account_switch_and_identical_slots() {
        let dir = std::env::temp_dir().join(format!("MKX-account-test-{}", std::process::id()));
        std::fs::create_dir(&dir).unwrap();
        let a = Account::from_steam_id(BASE + 7).unwrap();
        let b = Account::from_steam_id(BASE + 42).unwrap();
        let pa = dir.join("userdata/7/307780/remote/user").join(SLOT);
        let pb = dir.join("userdata/42/307780/remote/user").join(SLOT);
        for (file, bytes) in [(&pa, b"aaaa"), (&pb, b"bbbb")] {
            std::fs::create_dir_all(file.parent().unwrap()).unwrap();
            std::fs::write(file, bytes).unwrap();
        }
        assert!(!a.unchanged(Some(b)));
        assert!(!a.unchanged(None));
        let read = |account: Account| std::fs::read(account.recording(&dir, SLOT).unwrap());
        for (active, expected) in [(a, b"aaaa"), (b, b"bbbb"), (a, b"aaaa")] {
            assert!(active.unchanged(Some(active)));
            assert_eq!(read(active).unwrap(), expected);
        }
        std::fs::remove_file(&pa).unwrap();
        assert!(read(a).is_err());
        assert_eq!(read(b).unwrap(), b"bbbb");
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn interface_and_missing_user() {
        unsafe extern "system" fn get_id(_: *mut SteamUser, out: *mut u64) -> *mut u64 {
            // SAFETY: read_user supplies a writable u64.
            unsafe { out.write(BASE + 42) };
            out
        }
        let methods = UserMethods {
            handle: 0,
            logged_on: 0,
            get_id: Some(get_id),
        };
        let mut user = SteamUser { methods: &methods };
        // SAFETY: the fixture and its methods remain live for both calls.
        unsafe {
            assert_eq!(read_user(core::ptr::null_mut()), None);
            assert_eq!(read_user(&mut user), Account::from_steam_id(BASE + 42));
        }
    }
}
