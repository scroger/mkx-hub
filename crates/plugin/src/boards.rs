//! Read only the current player through the Steam context owned by MK10.
//! Called on the event worker, never from a game or drawing callback.
use crate::account::{self, Account};
use mkx_game::{
    leaderboards::{Collection, Entry, Source},
    session::Session,
};
use mkx_ipc::Event;
use mkx_record::{career::boards::Board, history::SteamId};
use std::{
    ffi::{CString, c_char, c_void},
    num::NonZeroU64,
    task::Poll,
    time::{Duration, Instant},
};

type Ptr = *mut c_void;
type Accessor = unsafe extern "system" fn() -> Ptr;

// SteamUserStats011 and SteamUtils007, Microsoft x64 ABI. Keep the two
// interfaces separate and expose only the methods used for reading.
#[repr(C)]
struct Stats {
    before_find: [usize; 23],
    find: Option<unsafe extern "system" fn(Ptr, *const c_char) -> u64>,
    properties: [usize; 4],
    download: Option<unsafe extern "system" fn(Ptr, u64, i32, i32, i32) -> u64>,
    for_users: usize,
    entry: Option<unsafe extern "system" fn(Ptr, u64, i32, *mut Row, *mut i32, i32) -> u8>,
}

#[repr(C)]
struct Utils {
    before_app: [usize; 9],
    app: Option<unsafe extern "system" fn(Ptr) -> u32>,
    overlay: usize,
    complete: Option<unsafe extern "system" fn(Ptr, u64, *mut u8) -> u8>,
    failure: usize,
    result: Option<unsafe extern "system" fn(Ptr, u64, Ptr, i32, i32, *mut u8) -> u8>,
}

#[repr(C)]
#[derive(Default)]
struct Found {
    board: u64,
    found: u8,
}

#[repr(C)]
#[derive(Default)]
struct Downloaded {
    board: u64,
    entries: u64,
    count: i32,
}

#[repr(C)]
#[derive(Default)]
struct Row {
    user: u64,
    rank: i32,
    score: i32,
    details: i32,
    ugc: u64,
}

const _: () = {
    assert!(size_of::<Found>() == 16);
    assert!(size_of::<Downloaded>() == 24);
    assert!(size_of::<Row>() == 32);
    assert!(std::mem::offset_of!(Stats, download) == 0xe0);
    assert!(std::mem::offset_of!(Stats, entry) == 0xf0);
};

struct Api {
    stats: Accessor,
    utils: Accessor,
}

impl Api {
    fn loaded() -> Option<Self> {
        use windows_sys::Win32::System::LibraryLoader::{GetModuleHandleA, GetProcAddress};
        // SAFETY: NUL-terminated constant. MK10 statically imports this module.
        let module = unsafe { GetModuleHandleA(c"steam_api64.dll".as_ptr().cast()) };
        if module.is_null()
            || !mkx_game::version::supported_steam_api(&crate::plugin::module_path(
                module as usize,
            )?)
        {
            return None;
        }
        // SAFETY: both verified exports take no arguments and return a borrowed
        // interface pointer. The module stays loaded throughout game execution.
        unsafe {
            Some(Self {
                stats: std::mem::transmute::<unsafe extern "system" fn() -> isize, Accessor>(
                    GetProcAddress(module, c"SteamUserStats".as_ptr().cast())?,
                ),
                utils: std::mem::transmute::<unsafe extern "system" fn() -> isize, Accessor>(
                    GetProcAddress(module, c"SteamUtils".as_ptr().cast())?,
                ),
            })
        }
    }

    fn borrow(&self, active: impl Fn() -> bool) -> Option<Reader<'_, impl Fn() -> bool>> {
        // SAFETY: these getters come from the verified library. Don't retain a
        // pointer across polls, and allow either interface to be unavailable.
        unsafe {
            let utils = (self.utils)();
            let u = utils.cast::<*const Utils>().as_ref()?.as_ref()?;
            if u.app?(utils) != 307780 {
                return None;
            }
            let stats = (self.stats)();
            let s = stats.cast::<*const Stats>().as_ref()?.as_ref()?;
            Some(Reader {
                stats,
                utils,
                s,
                u,
                active,
            })
        }
    }
}

struct Reader<'a, F> {
    stats: Ptr,
    utils: Ptr,
    s: &'a Stats,
    u: &'a Utils,
    active: F,
}

/// # Safety
/// Implement only for a matching SDK callback layout accepting all bit patterns.
unsafe trait Callback: Default {
    const ID: i32;
}

// SAFETY: LeaderboardFindResult_t has only integer fields, with the size checked above.
unsafe impl Callback for Found {
    const ID: i32 = 1104;
}

// SAFETY: LeaderboardScoresDownloaded_t has the checked C layout and only integer fields.
unsafe impl Callback for Downloaded {
    const ID: i32 = 1105;
}

