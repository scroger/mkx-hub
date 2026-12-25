//! Named pipes to the launcher (protocol in `mkx_ipc`).
//!
//! * command pipe: one request line → one reply line per connection;
//! * event pipe: the launcher stays connected and receives event lines.
//!
//! Pipes accept local clients only and use the default security of the user's
//! session (only this user and administrators can write to them).

use mkx_ipc::{
    COMMAND_PIPE, Command, EVENT_PIPE, Event, PROTOCOL_VERSION, Reply, from_line, to_line,
};
use mkx_log::log;
use std::fs::File;
use std::io::{BufRead, BufReader, Write};
use std::os::windows::io::FromRawHandle;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::mpsc::{RecvTimeoutError, SyncSender, sync_channel};
use std::time::Duration;
use windows_sys::Win32::Foundation::{ERROR_PIPE_CONNECTED, GetLastError, INVALID_HANDLE_VALUE};
use windows_sys::Win32::Storage::FileSystem::{PIPE_ACCESS_DUPLEX, PIPE_ACCESS_OUTBOUND};
use windows_sys::Win32::System::Pipes::{
    ConnectNamedPipe, CreateNamedPipeW, PIPE_READMODE_BYTE, PIPE_REJECT_REMOTE_CLIENTS,
    PIPE_TYPE_BYTE, PIPE_WAIT,
};

#[cfg(feature = "in-game-overlay")]
pub(crate) static LAUNCHER_PID: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);

use mkx_record::history::{MatchKey, Observation};
use std::collections::VecDeque;
use std::time::Instant;

#[derive(Default)]
struct Pending {
    entries: VecDeque<Observation>,
    sent: Option<(usize, Instant)>,
}

impl Pending {
    fn enqueue(&mut self, event: Observation) -> bool {
        if self.entries.iter().any(|e| e.key == event.key) {
            return true;
        }
        if self.entries.len() >= 128 {
            return false;
        }
        self.entries.push_back(event);
        true
    }

    fn ack(&mut self, key: MatchKey) -> bool {
        if !self.entries.front().is_some_and(|e| e.key == key) {
            return false;
        }
        self.entries.pop_front();
        self.sent = None;
        true
    }

    fn next(&mut self, client: u32, connection: usize) -> Option<Event> {
        let first = self.entries.front()?;
        if u128::from_le_bytes(first.key.session) as u32 != client
            || self.sent.is_some_and(|(id, time)| {
                id == connection && time.elapsed() < Duration::from_secs(2)
            })
        {
            return None;
        }
        self.sent = Some((connection, Instant::now()));
        Some(Event::History {
            observation: Box::new(first.clone()),
        })
    }

    fn prune(&mut self) {
        while let Some(event) = self.entries.front() {
            if mkx_game::session::Session::active(event.key.session) {
                break;
            }
            self.entries.pop_front();
            self.sent = None;
        }
    }
}

static HISTORY: std::sync::LazyLock<Mutex<Pending>> = std::sync::LazyLock::new(Default::default);

/// Only hold summaries in memory. An expired session must never reach another launcher.
pub(crate) fn observe(event: Observation) {
    if event.checked_data().is_none() {
        log!("invalid history summary");
        return;
    }
    let Ok(mut queue) = HISTORY.lock() else {
        return;
    };
    queue.prune();
    if !queue.enqueue(event) {
        log!("history queue full");
    }
}

fn history_event(client: u32) -> Option<Event> {
    let mut queue = HISTORY.lock().ok()?;
    if queue.entries.is_empty() {
        return None;
    }
    queue.prune();
    queue.next(client, listener())
}

static EVENTS: Mutex<Option<SyncSender<Event>>> = Mutex::new(None);
// Only the event connection has a verified launcher PID. Never read a
// file, wait for a worker or ask the launcher to reply from a game callback.
static CAPTURE_SESSION: Mutex<Option<[u8; 16]>> = Mutex::new(None);

pub(crate) fn recording_enabled(online: bool) -> bool {
    if !is_connected() {
        return false;
    }
    let snapshot = CAPTURE_SESSION.try_lock().ok().and_then(|v| *v);
    snapshot.is_some_and(|id| mkx_game::session::Session::recording_enabled(id, online))
}

static CONNECTED: AtomicBool = AtomicBool::new(false);

pub(crate) fn is_connected() -> bool {
    CONNECTED.load(Ordering::Acquire)
}

// Only a still-pending job may report its current state to a new listener.
static LISTENER: AtomicUsize = AtomicUsize::new(0);

pub(crate) fn listener() -> usize {
    LISTENER.load(Ordering::Acquire)
}

