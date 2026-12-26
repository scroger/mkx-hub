//! Client side of the pipes to the game plugin.

#[cfg(not(test))]
use mkx_ipc::{COMMAND_PIPE, EVENT_PIPE};
use mkx_ipc::{Command, Event, PROTOCOL_VERSION, Reply, from_line, to_line};
// Synthetic replays must never reach an installed game.
#[cfg(test)]
const COMMAND_PIPE: &str = r"\\.\pipe\MKXHub.test.command";
#[cfg(test)]
const EVENT_PIPE: &str = r"\\.\pipe\MKXHub.test.event";
use mkx_locale::tr;
use std::io::{BufRead, BufReader, Write};
use windows_sys::Win32::Foundation::{ERROR_ACCESS_DENIED, ERROR_FILE_NOT_FOUND, ERROR_PIPE_BUSY};

// A missing pipe is normal during startup. Record transitions, not every poll.
// Never include the contents of a command, response or event.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Link {
    Ready,
    Failure(&'static str, Option<i32>),
}

// A playback request or an overlay refresh can perform its own handshake
// concurrently. Only report the current listener's result in Settings.
thread_local! {
    static ATTEMPT: std::cell::Cell<Link> = const { std::cell::Cell::new(Link::Ready) };
}

pub(crate) fn connection_hint() -> String {
    let Link::Failure(stage, code) = ATTEMPT.get() else {
        return String::new();
    };
    let event = stage == "open event pipe";
    let label = if event {
        tr!("События игры", "Game events")
    } else {
        tr!("Связь с игрой", "Game connection")
    };
    match code.map(|n| n as u32) {
        Some(ERROR_ACCESS_DENIED) => tr!(
            format,
            "{label} — отказано в доступе (5). Запустите Steam, MKX и хаб без прав администратора.",
            "{label} — access denied (5). Run Steam, MKX and the hub without administrator privileges."
        ),
        Some(ERROR_FILE_NOT_FOUND) if !event => tr!(
            "Ждём ответа от MKX (2). Если вы уже в меню, перезапустите игру из хаба.",
            "Waiting for MKX (2). If you are already in the menu, restart the game from the hub."
        )
        .into(),
        Some(ERROR_PIPE_BUSY) => tr!(
            format,
            "{label} — канал занят (231). Хаб повторит попытку.",
            "{label} — channel busy (231). The hub will retry."
        ),
        Some(n) => tr!(
            format,
            "{label} — ошибка Windows {n}. Хаб повторит попытку.",
            "{label} — Windows error {n}. The hub will retry."
        ),
        None => tr!(
            "Игра не прислала ожидаемый ответ. Хаб повторит попытку.",
            "Unexpected response from the game. The hub will retry."
        )
        .into(),
    }
}

fn link_failure(stage: &str, code: Option<i32>) -> String {
    match code {
        Some(n) if n as u32 == ERROR_ACCESS_DENIED => format!(
            "game link: {stage}, os={n} ERROR_ACCESS_DENIED; check elevation of Steam, MK10 and MKX Hub"
        ),
        Some(n) => format!("game link: {stage}, os={n}"),
        None => format!("game link: {stage}"),
    }
}

fn trace(state: Link) {
    ATTEMPT.set(state);
    static LAST: std::sync::Mutex<Link> = std::sync::Mutex::new(Link::Ready);
    if let Ok(mut last) = LAST.lock()
        && *last != state
    {
        *last = state;
        if let Link::Failure(stage, code) = state {
            mkx_log::line(&link_failure(stage, code));
        }
    }
}

/// Sends one command and waits for the reply.
fn request(cmd: &Command) -> Result<(Reply, Option<u32>), String> {
    // The server recreates a single pipe instance between requests. Retry
    // opening only: a command already written must never be replayed.
    let hello = matches!(cmd, Command::Hello { .. });
    let failed = |stage: &'static str, e: &std::io::Error| {
        if hello {
            trace(Link::Failure(stage, e.raw_os_error()));
        }
    };
    let mut attempts = 0;
    let retry = |e: &std::io::Error| match e.raw_os_error().map(|n| n as u32) {
        Some(ERROR_PIPE_BUSY) => true,
        Some(ERROR_FILE_NOT_FOUND) => !matches!(cmd, Command::Hello { .. }),
        _ => false,
    };
    let mut pipe = loop {
        match std::fs::OpenOptions::new()
            .read(true)
            .write(true)
            .open(COMMAND_PIPE)
        {
            Ok(pipe) => break pipe,
            Err(e) if attempts < 10 && retry(&e) => {
                attempts += 1;
                std::thread::sleep(std::time::Duration::from_millis(20));
            }
            Err(e) => {
                failed("open command pipe", &e);
                return Err(tr!("Нет ответа от игры.", "The game is not responding.").into());
            }
        }
    };
    let server = if matches!(cmd, Command::Hello { .. }) {
        use std::os::windows::io::AsRawHandle;
        use windows_sys::Win32::System::Pipes::GetNamedPipeServerProcessId;
        let mut pid = 0;
        // SAFETY: live command pipe; pid is a valid output pointer.
        (unsafe { GetNamedPipeServerProcessId(pipe.as_raw_handle(), &mut pid) } != 0).then_some(pid)
    } else {
        None
    };
    pipe.write_all(to_line(cmd).as_bytes())
        .inspect_err(|e| failed("write hello", e))
        .map_err(|e| e.to_string())?;
    let mut line = String::new();
    BufReader::new(pipe)
        .read_line(&mut line)
        .inspect_err(|e| failed("read hello", e))
        .map_err(|e| e.to_string())?;
    from_line(&line)
        .inspect_err(|_| {
            if hello {
                trace(Link::Failure(
                    if line.is_empty() {
                        "empty hello"
                    } else {
                        "invalid hello"
                    },
                    None,
                ));
            }
        })
        .map(|reply| (reply, server))
        .map_err(|e| e.to_string())
}

