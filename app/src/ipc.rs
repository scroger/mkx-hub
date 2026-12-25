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
use windows_sys::Win32::Foundation::{ERROR_FILE_NOT_FOUND, ERROR_PIPE_BUSY};

/// Sends one command and waits for the reply.
fn request(cmd: &Command) -> Result<(Reply, Option<u32>), String> {
    // The server recreates a single pipe instance between requests. Retry
    // opening only: a command already written must never be replayed.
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
            Err(_) => {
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
        .map_err(|e| e.to_string())?;
    let mut line = String::new();
    BufReader::new(pipe)
        .read_line(&mut line)
        .map_err(|e| e.to_string())?;
    from_line(&line)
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
        let Ok(pipe) = std::fs::File::open(EVENT_PIPE) else {
            return;
        };
        use std::io::Read;
        use std::os::windows::io::AsRawHandle;
        use windows_sys::Win32::System::Pipes::GetNamedPipeServerProcessId;
        let mut pid = 0;
        // SAFETY: live event pipe, local writable PID. Match the handshake process.
        let same_server = unsafe { GetNamedPipeServerProcessId(pipe.as_raw_handle(), &mut pid) }
            != 0
            && Some(pid) == self.server;
        connected();
        let mut reader = BufReader::new(pipe);
        loop {
            let mut line = String::new();
            if !matches!(
                reader.by_ref().take(65536).read_line(&mut line),
                Ok(1..65536)
            ) || !line.ends_with('\n')
            {
                return;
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