/// Sends an event to the launcher if it is connected (dropped otherwise).
pub(crate) fn send(e: Event) {
    if let Ok(tx) = EVENTS.lock()
        && let Some(tx) = tx.as_ref()
    {
        let _ = tx.try_send(e);
    }
}

/// Never wait for the pipe or its producer lock on the presentation thread.
#[cfg(feature = "replay-hud")]
pub(crate) fn try_graphics(e: Event) {
    if let Ok(tx) = EVENTS.try_lock()
        && let Some(tx) = tx.as_ref()
    {
        let _ = tx.try_send(e);
    }
}

/// Creates one instance of a pipe and waits for a client.
fn accept(name: &str, access: u32) -> Option<File> {
    let wide: Vec<u16> = name.encode_utf16().chain(Some(0)).collect();
    // SAFETY: valid NUL-terminated name; default security; blocking byte pipe.
    let h = unsafe {
        CreateNamedPipeW(
            wide.as_ptr(),
            access,
            PIPE_TYPE_BYTE | PIPE_READMODE_BYTE | PIPE_WAIT | PIPE_REJECT_REMOTE_CLIENTS,
            1,
            64 * 1024,
            64 * 1024,
            0,
            core::ptr::null(),
        )
    };
    if h == INVALID_HANDLE_VALUE {
        return None;
    }
    // SAFETY: `h` is a valid pipe handle; blocking connect.
    let ok = unsafe { ConnectNamedPipe(h, core::ptr::null_mut()) } != 0
        || unsafe { GetLastError() } == ERROR_PIPE_CONNECTED;
    // SAFETY: we own `h`; File closes it on drop.
    let file = unsafe { File::from_raw_handle(h as _) };
    ok.then_some(file)
}

fn handle(cmd: Command) -> Reply {
    match cmd {
        Command::HistoryAck { key } => {
            if HISTORY.lock().is_ok_and(|mut q| q.ack(key)) {
                Reply::Ok
            } else {
                Reply::Expired
            }
        }
        Command::OverlayChanged { session } => {
            #[cfg(feature = "in-game-overlay")]
            if session == listener() && is_connected() {
                crate::overlay::panel::changed();
                return Reply::Ok;
            }
            #[cfg(not(feature = "in-game-overlay"))]
            let _ = session;
            Reply::Expired
        }
        Command::OverlayPage { page } => {
            #[cfg(feature = "in-game-overlay")]
            if page.session == listener()
                && is_connected()
                && crate::overlay::archive::deliver(*page)
            {
                return Reply::Ok;
            }
            #[cfg(not(feature = "in-game-overlay"))]
            let _ = page;
            Reply::Expired
        }
        Command::Hello { protocol } => {
            if protocol != PROTOCOL_VERSION {
                log!("incompatible launcher protocol {protocol}");
                return Reply::Error {
                    message: format!(
                        "Unsupported protocol {protocol}, expected {PROTOCOL_VERSION}"
                    ),
                };
            }
            Reply::Hello {
                protocol: PROTOCOL_VERSION,
                plugin: env!("CARGO_PKG_VERSION").to_string(),
                game_supported: true,
            }
        }
        Command::CheckPlay { request, cancel } => crate::frame::check(request, cancel),
        Command::QueuePlay { request: 0, .. } => Reply::Expired,
        Command::QueuePlay {
            request,
            path,
            english,
            overlay_serial,
        } => play(path, english, request, overlay_serial),
        Command::Play { path, english } => play(path, english, 0, None),
        Command::SetSpeedKeys {
            english,
            keys,
            pause_keys,
            hud,
            overlay,
        } => {
            if let Some(english) = english {
                mkx_locale::set_english(english);
            }
            #[cfg(feature = "in-game-overlay")]
            crate::overlay::live::configure(overlay);
            #[cfg(not(feature = "in-game-overlay"))]
            let _ = overlay;
            mkx_log::environment::preferences(!overlay.disabled, !overlay.native_fps);
            crate::damage::restore_backdrop(overlay.backdrop);
            crate::advantage::set_keys(hud);
            crate::speed::set(mkx_ipc::PlaybackKeys::new(keys, pause_keys));
            Reply::Ok
        }
        Command::CancelPlay => {
            crate::frame::check(0, true);
            Reply::Ok
        }

        Command::SetArchiveDir { path } => {
            match crate::archive::set_archive_dir(path.clone().into()) {
                Ok(()) => {
                    log!("archive folder updated");
                    Reply::Ok
                }
                Err(message) => Reply::Error { message },
            }
        }
    }
}

