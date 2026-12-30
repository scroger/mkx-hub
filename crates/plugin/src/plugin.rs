//! Plugin entry point, hooks and the match session.
//!
//! Game callbacks check live capture permission and queue an [`Event`]. The rest
//! (finding the saved file, Steam names, writing the archive) happens on the
//! plugin thread.

use crate::{
    account::{self, Account},
    archive,
};
use core::ffi::c_void;
use mkx_game::{addr, calls, hook, session, version};
use mkx_log::{RecordingError, StartupIssue, StartupIssues, log};
use std::os::windows::io::OwnedHandle;
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;
use windows_sys::Win32::Foundation::{HMODULE, TRUE};
use windows_sys::Win32::System::LibraryLoader::{GetModuleFileNameW, GetModuleHandleW};
use windows_sys::Win32::System::SystemServices::DLL_PROCESS_ATTACH;
use windows_sys::core::BOOL;

/// Events reported by hooks on the game thread.
#[derive(Debug)]
enum Event {
    Score(ScoreTarget, mkx_record::match_data::LiveRounds),
    /// A match recording begins; Steam IDs of both slots (online matches).
    Started(
        session::MatchStart,
        [Option<String>; 2],
        bool,
        Option<Account>,
        bool,
    ),
    Round {
        snapshot: Option<calls::RoundSnapshot>,
        replay: bool,
        match_over: u32,
        series_over: u32,
    },
    /// The game queued the recording file `name` (`size` bytes after the header).
    Saving {
        name: String,
        size: u32,
        mode: Option<String>,
        account: Option<Account>,
    },
    /// The save of `name` finished with `result`/`progress` ((0, 0) = on disk).
    Saved {
        name: String,
        result: i32,
        progress: i32,
        account: Option<Account>,
    },
}

static EVENTS: OnceLock<Mutex<Sender<Event>>> = OnceLock::new();
static BASE: AtomicUsize = AtomicUsize::new(0);

fn emit(e: Event) {
    if let Some(tx) = EVENTS.get()
        && let Ok(tx) = tx.lock()
    {
        let _ = tx.send(e);
    }
}

// ---- hooks (game thread: short, never block) ----

// The original setting is never written. Only grant the native request to
// create this file. The game remains responsible for all other eligibility
// checks. A launcher closing mid-match still revokes publication of the MKXR.
extern "system" fn record_this_match(settings: usize) -> u32 {
    let base = BASE.load(Ordering::Relaxed);
    // SAFETY: the single checked call takes the game's settings as its this
    // pointer and returns an unsigned boolean on the supported x64 build.
    let original: unsafe extern "system" fn(usize) -> u32 =
        unsafe { std::mem::transmute(base + addr::RECORD_THIS_MATCH.target as usize) };
    // SAFETY: synchronous forward, unchanged argument and object lifetime.
    let native = unsafe { original(settings) };
    if native != 0 || !crate::ipc::is_connected() {
        return native;
    }
    // SAFETY: MK10 is preparing a recorder on the game thread. Use only its
    // current object. Reject ambiguous transitions and never retain pointers.
    unsafe {
        let Some(game) =
            calls::read::<usize>(base + addr::GAME_INFO_PTR as usize).filter(|g| *g != 0)
        else {
            return native;
        };
        if calls::read::<usize>(base + addr::FG_GAME_INFO_PTR as usize) != Some(game)
            || calls::read::<u32>(base + addr::PLAYBACK_RUNNING) != Some(0)
            || crate::playback::playing(base)
        {
            return native;
        }
        let mode = calls::read::<i32>(game + addr::FGI_GAME_MODE);
        let flags = calls::read::<u32>(game + addr::GAME_INFO_DEMO_FLAGS);
        let online = calls::read::<u32>(game + addr::GAME_INFO_ONLINE);
        u32::from(recording_override(mode, flags, online, |net| {
            account::current().is_some() && crate::ipc::recording_enabled(net)
        }))
    }
}

fn recording_override(
    mode: Option<i32>,
    flags: Option<u32>,
    online: Option<u32>,
    allowed: impl FnOnce(bool) -> bool,
) -> bool {
    matches!(mode, Some(0..))
        && mode != Some(2)
        && flags.is_some_and(|f| f & 1 == 0)
        && matches!(online, Some(0 | 1))
        && allowed(online == Some(1))
}

