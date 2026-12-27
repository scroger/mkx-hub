//! MK10.exe internals: supported executable version, address table, hooks and
//! calls on the game thread. Used by the plugin inside the game process.
//!
//! Addresses are relative to the image base (RVA): the game is loaded with ASLR,
//! so the real address is `module base + RVA`.

pub mod addr;
pub mod install;
pub mod leaderboards;
pub mod round;
pub mod version;

#[cfg(feature = "replay-hud")]
pub mod badge;

#[cfg(windows)]
pub mod calls;
#[cfg(windows)]
pub mod history_key;
#[cfg(windows)]
pub mod hook;
#[cfg(windows)]
pub mod hub_start;

#[cfg(windows)]
pub mod session;
#[cfg(windows)]
pub mod storage;

#[cfg(windows)]
pub mod mods;

#[cfg(windows)]
pub mod window;

#[cfg(all(windows, feature = "replay-hud"))]
pub mod hud;