fn play(path: String, english: bool, request: u64, overlay_serial: Option<u64>) -> Reply {
    mkx_locale::set_english(english);
    let requested = mkx_game::session::MatchStart::now();
    let result = mkx_record::Replay::read_bytes(path.as_ref()).and_then(|raw| {
        let replay = mkx_record::Replay::parse(&raw)?;
        let target =
            mkx_archive::PlaybackTarget::new(crate::archive::archive_dir(), path.as_ref(), &raw)
                .map(|recording| crate::plugin::ScoreTarget {
                    requested,
                    recording,
                });
        crate::playback::start(
            replay,
            request,
            target,
            overlay_serial,
            mkx_ipc::overlay::file_key(path.as_ref()),
        )
    });
    match result {
        Ok(()) => {
            mkx_game::window::focus_game(std::process::id());
            log!("launcher: play requested");
            Reply::Ok
        }
        Err(message) => {
            log!("launcher: playback request failed");
            Reply::Error { message }
        }
    }
}

fn command_server(name: &str) {
    loop {
        let Some(pipe) = accept(name, PIPE_ACCESS_DUPLEX) else {
            std::thread::sleep(Duration::from_millis(250));
            continue;
        };
        let mut line = String::new();
        let mut reader = BufReader::new(&pipe);
        if reader.read_line(&mut line).is_ok() && !line.is_empty() {
            let reply = match from_line::<Command>(&line) {
                Ok(cmd) => handle(cmd),
                Err(e) => Reply::Error {
                    message: format!("bad command: {e}"),
                },
            };
            let _ = (&pipe).write_all(to_line(&reply).as_bytes());
            let _ = (&pipe).flush();
        }
        // dropping the handle disconnects the client; next loop creates a new instance
    }
}

/// One worker per event connection. A reconnect always samples Steam afresh.
/// No account polling, disk reads or IPC writes on the presentation thread.
#[derive(Default)]
struct ProfileFeed {
    last_poll: Option<Instant>,
    last_name: Option<Instant>,
    last: Option<([u8; 16], Option<mkx_record::history::GameProfile>)>,
}

impl ProfileFeed {
    fn poll(&mut self, client: u32, base: usize, dir: &std::path::Path) -> Option<Event> {
        if self
            .last_poll
            .is_some_and(|t| t.elapsed() < Duration::from_secs(2))
        {
            return None;
        }
        self.last_poll = Some(Instant::now());
        let current = mkx_game::session::Session::current(dir).and_then(|s| s.for_client(client));
        if let Ok(mut slot) = CAPTURE_SESSION.lock() {
            *slot = current;
        }
        let Some(session) = current else {
            // Clear the last confirmation if integration has been suspended.
            return self.last.take().map(|(session, _)| Event::Profile {
                session,
                profile: None,
            });
        };
        self.sample(session, crate::account::current, |id| {
            // SAFETY: base belongs to the validated game. A non-null user
            // interface just returned a valid desktop account from Steam.
            unsafe { mkx_game::calls::steam_persona_name(base, id) }
        })
    }

    fn sample(
        &mut self,
        session: [u8; 16],
        current: impl Fn() -> Option<crate::account::Account>,
        name: impl FnOnce(u64) -> Option<String>,
    ) -> Option<Event> {
        use mkx_record::history::GameProfile;
        let profile = current().and_then(|user| {
            let id = user.id();
            let previous = self
                .last
                .as_ref()
                .filter(|(key, _)| *key == session)
                .and_then(|(_, p)| p.as_ref())
                .filter(|p| p.id == id);
            if previous.is_some()
                && self
                    .last_name
                    .is_some_and(|t| t.elapsed() < Duration::from_secs(30))
            {
                return previous.cloned();
            }
            let name = name(id.get()).filter(|s| !s.trim().is_empty() && s.len() <= 512);
            self.last_name = name.as_ref().map(|_| Instant::now());
            if !user.unchanged(current()) {
                return None;
            }
            Some(GameProfile {
                id,
                name: name.or_else(|| previous.and_then(|p| p.name.clone())),
            })
        });
        if self
            .last
            .as_ref()
            .is_some_and(|(key, p)| *key == session && *p == profile)
        {
            return None;
        }
        self.last = Some((session, profile.clone()));
        Some(Event::Profile { session, profile })
    }
}