impl<F> Reader<'_, F> {
    fn result<T: Callback>(&self, call: NonZeroU64) -> Poll<Option<T>> {
        let mut failed = 0u8;
        let (Some(complete), Some(result)) = (self.u.complete, self.u.result) else {
            return Poll::Ready(None);
        };
        // SAFETY: both pointers are valid for this poll. The private callers
        // supply the matching C layout and callback number for our own handle.
        unsafe {
            let done = complete(self.utils, call.get(), &mut failed);
            if failed != 0 {
                return Poll::Ready(None);
            }
            if done == 0 {
                return Poll::Pending;
            }
            let mut out = T::default();
            let ok = result(
                self.utils,
                call.get(),
                std::ptr::from_mut(&mut out).cast(),
                size_of::<T>() as i32,
                T::ID,
                &mut failed,
            );
            Poll::Ready((ok == 1 && failed == 0).then_some(out))
        }
    }
}

impl<F: Fn() -> bool> Source for Reader<'_, F> {
    fn active(&self, _: SteamId) -> bool {
        (self.active)()
    }

    fn find(&mut self, board: Board) -> Option<NonZeroU64> {
        let name = CString::new(board.name()).ok()?;
        // SAFETY: verified method and live C string for this synchronous call.
        NonZeroU64::new(unsafe { self.s.find?(self.stats, name.as_ptr()) })
    }

    fn found(&mut self, call: NonZeroU64) -> Poll<Option<NonZeroU64>> {
        self.result::<Found>(call).map(|result| {
            let found = result?;
            NonZeroU64::new(found.board).filter(|_| found.found == 1)
        })
    }

    fn download_self(&mut self, handle: NonZeroU64) -> Option<NonZeroU64> {
        // SAFETY: GlobalAroundUser with no preceding or following entries.
        // Leave the game's DownloadLeaderboardEntriesForUsers slot alone.
        NonZeroU64::new(unsafe { self.s.download?(self.stats, handle.get(), 1, 0, 0) })
    }

    fn downloaded(&mut self, call: NonZeroU64, handle: NonZeroU64) -> Poll<Option<Entry>> {
        self.result::<Downloaded>(call).map(|result| {
            let reply = result?;
            if reply.board != handle.get() || reply.entries == 0 || reply.count != 1 {
                return None;
            }
            let mut row = Row::default();
            let mut details = [0; 14];
            // SAFETY: index zero is the only requested entry. Both output buffers
            // match the ABI and the capacity passed is in i32 elements.
            let ok = unsafe {
                self.s.entry?(
                    self.stats,
                    reply.entries,
                    0,
                    &mut row,
                    details.as_mut_ptr(),
                    details.len() as i32,
                )
            };
            if ok != 1 || row.details != details.len() as i32 {
                return None;
            }
            Some(Entry {
                owner: SteamId::try_from(row.user).ok()?,
                rank: row.rank,
                details,
            })
        })
    }
}

/// One batch per confirmed account and connection. A later name update
/// neither restarts the requests nor invalidates an in-flight reply.
#[derive(Default)]
pub(crate) struct Feed {
    confirmed: Option<([u8; 16], Account)>,
    pending: Option<(Api, Collection, Instant)>,
}

impl Feed {
    pub(crate) fn profile(&mut self, event: &Event) {
        let Event::Profile { session, profile } = event else {
            return;
        };
        let identity = profile.as_ref().and_then(|profile| {
            let user = account::current()?;
            (profile.id == user.id()).then_some((*session, user))
        });
        if identity == self.confirmed {
            return;
        }
        self.confirmed = identity;
        self.pending = identity.and_then(|(_, user)| {
            let api = Api::loaded()?;
            let start = Instant::now() + Duration::from_secs(2);
            Some((api, Collection::new(user.id(), start), start))
        });
    }

    pub(crate) fn interval(&self) -> Duration {
        if self.pending.is_some() {
            Duration::from_millis(125)
        } else {
            Duration::from_secs(1)
        }
    }

    pub(crate) fn poll(&mut self) -> Option<Event> {
        let (session, owner) = self.confirmed?;
        let (api, batch, next) = self.pending.as_mut()?;
        let now = Instant::now();
        if now < *next {
            return None;
        }
        *next = now + Duration::from_millis(100);
        let active = || owner.unchanged(account::current());
        let reply = if Session::active(session)
            && let Some(mut reader) = api.borrow(active)
        {
            batch.poll(&mut reader, now)
        } else {
            Poll::Ready(None)
        };
        let Poll::Ready(rows) = reply else {
            return None;
        };
        self.pending = None;
        let readings = rows?;
        (Session::active(session) && active() && !readings.rows().is_empty())
            .then_some(Event::Leaderboards { session, readings })
    }
}

#[cfg(test)]
mod tests;