extern "system" fn on_recording_started(_: u64, _: u64, _: u64, _: u64) {
    let started = session::MatchStart::now();
    let base = BASE.load(Ordering::Relaxed);
    // SAFETY: called on the game thread of a supported build while the match is set up.
    let online = unsafe { calls::is_online(base) };
    // SAFETY: both slots are available during online match setup.
    let ids = unsafe {
        if online {
            calls::online_player_ids(base)
        } else {
            [None, None]
        }
    };
    // SAFETY: same supported match setup as the slot reads above.
    let clear = online && unsafe { calls::quitality_clear(base) };
    emit(Event::Started(
        started,
        ids,
        online,
        account::current(),
        clear,
    ));
}

/// A reopened launcher cannot authorize an old replay, even in the same folder.
#[derive(Clone, Debug)]
pub(crate) struct ScoreTarget {
    pub requested: session::MatchStart,
    pub recording: mkx_archive::PlaybackTarget,
}

pub(crate) fn save_score(target: ScoreTarget, rounds: mkx_record::match_data::LiveRounds) {
    emit(Event::Score(target, rounds));
}

extern "system" fn on_round(_: u64, match_over: u64, series_over: u64, _: u64) {
    let base = BASE.load(Ordering::Relaxed);
    // SAFETY: only installed on the supported build at the round-finish call.
    let snapshot = unsafe { calls::round_snapshot(base) };
    let replay = crate::playback::playing(base);
    if replay {
        crate::playback::round(
            base,
            snapshot.as_ref(),
            match_over as u32,
            series_over as u32,
        );
    }
    emit(Event::Round {
        snapshot,
        replay,
        match_over: match_over as u32,
        series_over: series_over as u32,
    });
}

extern "system" fn on_recording_saving(record: u64, _: u64, _: u64, _: u64) {
    let r = record as usize;
    // SAFETY: rcx is the `SaveDataRecord&` argument of PushSaveOperation.
    let (size, name) = unsafe {
        (
            calls::read::<u32>(r + addr::SAVE_RECORD_BUFFER_SIZE).unwrap_or(0),
            calls::read_cstr(
                r + addr::SAVE_RECORD_FILE_NAME,
                addr::SAVE_RECORD_FILE_NAME_MAX,
            ),
        )
    };
    // SAFETY: the save operation has the current slot and size on the game thread.
    let mode = unsafe { calls::recording_mode(BASE.load(Ordering::Relaxed), &name, size) };
    emit(Event::Saving {
        name,
        size,
        mode,
        account: account::current(),
    });
}

extern "system" fn on_recording_saved(result: u64, progress: u64, _: u64, _: u64) {
    let q = BASE.load(Ordering::Relaxed) + addr::LOAD_SAVE_QUEUE as usize;
    // SAFETY: GLoadSaveQueue is a global TArray {data, count, max}; its head is the
    // operation that just completed.
    let name = unsafe {
        let data = calls::read::<usize>(q).unwrap_or(0);
        let count = calls::read::<i32>(q + 8).unwrap_or(0);
        if data != 0 && count > 0 {
            calls::read_cstr(data + addr::QUEUED_FILE_NAME, 0x40)
        } else {
            String::new()
        }
    };
    emit(Event::Saved {
        name,
        result: result as i32,
        progress: progress as i32,
        account: account::current(),
    });
}

// ---- start-up ----

/// DLL entry point. Only spawns the start-up thread: almost nothing is allowed
/// under the loader lock.
#[unsafe(no_mangle)]
#[allow(non_snake_case)]
pub extern "system" fn DllMain(module: HMODULE, reason: u32, _reserved: *mut c_void) -> BOOL {
    if reason == DLL_PROCESS_ATTACH {
        let module = module as usize;
        // Failure to start the worker must not unwind through the DLL entry point.
        let _ = std::thread::Builder::new().spawn(move || start(module));
    }
    TRUE
}

pub(crate) fn module_path(module: usize) -> Option<PathBuf> {
    let mut buf = [0u16; 1024];
    // SAFETY: `buf` is a valid writable buffer of the given length.
    let n = unsafe { GetModuleFileNameW(module as HMODULE, buf.as_mut_ptr(), buf.len() as u32) };
    (n > 0 && (n as usize) < buf.len())
        .then(|| PathBuf::from(String::from_utf16_lossy(&buf[..n as usize])))
}

