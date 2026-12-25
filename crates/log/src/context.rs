//! Compact, typed context. A report never reads a raw log, registry path,
//! replay, command line, or arbitrary formatted diagnostic argument.
use std::collections::VecDeque;
use std::sync::{Mutex, OnceLock};

const LIMIT: usize = 200;
static HISTORY: Mutex<History> = Mutex::new(History {
    events: VecDeque::new(),
    state: "unknown",
    overlay: "unknown",
});
static PLATFORM: OnceLock<String> = OnceLock::new();

struct History {
    events: VecDeque<&'static str>,
    state: &'static str,
    overlay: &'static str,
}

// Match complete messages only. The saved token always comes from a constant.
const EVENTS: &[(&str, &str)] = &[
    ("tray ready", "TrayReady"),
    ("tray unavailable", "TrayUnavailable"),
    ("steam launch accepted", "Launch"),
    ("steam launch timed out", "LaunchTimeout"),
    ("game running=true", "GameStarted"),
    ("game running=false", "GameExited"),
    ("plugin connected", "Connected"),
    ("plugin disconnected", "Disconnected"),
    ("main menu reached — the game is loaded", "Menu"),
    ("replay starting", "ReplayLoading"),
    ("replay started", "ReplayStarted"),
    ("replay ended — speed ×1", "ReplayEnded"),
    ("overlay window open", "OverlayOpen"),
    ("overlay window closed", "OverlayClosed"),
    ("Overlay input ready", "InputReady"),
    ("Replay HUD ready for replay", "HudReady"),
    ("60 FPS menus and cinematics enabled", "SmoothScenes"),
    ("recording archived", "Recorded"),
    ("not archived: slot read failed", "ReadFailed"),
    ("not archived: storage failed", "WriteFailed"),
    ("replay score updated", "ScoreSaved"),
    ("replay score not saved", "ScoreFailed"),
    ("archive index unavailable, scanning files", "IndexFallback"),
    ("preview ready", "Preview"),
    ("preview failed", "PreviewFailed"),
    ("mod check failed", "ModCheckFailed"),
    ("mod recovery failed", "ModRestoreFailed"),
];

impl History {
    fn push(&mut self, token: &'static str) {
        match token {
            "GameStarted" | "Connected" => self.state = "game",
            "GameExited" => {
                self.state = "closed";
                self.overlay = "closed";
            }
            "Menu" => self.state = "menu",
            "ReplayLoading" => self.state = "loading",
            "ReplayStarted" => self.state = "replay",
            "ReplayEnded" => self.state = "game",
            "OverlayOpen" => self.overlay = "open",
            "OverlayClosed" => self.overlay = "closed",
            _ => {}
        }
        if self.events.len() == LIMIT {
            self.events.pop_front();
        }
        self.events.push_back(token);
    }
}

pub(super) fn observe(message: &str) {
    if let Some(&(_, token)) = EVENTS.iter().find(|(line, _)| *line == message)
        && let Ok(mut history) = HISTORY.try_lock()
    {
        history.push(token);
    }
}

#[cfg(windows)]
fn platform() -> String {
    use windows_sys::Win32::System::Registry::{HKEY_LOCAL_MACHINE, RRF_RT_REG_SZ, RegGetValueW};
    use windows_sys::w;
    let mut buffer = [0u16; 8];
    let mut size = size_of_val(&buffer) as u32;
    // SAFETY: NUL terminated registry names and a bounded writable UTF-16 buffer.
    let result = unsafe {
        RegGetValueW(
            HKEY_LOCAL_MACHINE,
            w!("SOFTWARE\\Microsoft\\Windows NT\\CurrentVersion"),
            w!("CurrentBuildNumber"),
            RRF_RT_REG_SZ,
            std::ptr::null_mut(),
            buffer.as_mut_ptr().cast(),
            &mut size,
        )
    };
    let build = String::from_utf16_lossy(&buffer);
    let build = build.trim_end_matches('\0');
    if result == 0 && valid_build(build) {
        format!("windows-x64-{build}")
    } else {
        "windows-x64".into()
    }
}

#[cfg(not(windows))]
fn platform() -> String {
    "portable".into()
}

fn valid_build(s: &str) -> bool {
    (4..=6).contains(&s.len()) && s.bytes().all(|c| c.is_ascii_digit())
}

pub(super) fn init() {
    PLATFORM.get_or_init(platform);
}

pub(super) fn append(text: &mut String) {
    let Some(platform) = PLATFORM.get() else {
        return;
    };
    text.push_str("\nplatform=");
    text.push_str(platform);
    super::environment::append(text);
    // A panic may occur with the log or history lock held. Omit busy context.
    if let Ok(history) = HISTORY.try_lock() {
        text.push_str("\nstate=");
        text.push_str(history.state);
        text.push_str("\noverlay=");
        text.push_str(history.overlay);
        if !history.events.is_empty() {
            text.push_str("\nevents=");
            for (i, event) in history.events.iter().enumerate() {
                if i != 0 {
                    text.push(',');
                }
                text.push_str(event);
            }
        }
    }
}

pub(super) fn valid(text: &str) -> bool {
    let mut lines = text.split('\n').peekable();
    let Some(platform) = lines.next() else {
        return false;
    };
    if !matches!(platform, "portable" | "windows-x64")
        && !platform
            .strip_prefix("windows-x64-")
            .is_some_and(valid_build)
    {
        return false;
    }
    if !super::environment::consume(&mut lines) {
        return false;
    }
    let Some(state) = lines.next() else {
        return true;
    };
    if !matches!(
        state,
        "state=unknown"
            | "state=game"
            | "state=menu"
            | "state=closed"
            | "state=loading"
            | "state=replay"
    ) || !matches!(
        lines.next(),
        Some("overlay=unknown" | "overlay=open" | "overlay=closed")
    ) {
        return false;
    }
    let Some(events) = lines.next() else {
        return true;
    };
    let Some(events) = events.strip_prefix("events=") else {
        return false;
    };
    lines.next().is_none()
        && events
            .split(',')
            .enumerate()
            .all(|(i, e)| i < LIMIT && EVENTS.iter().any(|(_, token)| *token == e))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn bounded_and_no_free_text() {
        let mut history = History {
            events: VecDeque::new(),
            state: "unknown",
            overlay: "unknown",
        };
        history.push("Menu");
        for _ in 0..LIMIT {
            history.push("ReplayStarted");
        }
        assert_eq!(history.events.len(), LIMIT);
        assert_eq!(history.events.front(), Some(&"ReplayStarted"));
        assert_eq!(history.state, "replay");
        let text = "windows-x64-26100\nstate=game\noverlay=closed\nevents=Menu,ReplayStarted";
        assert!(valid(text));
        for bad in [
            "Menu: Ivan",
            "76561198000000000",
            "192.0.2.1",
            "::1",
            r"C:\Users\Ivan",
            "Menu\nsecret=true",
            "",
        ] {
            assert!(!valid(&text.replace("Menu", bad)));
        }
        assert!(!valid(
            &text.replace("Menu", &vec!["Menu"; LIMIT].join(","))
        ));
    }
}