fn event_server(name: &str, game: Option<(usize, &std::path::Path)>) {
    loop {
        // Reset before accepting. A client can send settings as soon as it opens the pipe.
        #[cfg(feature = "in-game-overlay")]
        crate::overlay::live::disconnect();
        let Some(mut pipe) = accept(name, PIPE_ACCESS_OUTBOUND) else {
            std::thread::sleep(Duration::from_millis(250));
            continue;
        };
        // Never accumulate transient events while disconnected, or carry old messages
        // into a new launcher. A slow reader must not block the game thread.
        let (tx, rx) = sync_channel(128);
        let Ok(mut slot) = EVENTS.lock() else { return };
        *slot = Some(tx);
        drop(slot);
        let client = {
            use std::os::windows::io::AsRawHandle;
            let mut pid = 0;
            // SAFETY: the event client owns this live local pipe connection.
            unsafe {
                windows_sys::Win32::System::Pipes::GetNamedPipeClientProcessId(
                    pipe.as_raw_handle(),
                    &mut pid,
                );
            }
            #[cfg(feature = "in-game-overlay")]
            LAUNCHER_PID.store(pid, Ordering::Release);
            pid
        };
        if let Ok(mut slot) = CAPTURE_SESSION.lock() {
            *slot = None;
        }
        CONNECTED.store(true, Ordering::Release);
        LISTENER.fetch_add(1, Ordering::Release);
        #[cfg(feature = "replay-hud")]
        crate::hud::request_graphics();
        let mut feed = ProfileFeed::default();
        let mut boards = crate::boards::Feed::default();
        loop {
            if let Some((base, dir)) = game
                && let Some(event) = feed.poll(client, base, dir)
            {
                if pipe.write_all(to_line(&event).as_bytes()).is_err() {
                    break;
                }
                boards.profile(&event);
            }
            if let Some(event) = boards.poll()
                && pipe.write_all(to_line(&event).as_bytes()).is_err()
            {
                break;
            }
            if let Some(event) = history_event(client)
                && pipe.write_all(to_line(&event).as_bytes()).is_err()
            {
                break;
            }
            let line = match rx.recv_timeout(boards.interval()) {
                Ok(event) => to_line(&event),
                // Detect a closed reader even if no matches are being played.
                Err(RecvTimeoutError::Timeout) => String::from("\n"),
                Err(RecvTimeoutError::Disconnected) => return,
            };
            if pipe.write_all(line.as_bytes()).is_err() {
                break;
            }
        }
        CONNECTED.store(false, Ordering::Release);
        if let Ok(mut slot) = CAPTURE_SESSION.lock() {
            *slot = None;
        }
        if let Ok(mut slot) = EVENTS.lock() {
            *slot = None;
        }
    }
}