// A worker may request a normal tray launch. Only the live session published
// by the hub after its own preflight can authorize game integration.
fn wait_for_hub<T>(
    mut session: impl FnMut() -> Option<T>,
    mut wait: impl FnMut() -> bool,
) -> Option<T> {
    loop {
        if let Some(active) = session() {
            return Some(active);
        }
        if !wait() {
            return None;
        }
    }
}

fn start_companion(
    data: &std::path::Path,
    module: &std::path::Path,
    exe: &std::path::Path,
) -> Option<session::Session> {
    use mkx_game::{hub_start, mods};
    use std::io::Read;
    let mut raw = Vec::new();
    std::fs::File::open(data.join("settings.json"))
        .ok()?
        .take(1024 * 1024 + 1)
        .read_to_end(&mut raw)
        .ok()?;
    let grant = mkx_ipc::game_start_consent(&raw)?;
    let retail = exe.parent()?;
    if !exe.file_name()?.eq_ignore_ascii_case("MK10.exe")
        || !mods::local_plugins(retail).ok()?.is_empty()
        || !mods::matches_release(
            &retail.join("dinput8.dll"),
            mkx_log::loader::SIZE,
            mkx_log::loader::SHA256,
        )
        .ok()?
    {
        return None;
    }
    mods::check_libraries(retail).ok()?;
    version::verify(exe).ok()??;
    let _image_guard = if session::Desktop::reserved() {
        None
    } else {
        Some(hub_start::launch(&grant, retail, module).ok()?)
    };
    let deadline = std::time::Instant::now() + Duration::from_secs(10);
    wait_for_hub(
        || session::Session::current(data),
        || {
            if std::time::Instant::now() >= deadline {
                return false;
            }
            std::thread::sleep(Duration::from_millis(100));
            true
        },
    )
}

#[cfg(test)]
#[test]
fn background_start_requires_a_live_session_and_stops_waiting() {
    let mut remaining = 3;
    let none = wait_for_hub(
        || None::<u32>,
        || {
            remaining -= 1;
            remaining > 0
        },
    );
    assert_eq!(none, None);
    assert_eq!(remaining, 0);
    let mut attempts = 0;
    assert_eq!(
        wait_for_hub(
            || {
                attempts += 1;
                (attempts == 3).then_some(42)
            },
            || true
        ),
        Some(42)
    );
    assert_eq!(
        wait_for_hub(|| Some(7), || panic!("already active")),
        Some(7)
    );
}

fn start(module: usize) {
    let Some(module) = module_path(module) else {
        return;
    };
    let Some(dir) = module.parent().map(PathBuf::from) else {
        return;
    };
    let Ok(shared) = mkx_game::storage::data_root(&dir) else {
        return;
    };
    // A beta.1 updater can still be finishing its first supervised launch.
    let dir = if shared == dir || shared.exists() {
        shared
    } else {
        dir
    };
    let Some(exe) = module_path(0) else { return };
    let Some(approval) =
        session::Session::current(&dir).or_else(|| start_companion(&dir, &module, &exe))
    else {
        return;
    };
    let Some(retail) = exe.parent() else { return };
    let joint = approval.frame_lab();
    if mkx_game::mods::check_libraries(retail).is_err() {
        return;
    }
    #[cfg(feature = "mod-manager")]
    let approved_group = approval.reviewed_mods();
    #[cfg(not(feature = "mod-manager"))]
    let approved_group = false;
    if approved_group {
        #[cfg(feature = "mod-manager")]
        if !mkx_game::mods::mod_set(retail).is_ok_and(|set| approval.matches_mods(&set))
            || (joint && !mkx_game::mods::frame_lab(retail))
        {
            return;
        }
    } else if joint {
        if !mkx_game::mods::only_frame_lab(retail, mkx_log::loader::SIZE, mkx_log::loader::SHA256) {
            return;
        }
    } else if !mkx_game::mods::local_plugins(retail).is_ok_and(|plugins| plugins.is_empty()) {
        return;
    }
    #[cfg(feature = "in-game-overlay")]
    if joint {
        crate::lab::init(retail, approval);
    }
    let Ok(owner) = session::claim_game() else {
        return;
    };
    let _ = mkx_log::start(&dir, mkx_log::Component::Plugin);
    mkx_log::loader::refresh(Some(retail.join("dinput8.dll")), |_| {
        mkx_log::loader::Origin::Unknown
    });
    log!("plugin {} loaded", env!("CARGO_PKG_VERSION"));
    if std::panic::catch_unwind(|| run(&dir, &exe, owner)).is_err() {
        log!("internal error, plugin stopped");
    }
}

