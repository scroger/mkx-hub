//! One worker owns a replay from file validation through the last queue check.
//! Only this worker talks to the plugin for this request, including cancellation.
use super::{Command, MainWindow, NoticeKind, PathBuf, Reply, WaitReason, ipc, win};
use crate::ui::WatchPhase;
use mkx_locale::tr;
use slint::{ComponentHandle, Weak};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError};
use std::time::{Duration, Instant};

static SEQUENCE: AtomicU32 = AtomicU32::new(1);

enum Outcome {
    Started,
    Cancelled,
}

struct Request {
    window: Weak<MainWindow>,
    cancel: Receiver<()>,
    overlay_serial: Option<u64>,
}

impl Request {
    fn phase(&self, phase: WatchPhase) {
        let _ = self.window.upgrade_in_event_loop(move |ui| {
            if ui.get_watch_phase() != WatchPhase::Cancelling {
                ui.set_watch_phase(phase);
            }
        });
    }

    fn cancelled(&self, delay: Duration) -> bool {
        !matches!(
            self.cancel.recv_timeout(delay),
            Err(RecvTimeoutError::Timeout)
        )
    }

    fn run(&self, path: PathBuf, asset: PathBuf) -> Result<Outcome, String> {
        let validation = mkx_record::Replay::open(&path).and_then(|r| r.check_playback(&asset));
        if self.cancelled(Duration::ZERO) {
            return Ok(Outcome::Cancelled);
        }
        validation.map_err(|e| {
            tr!(
                format,
                "Просмотр недоступен. {e}",
                "Playback unavailable. {e}"
            )
        })?;
        let launched = win::launch_game()?;
        let _ = self
            .window
            .upgrade_in_event_loop(|ui| ui.invoke_refresh_game());
        let started = Instant::now();
        if launched {
            self.phase(WatchPhase::Starting);
        }
        let pid = loop {
            if self.cancelled(Duration::ZERO) {
                return Ok(Outcome::Cancelled);
            }
            if let Some(pid) = win::checked_pid()? {
                break pid;
            }
            if !launched {
                return Err(game_closed());
            }
            if started.elapsed() >= Duration::from_secs(30) {
                return Err(tr!(
                    "Игра не запустилась за 30 секунд. Проверьте Steam и повторите попытку.",
                    "Game did not start within 30 seconds. Check Steam and try again."
                )
                .into());
            }
            if self.cancelled(Duration::from_millis(400)) {
                return Ok(Outcome::Cancelled);
            }
        };
        self.phase(WatchPhase::Connecting);
        win::allow_game_focus(pid);
        mkx_game::window::focus_game(pid);
        let connecting = Instant::now();
        let plugin = loop {
            if self.cancelled(Duration::ZERO) {
                return Ok(Outcome::Cancelled);
            }
            if win::checked_pid()? != Some(pid) {
                return Err(game_closed());
            }
            if let Some(plugin) = ipc::connect()? {
                break plugin;
            }
            if connecting.elapsed() >= Duration::from_secs(180) {
                return Err(tr!(
                    "Нет связи с игрой. Откройте «Настройки» → «Игра».",
                    "No connection to the game. Open Settings → Game."
                )
                .into());
            }
            if self.cancelled(Duration::from_secs(1)) {
                return Ok(Outcome::Cancelled);
            }
        };
        if self.cancelled(Duration::ZERO) {
            return Ok(Outcome::Cancelled);
        }
        if win::checked_pid()? != Some(pid) {
            return Err(game_closed());
        }
        let request = (u64::from(std::process::id()) << 32)
            | u64::from(SEQUENCE.fetch_add(1, Ordering::Relaxed));
        match plugin.send(&Command::QueuePlay {
            overlay_serial: self.overlay_serial,
            request,
            english: mkx_locale::english(),
            path: path.display().to_string(),
        })? {
            Reply::Ok => {}
            Reply::Error { message } if !message.starts_with("bad command:") => {
                return Err(message);
            }
            _ => {
                return Err(tr!(
                    "Обновите плагин вместе с лаунчером и перезапустите игру.",
                    "Update the plugin with the launcher and restart the game."
                )
                .into());
            }
        }
        let mut delay = Duration::ZERO;
        let mut previous = None;
        loop {
            let cancel = self.cancelled(delay);
            let reply = plugin
                .send(&Command::CheckPlay { request, cancel })
                .map_err(|e| {
                    if win::game_pid() == Some(pid) {
                        e
                    } else {
                        game_closed()
                    }
                })?;
            match reply {
                Reply::Started => return Ok(Outcome::Started),
                Reply::Cancelled => return Ok(Outcome::Cancelled),
                Reply::Pending { reason } if !cancel => {
                    if previous != Some(reason) {
                        previous = Some(reason);
                        self.phase(match reason {
                            WaitReason::Loading => WatchPhase::Loading,
                            WaitReason::OnlineMenu => WatchPhase::OnlineMenu,
                            WaitReason::Returning => WatchPhase::Returning,
                            WaitReason::Fight => WatchPhase::Fight,
                            WaitReason::Playback => WatchPhase::Playback,
                        });
                    }
                    delay = Duration::from_millis(750);
                }
                Reply::Error { message } => return Err(message),
                _ => {
                    return Err(tr!(
                        "Запрос на просмотр устарел. Повторите попытку.",
                        "Playback request expired. Please try again."
                    )
                    .into());
                }
            }
        }
    }
}