/// Starts both pipe servers.
pub(crate) fn start(base: usize, dir: &std::path::Path) {
    let dir = dir.to_owned();
    std::thread::spawn(|| command_server(COMMAND_PIPE));
    std::thread::spawn(move || event_server(EVENT_PIPE, Some((base, &dir))));

    // Wake a hidden launcher without polling for Steam launches.
    use windows_sys::Win32::UI::WindowsAndMessaging::{FindWindowW, PostMessageW};
    let class: Vec<_> = mkx_ipc::DESKTOP_WINDOW.encode_utf16().chain([0]).collect();
    // SAFETY: NUL-terminated class, no pointers in the asynchronous message.
    unsafe {
        let hwnd = FindWindowW(class.as_ptr(), std::ptr::null());
        if !hwnd.is_null() {
            PostMessageW(hwnd, mkx_ipc::PLUGIN_READY, 0, 0);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Instant;

    #[test]
    fn profile_feed_waits_for_steam_and_rejects_late_names() {
        use crate::account::Account;
        let a = Account::from_steam_id(76561198000000001);
        let b = Account::from_steam_id(76561198000000002);
        let mut feed = ProfileFeed::default();
        let session = [3; 16];
        assert!(matches!(
            feed.sample(session, || None, |_| panic!()),
            Some(Event::Profile { profile: None, .. })
        ));
        let get =
            |user, feed: &mut ProfileFeed| feed.sample(session, || user, |_| Some("Test".into()));
        let first = get(a, &mut feed).unwrap();
        assert_eq!(from_line::<Event>(&to_line(&first)).unwrap(), first);
        assert!(feed.sample(session, || a, |_| panic!()).is_none());
        assert_ne!(get(b, &mut feed).unwrap(), first);
        assert_eq!(get(a, &mut feed).unwrap(), first);
        let account = std::cell::Cell::new(b);
        assert!(matches!(
            feed.sample(
                session,
                || account.get(),
                |_| {
                    account.set(a);
                    Some("Wrong".into())
                }
            ),
            Some(Event::Profile { profile: None, .. })
        ));
        // A fresh listener receives an identity even if the account is unchanged.
        assert_eq!(get(a, &mut ProfileFeed::default()).unwrap(), first);
        let mut pending = ProfileFeed::default();
        let no_name = pending.sample(session, || a, |_| None);
        assert!(matches!(no_name,Some(Event::Profile{profile:Some(p),..}) if p.name.is_none()));
        assert_eq!(get(a, &mut pending).unwrap(), first);
    }

    fn open(name: &str, write: bool) -> File {
        let start = Instant::now();
        loop {
            match File::options().read(true).write(write).open(name) {
                Ok(file) => return file,
                Err(e) if start.elapsed() > Duration::from_secs(5) => panic!("{e}"),
                Err(_) => std::thread::sleep(Duration::from_millis(10)),
            }
        }
    }

    #[test]
    fn reconnect_after_idle_disconnect() {
        let name = format!(r"\\.\pipe\MKXHub.test.{}", std::process::id());
        let commands = format!("{name}.command");
        let events = format!("{name}.event");
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let server = commands.clone();
            std::thread::spawn(move || command_server(&server));
            let server = events.clone();
            std::thread::spawn(move || event_server(&server, None));
            for protocol in [PROTOCOL_VERSION + 1, PROTOCOL_VERSION, PROTOCOL_VERSION] {
                let mut pipe = open(&commands, true);
                pipe.write_all(to_line(&Command::Hello { protocol }).as_bytes())
                    .unwrap();
                let mut reply = String::new();
                BufReader::new(pipe).read_line(&mut reply).unwrap();
                let reply = from_line::<Reply>(&reply).unwrap();
                assert_eq!(
                    mkx_ipc::check_hello(&reply).is_ok(),
                    protocol == PROTOCOL_VERSION
                );
            }
            let mut last = listener();
            for event in [Event::ReplayStarted { file_key: 42 }, Event::ReplayEnded] {
                let mut reader = BufReader::new(open(&events, false));
                let mut line = String::new();
                reader.read_line(&mut line).unwrap();
                assert_eq!(line, "\n");
                assert_ne!(listener(), last);
                last = listener();
                send(event.clone());
                line.clear();
                reader.read_line(&mut line).unwrap();
                assert_eq!(from_line::<Event>(&line).unwrap(), event);
            }
            let _guard = crate::TEST_DESKTOP.lock().unwrap();
            let folder = tempfile::tempdir().unwrap();
            let dir = folder.path();
            let mut desktop = mkx_game::session::Desktop::reserve().unwrap();
            desktop.activate(dir).unwrap();
            desktop.configure(None).unwrap();
            crate::plugin::simulate_failed_save(dir);
            let receive = || {
                let mut reader = BufReader::new(open(&events, false));
                loop {
                    let mut line = String::new();
                    assert_ne!(reader.read_line(&mut line).unwrap(), 0);
                    if line.trim().is_empty() {
                        continue;
                    }
                    assert!(!line.contains("game\":"));
                    let Event::History { observation } = from_line(&line).unwrap() else {
                        panic!("expected history")
                    };
                    return observation;
                }
            };
            let first = receive();
            let key = first.key;
            let session = mkx_game::session::Session::current(dir).unwrap();
            let active = || session.accepts(key.session, key.start);
            assert_eq!(first.checked_data().unwrap().result(), Some((1, [2, 0])));
            assert!(first.fingerprint.is_none());
            assert!(mkx_archive::observe(dir, &first, active).unwrap());
            // The first reader disconnected after commit but before the receipt.
            let repeat = receive();
            assert_eq!(repeat, first);
            assert!(!mkx_archive::observe(dir, &repeat, active).unwrap());
            let mut pipe = open(&commands, true);
            pipe.write_all(to_line(&Command::HistoryAck { key }).as_bytes())
                .unwrap();
            let mut reply = String::new();
            BufReader::new(pipe).read_line(&mut reply).unwrap();
            assert_eq!(from_line::<Reply>(&reply).unwrap(), Reply::Ok);
            assert!(HISTORY.lock().unwrap().entries.is_empty());
            assert!(std::fs::read_dir(dir).unwrap().flatten().all(|e| {
                let name = e.file_name();
                name == "MKX-Hub.session" || name.to_string_lossy().starts_with("archive.db")
            }));
            observe(*first);
            desktop.pause();
            assert!(history_event(std::process::id()).is_none());
            assert!(HISTORY.lock().unwrap().entries.is_empty());
            tx.send(()).unwrap();
        });
        rx.recv_timeout(Duration::from_secs(22)).unwrap();
    }
}