fn run(data_dir: &std::path::Path, exe: &std::path::Path, owner: OwnedHandle) {
    // SAFETY: null asks for the executable module of this process.
    let base = unsafe { GetModuleHandleW(core::ptr::null()) } as usize;
    if base == 0 {
        log!("game module unavailable — hooks not installed");
        return;
    }
    // SAFETY: the PE headers of a loaded module occupy its first page.
    let header = unsafe { core::slice::from_raw_parts(base as *const u8, 0x1000) };
    let Some(id) = version::exe_id(header) else {
        log!("this process is not a PE32+ image — nothing to do");
        return;
    };
    let Some(build) = version::find(id) else {
        log!(
            "unsupported game build (timestamp {:#x}, image size {:#x}) — hooks not installed",
            id.timestamp,
            id.size_of_image
        );
        return;
    };
    match version::verify(exe) {
        Ok(Some(verified)) if verified.id == build.id => (),
        Ok(_) => {
            log!("game executable mismatch — hooks not installed");
            return;
        }
        Err(e) => {
            log!(
                "game executable verification failed ({:?}) — hooks not installed",
                e.kind()
            );
            return;
        }
    }
    if session::Session::current(data_dir).is_none() {
        return;
    }
    // Rejected builds and expired sessions release their temporary claim.
    // From the first callback onward, ownership must outlive the worker.
    static OWNER: OnceLock<OwnedHandle> = OnceLock::new();
    if OWNER.set(owner).is_err() {
        return;
    }
    log!("game build: {}", build.name);
    crate::diagnostics::install(data_dir);
    let save_diagnostics = |issues: StartupIssues| {
        if issues
            .save(
                data_dir,
                mkx_ipc::PROTOCOL_VERSION,
                id.timestamp,
                id.size_of_image,
            )
            .is_err()
        {
            log!("could not save startup diagnostics");
        }
    };
    let mut issues = StartupIssues::default();
    BASE.store(base, Ordering::Relaxed);

    let settings = std::fs::read(data_dir.join("settings.json")).ok();
    if let Some(json) = &settings {
        // SAFETY: the exact supported game build and session were checked above.
        unsafe { crate::relay::start(base, json) };
    }
    if settings.as_deref().is_some_and(mkx_ipc::smooth_scenes) {
        // SAFETY: startup of the supported game, after build and session validation.
        match unsafe { hook::smooth_scenes(base) } {
            Ok(()) => log!("60 FPS menus and cinematics enabled"),
            Err(e) => {
                issues.record(StartupIssue::SmoothScenes);
                log!("60 FPS unavailable: {e}");
            }
        }
    }
    archive::load_config(data_dir);
    log!(
        "archive configured={}",
        !archive::archive_dir().as_os_str().is_empty()
    );

    let (tx, rx) = channel();
    let _ = EVENTS.set(Mutex::new(tx));

    // SAFETY: the build matches the address table; these sites are reached only
    // when a match is recorded and saved, long after start-up.
    let hooks = unsafe {
        [
            (
                "recording started",
                StartupIssue::RecordingStart,
                hook::redirect_call(base, addr::RECORDING_STARTED, on_recording_started),
            ),
            (
                "recording saving",
                StartupIssue::RecordingSave,
                hook::redirect_call(base, addr::RECORDING_SAVING, on_recording_saving),
            ),
            (
                "recording saved",
                StartupIssue::RecordingSaved,
                hook::redirect_lea_rcx(base, addr::RECORDING_SAVED, on_recording_saved),
            ),
        ]
    };
    for (name, issue, r) in &hooks {
        match r {
            Ok(()) => log!("hook installed: {name}"),
            Err(e) => {
                issues.record(*issue);
                log!("hook not installed ({name}): {e}");
            }
        }
    }
    if hooks.iter().any(|(_, _, r)| r.is_err()) {
        log!("archiving is off: not all hooks are installed");
        save_diagnostics(issues);
        return;
    }

    // SAFETY: startup after validating the exact game image and all storage
    // hooks. Other calls to ShouldRecordMatches retain their original target.
    if let Err(e) = unsafe {
        hook::replace_call(
            base,
            addr::RECORD_THIS_MATCH,
            record_this_match as *const () as usize,
        )
    } {
        log!("native recording preference unchanged: {e}");
        issues.record(StartupIssue::RecordingPreference);
    }
    // SAFETY: supported build; the frame hook only drains the plugin's job queue.
    match unsafe { hook::redirect_call(base, addr::FRAME_START, crate::frame::on_frame) } {
        Ok(()) => match crate::playback::install(base, &mut issues) {
            Ok(()) => {
                log!("hooks installed: game thread, rewatch, replay speed");
                #[cfg(feature = "replay-hud")]
                crate::hud::install(base, &mut issues);
            }
            Err(e) => {
                issues.record(StartupIssue::Playback);
                log!("replay is off: {e}");
            }
        },
        Err(e) => {
            issues.record(StartupIssue::GameThread);
            log!("replay is off: game thread hook: {e}");
        }
    }
    // SAFETY: supported build, before any fight. Diagnostics are optional.
    match unsafe { hook::redirect_call(base, addr::ROUND_FINISH, on_round) } {
        Ok(()) => log!("round diagnostics enabled"),
        Err(e) => {
            issues.record(StartupIssue::RoundResult);
            log!("round diagnostics unavailable: {e}");
        }
    }
    save_diagnostics(issues);
    crate::ipc::start(base, data_dir);
    serve(base, rx, data_dir);
}