/// Created only after a successful Hello. Absence is retryable during startup,
/// whereas an incompatible plugin needs user action.
pub(crate) struct Plugin {
    pub(crate) version: String,
    pub(crate) server: Option<u32>,
}

pub(crate) fn connect() -> Result<Option<Plugin>, &'static str> {
    use mkx_ipc::HandshakeError;
    let Ok((reply, server)) = request(&Command::Hello {
        protocol: PROTOCOL_VERSION,
    }) else {
        return Ok(None);
    };
    mkx_ipc::check_hello(&reply).map_err(|error| match error {
        HandshakeError::Protocol => {
            tr!(
                "Версии лаунчера и плагина несовместимы. Обновите оба файла и перезапустите игру.",
                "Incompatible launcher and plugin versions. Update both files and restart the game."
            )
        }
        HandshakeError::UnsupportedGame => tr!(
            "Эта версия игры не поддерживается.",
            "This game version is unsupported."
        ),
        HandshakeError::UnexpectedReply => tr!(
            "Не удалось установить связь с игрой.",
            "Could not connect to the game."
        ),
    })?;
    let Reply::Hello { plugin, .. } = reply else {
        return Ok(None);
    };
    Ok(Some(Plugin {
        version: plugin,
        server,
    }))
}

impl Plugin {
    pub(crate) fn send(&self, cmd: &Command) -> Result<Reply, String> {
        request(cmd).map(|(reply, _)| reply)
    }

    pub(crate) fn listen(self, connected: impl FnOnce(), on_event: impl Fn(Event)) {
        let pipe = match std::fs::File::open(EVENT_PIPE) {
            Ok(pipe) => pipe,
            Err(e) => {
                trace(Link::Failure("open event pipe", e.raw_os_error()));
                return;
            }
        };
        use std::io::Read;
        use std::os::windows::io::AsRawHandle;
        use windows_sys::Win32::System::Pipes::GetNamedPipeServerProcessId;
        let mut pid = 0;
        // SAFETY: live event pipe, local writable PID. Match the handshake process.
        let same_server = unsafe { GetNamedPipeServerProcessId(pipe.as_raw_handle(), &mut pid) }
            != 0
            && Some(pid) == self.server;
        trace(Link::Ready);
        if !same_server {
            mkx_log::log!("game link: event server unconfirmed, profile and history unavailable");
        }
        connected();
        let mut reader = BufReader::new(pipe);
        loop {
            let mut line = String::new();
            match reader.by_ref().take(65536).read_line(&mut line) {
                Ok(1..65536) if line.ends_with('\n') => {}
                Ok(0) => return,
                Ok(_) => {
                    trace(Link::Failure("incomplete or oversized event", None));
                    return;
                }
                Err(e) => {
                    trace(Link::Failure("read event pipe", e.raw_os_error()));
                    return;
                }
            }
            if !line.is_empty()
                && let Ok(e) = from_line::<Event>(&line)
            {
                if matches!(
                    e,
                    Event::History { .. } | Event::Profile { .. } | Event::Leaderboards { .. }
                ) && (!same_server || line.len() > 16384)
                {
                    continue;
                }
                on_event(e);
            }
        }
    }
}

/// Only one outstanding receipt is allowed. A lost reply triggers delivery
/// of the same key on this connection or the next one.
pub(crate) fn persist(event: &mkx_record::history::Observation) -> Result<bool, ()> {
    let key = event.key;
    let Some(session) = mkx_game::session::Session::current(&crate::settings::data_dir()) else {
        return Ok(false);
    };
    let active = || session.accepts(key.session, key.start);
    if !active() || event.checked_data().is_none() {
        return Ok(false);
    }
    let inserted =
        mkx_archive::observe(&crate::settings::history_dir(), event, active).map_err(|_| ())?;
    if active() {
        let _ = request(&Command::HistoryAck { key });
    }
    Ok(inserted)
}

mod profiles;
pub(crate) use profiles::{
    disconnect_profile, game_account, game_exited, leaderboards, profile, profile_revision,
};

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn permission_log_identifies_the_channel_without_guessing_other_causes() {
        for stage in ["open command pipe", "open event pipe"] {
            let line = link_failure(stage, Some(ERROR_ACCESS_DENIED as i32));
            assert!(line.contains(stage));
            assert!(line.contains("os=5 ERROR_ACCESS_DENIED"));
            assert!(line.contains("elevation"));
        }
        assert_eq!(
            link_failure("open command pipe", Some(2)),
            "game link: open command pipe, os=2"
        );
        assert_eq!(
            link_failure("invalid hello", None),
            "game link: invalid hello"
        );
    }
}