fn game_closed() -> String {
    tr!(
        "Игра закрылась. Запрос на просмотр снят.",
        "Game closed. Playback request cleared."
    )
    .into()
}

pub(super) fn play(weak: Weak<MainWindow>, path: PathBuf) {
    if let Some(ui) = weak.upgrade()
        && !super::choose_lab(&ui, Some(path.clone()))
    {
        queue(&ui, path, None);
    }
}

pub(super) fn queue(
    ui: &MainWindow,
    path: PathBuf,
    overlay_serial: Option<u64>,
) -> Option<&'static str> {
    if ui.get_watching() {
        return None;
    }
    let asset = PathBuf::from(ui.get_asset_dir().as_str());
    if asset.as_os_str().is_empty() || !ui.get_can_record() {
        let message = tr!(
            "Проверьте папку игры и связь с игрой в настройках.",
            "Check the game folder and game integration in Settings."
        );
        ui.invoke_notify(NoticeKind::Warning, message.into());
        return Some(message);
    }
    let weak = ui.as_weak();
    let (send, cancel) = mpsc::channel();
    ui.on_cancel_watch(move || {
        let _ = send.send(());
    });
    ui.invoke_clear_playback_cancellation();
    ui.set_pending_key(super::media_key(&path).into());
    ui.set_watch_phase(WatchPhase::Checking);
    super::overlay::playback(None);
    std::thread::spawn(move || {
        let worker = Request {
            window: weak.clone(),
            overlay_serial,
            cancel,
        };
        let result = worker.run(path, asset);
        let _ = weak.upgrade_in_event_loop(move |ui| {
            ui.set_pending_key(Default::default());
            ui.set_watch_phase(WatchPhase::Idle);
            use mkx_ipc::overlay::PlaybackEnd;
            super::overlay::playback(match &result {
                Ok(Outcome::Cancelled) => Some(PlaybackEnd::Cancelled),
                Err(_) => Some(PlaybackEnd::Failed),
                Ok(Outcome::Started) => None,
            });
            match result {
                Ok(Outcome::Started) => {}
                Ok(Outcome::Cancelled) => ui.invoke_notify(
                    NoticeKind::PlaybackCancelled,
                    tr!(
                        "Запуск повтора отменён. Игра остаётся открытой.",
                        "Replay launch cancelled. The game stays open."
                    )
                    .into(),
                ),
                Err(error) => ui.invoke_notify(NoticeKind::Warning, error.into()),
            }
        });
    });
    None
}