// ---- match session (plugin thread) ----

/// Player names of a session, filled by a background lookup.
type Names = Arc<Mutex<[Option<String>; 2]>>;

struct Session {
    account: Option<Account>,
    key: mkx_record::history::MatchKey,
    grant: Option<session::RecordingGrant>,
    online: bool,
    ids: [Option<String>; 2],
    names: Names,
    lookup: Option<std::thread::JoinHandle<()>>,
}

impl Session {
    fn check_account(&mut self, current: Option<Account>) {
        if self.account.is_some_and(|a| !a.unchanged(current)) {
            // Keep the observed match but never read a slot or claim its owner
            // once the original account has become uncertain.
            self.account = None;
            self.grant = None;
        }
    }
    fn new(
        base: usize,
        account: Option<Account>,
        key: mkx_record::history::MatchKey,
        grant: Option<session::RecordingGrant>,
        online: bool,
        ids: [Option<String>; 2],
    ) -> Self {
        let names: Names = Arc::default();
        let lookup = ids.iter().any(Option::is_some).then(|| {
            let (ids, names) = (ids.clone(), names.clone());
            std::thread::spawn(move || lookup_names(base, &ids, &names))
        });
        Self {
            account,
            key,
            grant,
            online,
            ids,
            names,
            lookup,
        }
    }

    /// Waits for the name lookup (bounded) and returns the players.
    fn players(mut self) -> [mkx_record::Player; 2] {
        if let Some(h) = self.lookup.take() {
            let _ = h.join();
        }
        let names = self.names.lock().map(|n| n.clone()).unwrap_or_default();
        [0, 1].map(|i| mkx_record::Player {
            name: names[i].clone(),
            steam_id: self.ids[i].clone(),
        })
    }
}

/// Asks Steam for persona names; Steam may need a few seconds to fetch them.
fn lookup_names(base: usize, ids: &[Option<String>; 2], names: &Names) {
    for _ in 0..15 {
        let mut done = true;
        for (i, id) in ids.iter().enumerate() {
            let Some(id) = id.as_deref().and_then(|s| s.parse::<u64>().ok()) else {
                continue;
            };
            if names.lock().map(|n| n[i].is_some()).unwrap_or(true) {
                continue;
            }
            // SAFETY: Steam is initialised in a running game; the call only reads
            // Steam's cached user information.
            match unsafe { calls::steam_persona_name(base, id) } {
                Some(n) => {
                    if let Ok(mut v) = names.lock() {
                        v[i] = Some(n);
                    }
                }
                None => done = false,
            }
        }
        if done {
            return;
        }
        std::thread::sleep(Duration::from_secs(1));
    }
}

fn recording_failed(dir: &std::path::Path, issue: RecordingError) {
    let folder = (issue == RecordingError::ArchiveWrite).then(archive::archive_dir);
    recording_failed_at(dir, issue, folder.as_deref());
}

fn recording_failed_at(
    dir: &std::path::Path,
    issue: RecordingError,
    path: Option<&std::path::Path>,
) {
    let report_saved = issue.save_at(dir, path).is_ok();
    crate::ipc::send(mkx_ipc::Event::RecordingFailed { report_saved });
}

