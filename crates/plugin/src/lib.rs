//! Game plugin, loaded by MK10.exe through Ultimate ASI Loader as `MKX-Hub.asi`.
//!
//! The build produces `mkx_hub_plugin.dll`; packaging renames it to `MKX-Hub.asi`.
//! Start-up happens on a separate thread (never inside `DllMain`): check the game
//! build, install hooks, then log what the game reports to `logs\plugin.log` next
//! to the plugin.

#[cfg(any(windows, test))]
mod account;
#[cfg(any(windows, test))]
mod advantage;
#[cfg(windows)]
mod archive;
#[cfg(windows)]
mod boards;
#[cfg(any(windows, test))]
mod combo;
#[cfg(windows)]
mod damage;
#[cfg(windows)]
mod diagnostics;
#[cfg(any(all(windows, feature = "replay-hud"), test))]
mod fade;
#[cfg(any(windows, test))]
mod frame;
#[cfg(all(windows, feature = "replay-hud"))]
mod hud;
#[cfg(windows)]
mod ipc;
#[cfg(all(windows, feature = "in-game-overlay"))]
mod lab;
#[cfg(any(windows, test))]
mod labels;
#[cfg(any(all(windows, feature = "in-game-overlay"), test))]
mod overlay;
#[cfg(any(windows, test))]
mod pause;
#[cfg(windows)]
mod playback;
#[cfg(windows)]
mod plugin;
#[cfg(any(windows, test))]
mod readiness;
#[cfg(windows)]
mod relay;
#[cfg(any(windows, test))]
mod speed;

#[cfg(windows)]
pub use plugin::DllMain;

#[cfg(all(test, windows))]
static TEST_DESKTOP: std::sync::Mutex<()> = std::sync::Mutex::new(());