/// The recording is decoded on this worker even when only a summary is wanted.
/// A failed save or missing Steam account must never trigger a slot search.
fn finish_match(
    dir: &std::path::Path,
    name: String,
    size: Option<u32>,
    session: Session,
    data: Option<mkx_record::match_data::MatchData>,
) {
    let dir = dir.to_owned();
    let saved = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |time| time.as_secs() as i64);
    std::thread::spawn(move || {
        let key = session.key;
        let active = || session::Session::active(key.session);
        let grant = session.grant;
        let allowed = || grant.is_some_and(|g| g.valid());
        if !active() {
            return;
        }
        let raw = size
            .zip(session.account)
            .and_then(|(size, account)| archive::read_slot(account, &name, size).ok());
        if !active() {
            return;
        }
        let owner = session.account.filter(|_| session.online).map(Account::id);
        let file = archive::summary(name, raw, session.players(), data, saved);
        if !active() {
            return;
        }
        let capture = (!file.game.is_empty()).then(|| mkx_archive::Capture::new(&file));
        if let Some(data) = &file.match_data
            && data.supported_match()
        {
            crate::ipc::observe(mkx_record::history::Observation {
                owner: owner.filter(|id| id.side(&file.meta.players).is_some()),
                key,
                meta: file.meta.clone(),
                mtch: data.bytes().to_vec(),
                fingerprint: capture.as_ref().map(mkx_archive::Capture::fingerprint),
            });
        }
        if !allowed() {
            return;
        }
        let Some(capture) = capture else {
            recording_failed(
                &dir,
                if size.is_some() {
                    RecordingError::ReadSlot
                } else {
                    RecordingError::GameSave
                },
            );
            return;
        };
        match archive::store(&capture, &file.meta.info, allowed) {
            Ok(path) => {
                log!("recording archived");
                crate::ipc::send(mkx_ipc::Event::Archived {
                    path: path.display().to_string(),
                });
            }
            Err(_) if allowed() => {
                log!("not archived: storage failed");
                recording_failed(&dir, RecordingError::ArchiveWrite);
            }
            Err(_) => {}
        }
    });
}

fn serve(base: usize, rx: Receiver<Event>, dir: &std::path::Path) {
    let mut current: Option<Session> = None;
    let mut quitality_armed = false;
    let mut rounds = mkx_record::match_data::LiveRounds::default();

    let mut saving: Option<(
        String,
        u32,
        Session,
        Option<mkx_record::match_data::MatchData>,
    )> = None;
    for event in rx {
        match event {
            Event::Score(target, rounds) => {
                let active =
                    || crate::ipc::is_connected() && target.requested.observation(dir).is_some();
                let destination = target.recording.destination().to_owned();
                match target.recording.save(rounds, |folder| {
                    active() && archive::archive_dir() == folder
                }) {
                    Ok(true) => {
                        log!("replay score updated");
                        crate::ipc::send(mkx_ipc::Event::ScoreUpdated);
                    }
                    Ok(false) => log!("replay score unchanged or no matching archive file"),
                    Err(_) => {
                        log!("replay score not saved");
                        if active() {
                            recording_failed_at(
                                dir,
                                RecordingError::ScoreWrite,
                                Some(&destination),
                            );
                        }
                    }
                }
            }
            Event::Round {
                snapshot,
                replay,
                match_over,
                series_over,
            } => {
                log!(
                    "round: playback={replay} match_over={match_over} series_over={series_over} {snapshot:?}"
                );
                if replay
                    || snapshot
                        .as_ref()
                        .is_some_and(|s| s.playback_header || s.mode == 2)
                {
                    current = None;
                    continue;
                }
                let Some(session) = current.as_ref() else {
                    continue;
                };
                if let Some(s) = snapshot
                    && s.mode == 1
                    && let Some((side, wins)) =
                        s.confirmed(match_over, series_over, &mut quitality_armed)
                {
                    if s.quitality_started && session.online {
                        rounds.observe_quitality(s.number, side, wins);
                    } else {
                        rounds.observe(s.number, side, wins, match_over == 1);
                    }
                } else {
                    rounds.invalidate();
                }
            }
            Event::Started(started, ids, online, account, clear) => {
                quitality_armed = clear;
                rounds = Default::default();
                current = None;
                let Some((id, start)) = started.observation(dir) else {
                    continue;
                };
                let key = mkx_record::history::MatchKey { session: id, start };
                let grant = account.and_then(|_| started.grant(dir, online));
                log!("match observation started; online={online}");
                current = Some(Session::new(base, account, key, grant, online, ids));
            }
            Event::Saving {
                name,
                size,
                mode,
                account,
            } => {
                let Some(mut session) = current.take() else {
                    continue;
                };
                session.check_account(account);
                if !session::Session::active(session.key.session) {
                    continue;
                }
                if !name
                    .strip_prefix("RecentRecording")
                    .is_some_and(|n| matches!(n.as_bytes(), [b'0'..=b'9']))
                {
                    continue;
                }
                let data =
                    std::mem::take(&mut rounds).finish(Some(session.online), mode.as_deref());
                if !data.as_ref().is_some_and(|d| d.supported_match()) {
                    // Unknown modes may still be archived under an explicit file grant.
                    if mode
                        .as_deref()
                        .is_some_and(|m| matches!(m, "GM_MATCH_REPLAY" | "GM_TRAINING" | "GM_DEMO"))
                        || !session.grant.is_some_and(|g| g.valid())
                    {
                        continue;
                    }
                }
                log!("recording mode: {}", mode.as_deref().unwrap_or("unknown"));
                if let Some(winner) = data.as_ref().and_then(|d| d.quitality_winner()) {
                    log!("archive Quitality: P{winner}");
                }
                log!(
                    "archive result: {:?}",
                    data.as_ref().and_then(|d| d.result())
                );
                if let Some((slot, _, mut prior, info)) = saving.take() {
                    // A later operation replaced an unfinished save. Do not read a reused slot.
                    prior.check_account(account);
                    finish_match(dir, slot, None, prior, info);
                }
                saving = Some((name, size, session, data));
            }
            Event::Saved {
                name,
                result,
                progress,
                account,
            } => {
                if !saving.as_ref().is_some_and(|(slot, ..)| *slot == name)
                    || (result == 0 && progress != 0)
                {
                    continue;
                }
                let Some((_, size, mut session, data)) = saving.take() else {
                    continue;
                };
                session.check_account(account);
                if !session::Session::active(session.key.session) {
                    continue;
                }
                finish_match(dir, name, (result == 0).then_some(size), session, data);
            }
        }
    }
}

#[cfg(test)]
pub(crate) fn simulate_failed_save(dir: &std::path::Path) {
    // No Steam API or game memory. Exercise the worker with no recording grant,
    // a known final score and an unavailable save slot.
    let (tx, rx) = channel();
    tx.send(Event::Started(
        session::MatchStart::now(),
        [None, None],
        false,
        None,
        false,
    ))
    .unwrap();
    for number in [1, 2] {
        tx.send(Event::Round {
            snapshot: Some(calls::RoundSnapshot {
                number,
                condition: 1,
                winner: "P1",
                wins: [Some(number), Some(0)],
                mode: 1,
                playback_header: false,
                quitality_started: false,
            }),
            replay: false,
            match_over: u32::from(number == 2),
            series_over: u32::from(number == 2),
        })
        .unwrap();
    }
    tx.send(Event::Saving {
        name: "RecentRecording0".into(),
        size: 123,
        mode: Some("GM_MULTI_VERSUS_OFF".into()),
        account: None,
    })
    .unwrap();
    tx.send(Event::Saved {
        name: "RecentRecording0".into(),
        result: 1,
        progress: 0,
        account: None,
    })
    .unwrap();
    drop(tx);
    serve(0, rx, dir);
}

#[cfg(test)]
mod recording_tests {
    use super::*;
    #[test]
    fn native_opt_out_is_overridden_only_for_an_authorized_match() {
        for online in [0, 1] {
            let permits = |on| recording_override(Some(1), Some(0), Some(online), on);
            assert!(permits(|net| net == (online == 1)));
            assert!(!recording_override(Some(1), Some(0), Some(online), |_| {
                false
            }));
            assert_eq!(
                recording_override(Some(1), Some(0), Some(online), |net| net),
                online == 1
            );
        }
        for (mode, flags, online) in [
            (None, Some(0), Some(0)),
            (Some(-1), Some(0), Some(1)),
            (Some(2), Some(0), Some(0)),
            (Some(1), Some(1), Some(0)),
            (Some(1), None, Some(0)),
            (Some(1), Some(0), None),
            (Some(1), Some(0), Some(2)),
        ] {
            assert!(!recording_override(mode, flags, online, |_| panic!(
                "ineligible"
            )));
        }
    }
}
