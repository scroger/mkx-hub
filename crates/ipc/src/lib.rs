//! Messages between the launcher and the game plugin.
//!
//! Two Windows named pipes, one direction each (synchronous pipe I/O cannot read
//! and write the same handle from two threads at once):
//! * [`COMMAND_PIPE`] — launcher → plugin, one request and one reply per connection;
//! * [`EVENT_PIPE`] — plugin → launcher, a stream of events while the launcher is connected.
//!
//! Every message is one line of JSON. Empty lines on the event pipe are
//! keepalives and do not represent game events.
#![forbid(unsafe_code)]

use serde::{Deserialize, Serialize};
mod lab_keys;
pub mod overlay;
pub mod profile;
pub mod relay;
pub use lab_keys::LabKeys;
mod speed;
pub use speed::{HudKeys, PauseKeys, PlaybackKeys, SpeedKeys};

/// Protocol version; bumped on any incompatible message change.
pub const PROTOCOL_VERSION: u32 = 24;

pub const COMMAND_PIPE: &str = r"\\.\pipe\MKXHub.command";
pub const EVENT_PIPE: &str = r"\\.\pipe\MKXHub.event";

/// Local wake-up hint only. It carries no data and grants no permissions.
pub const DESKTOP_WINDOW: &str = "MKXHub.Tray";
pub const PLUGIN_READY: u32 = 0x8002; // WM_APP + 2

/// Ctrl + a top-row digit keeps the binding separate from replay and HUD keys.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct OverlaySettings {
    pub disabled: bool,
    #[serde(deserialize_with = "read_digit")]
    pub digit: u8,
    pub help: u8,
    pub native_fps: bool,
    pub backdrop: bool,
}

fn read_digit<'de, D: serde::Deserializer<'de>>(d: D) -> Result<u8, D::Error> {
    Ok(match u8::deserialize(d)? {
        digit @ 0..=9 => digit,
        _ => 1,
    })
}

impl Default for OverlaySettings {
    fn default() -> Self {
        Self {
            disabled: false,
            digit: 1,
            help: 1,
            native_fps: false,
            backdrop: false,
        }
    }
}

impl OverlaySettings {
    pub fn resolve_help(&mut self, keys: PlaybackKeys) {
        let used = keys.numbers();
        if !(1..=12).contains(&self.help) || used.contains(&self.help) {
            self.help = (1..=12).find(|n| !used.contains(n)).unwrap();
        }
    }

    pub fn bind_help(&mut self, keys: PlaybackKeys, key: u8) -> PlaybackKeys {
        self.resolve_help(keys);
        if !(1..=12).contains(&key) {
            return keys;
        }
        let old = std::mem::replace(&mut self.help, key);
        match keys.numbers().iter().position(|k| *k == key) {
            Some(i) => keys.assign(i, old),
            None => keys,
        }
    }

    pub fn is_default(&self) -> bool {
        *self == Self::default()
    }
}

/// Launcher → plugin.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "cmd", rename_all = "snake_case")]
pub enum Command {
    HistoryAck {
        key: mkx_record::history::MatchKey,
    },
    /// An open panel can request a fresh projection. Contains no library data.
    OverlayChanged {
        session: usize,
    },
    OverlayPage {
        page: Box<overlay::Page>,
    },
    /// Handshake: versions of both sides.
    Hello {
        protocol: u32,
    },
    /// Play this MKXR or native recording (queued while the game loads or a fight is running).
    Play {
        path: String,
        /// Language for validation errors. Older launchers expect Russian.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        english: bool,
    },
    /// Tracked requests never fall back to unscoped Play on older plugins.
    QueuePlay {
        request: u64,
        /// Correlates a validated request with a single in-game button press.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        overlay_serial: Option<u64>,
        path: String,
        english: bool,
    },
    /// Renew the pending request or cancel it before the game starts playback.
    CheckPlay {
        request: u64,
        cancel: bool,
    },
    /// Cancel a queued replay that has not started yet.
    CancelPlay,
    /// Keep the original wire name for launchers without HUD shortcuts.
    SetSpeedKeys {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        english: Option<bool>,
        keys: SpeedKeys,
        #[serde(default, skip_serializing_if = "PauseKeys::is_default")]
        pause_keys: PauseKeys,
        #[serde(default, skip_serializing_if = "HudKeys::is_default")]
        hud: HudKeys,
        #[serde(default, skip_serializing_if = "OverlaySettings::is_default")]
        overlay: OverlaySettings,
    },
    /// Save new recordings here from now on.
    SetArchiveDir {
        path: String,
    },
}

/// Plugin → launcher (reply to a command).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "reply", rename_all = "snake_case")]
pub enum Reply {
    Hello {
        protocol: u32,
        plugin: String,
        game_supported: bool,
    },
    Ok,
    Pending {
        reason: WaitReason,
    },
    Started,
    Cancelled,
    Expired,
    Error {
        message: String,
    },
}

/// A compatible handshake is required before sending commands or accepting events.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HandshakeError {
    Protocol,
    UnsupportedGame,
    UnexpectedReply,
}

pub fn check_hello(reply: &Reply) -> Result<(), HandshakeError> {
    match reply {
        Reply::Hello { protocol, .. } if *protocol != PROTOCOL_VERSION => {
            Err(HandshakeError::Protocol)
        }
        Reply::Hello {
            game_supported: false,
            ..
        } => Err(HandshakeError::UnsupportedGame),
        Reply::Hello { .. } => Ok(()),
        _ => Err(HandshakeError::UnexpectedReply),
    }
}

/// Why a requested replay cannot start on the current frame.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WaitReason {
    Loading,
    Fight,
    OnlineMenu,
    Returning,
    Playback,
}

/// Plugin → launcher, unsolicited.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "event", rename_all = "snake_case")]
pub enum Event {
    /// Confirmed by the active game. Never inferred from the desktop or a recording.
    Profile {
        session: [u8; 16],
        profile: Option<mkx_record::history::GameProfile>,
    },
    Leaderboards {
        session: [u8; 16],
        readings: mkx_record::career::boards::Readings,
    },
    History {
        observation: Box<mkx_record::history::Observation>,
    },
    Graphics {
        vendor: u16,
        device: u16,
        driver: Option<u64>,
        windowed: bool,
    },
    Backdrop {
        visible: bool,
    },
    OverlayWindow {
        game_pid: u32,
        open: bool,
    },
    Overlay {
        request: Box<overlay::Request>,
    },
    /// A match was saved into the archive.
    Archived {
        path: String,
    },
    /// Older plugins report no reason.
    ReplayQueued {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        reason: Option<WaitReason>,
    },
    ReplayStarted {
        file_key: u64,
    },
    ReplayEnded,
    ScoreUpdated,
    /// A recording operation failed. Never include a path or OS error.
    RecordingFailed {
        report_saved: bool,
    },
    /// The replay speed changed (×0.25…×4).
    ReplaySpeed {
        speed: f64,
    },
}

/// One message as a JSON line.
pub fn to_line<T: Serialize>(msg: &T) -> String {
    let mut s = serde_json::to_string(msg).unwrap_or_default();
    s.push('\n');
    s
}

/// Parses one JSON line.
pub fn from_line<'a, T: Deserialize<'a>>(line: &'a str) -> Result<T, serde_json::Error> {
    serde_json::from_str(line.trim_end())
}

/// Ordered like HudKeys::numbers(), independent of the bound function keys.
pub fn frame_labels(english: bool) -> [&'static str; 4] {
    if english {
        ["LIVE", "FINAL", "TABLE", "Background"]
    } else {
        ["Счётчик", "Итог", "Таблица", "Подложка"]
    }
}

/// Shared wording for desktop settings, in-game settings and help.
pub fn frame_hints(english: bool) -> [&'static str; 4] {
    if english {
        [
            "Live count. Updates every frame during recovery.",
            "Result only. Appears when both fighters can act.",
            "Shows a move table estimate first, then the measured result.",
            "Darkens the damage and advantage row for better contrast.",
        ]
    } else {
        [
            "В реальном времени. Значение меняется каждый кадр.",
            "Только итог. Появляется, когда оба бойца могут действовать.",
            "Сначала оценка из таблицы приёма, затем точный замер.",
            "Затемняет строку урона и преимущества на светлом фоне.",
        ]
    }
}
/// No implicit permission from a missing, newer or unreadable settings file.
pub fn game_start_consent(json: &[u8]) -> Option<Vec<u8>> {
    #[derive(Deserialize)]
    struct Setting {
        version: u32,
        game_start: Vec<u8>,
    }
    if json.len() > 1024 * 1024 {
        return None;
    }
    let raw = json.strip_prefix(&[0xef, 0xbb, 0xbf]).unwrap_or(json);
    let s = serde_json::from_slice::<Setting>(raw).ok()?;
    (s.version == 1 && !s.game_start.is_empty() && s.game_start.len() <= 8192)
        .then_some(s.game_start)
}

#[cfg(test)]
#[test]
fn game_launch_is_opt_in_for_supported_settings() {
    for raw in [
        "{}",
        r#"{"game_start":[1]}"#,
        r#"{"version":1,"game_start":[]}"#,
        r#"{"version":2,"game_start":[1]}"#,
        r#"{"version":1,"game_start":"yes"}"#,
    ] {
        assert!(game_start_consent(raw.as_bytes()).is_none());
    }
    assert_eq!(
        game_start_consent(br#"{"version":1,"game_start":[2,3]}"#),
        Some(vec![2, 3])
    );
}

/// Only read the startup preference. Other settings remain launcher-owned.
pub fn smooth_scenes(json: &[u8]) -> bool {
    #[derive(Deserialize)]
    struct Startup {
        #[serde(default)]
        overlay: OverlaySettings,
    }
    let raw = json.strip_prefix(&[0xef, 0xbb, 0xbf]).unwrap_or(json);
    serde_json::from_slice::<Startup>(raw).is_ok_and(|s| !s.overlay.native_fps)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn profile_is_a_private_event_only() {
        use mkx_record::history::{GameProfile, SteamId};
        let profile = GameProfile {
            id: SteamId::try_from(76561198000000001u64).unwrap(),
            name: Some("PrivatePlayer".into()),
        };
        let e = Event::Profile {
            session: [1; 16],
            profile: Some(profile),
        };
        let line = to_line(&e);
        assert_eq!(from_line::<Event>(&line).unwrap(), e);
        assert!(from_line::<Event>(&line.replace("76561198000000001", "42")).is_err());
        assert!(from_line::<Command>(&line).is_err());
        let debug = format!("{e:?}");
        assert!(!debug.contains("PrivatePlayer") && !debug.contains("76561198000000001"));
    }

    #[test]
    fn handshake_requires_matching_protocol_and_supported_game() {
        let reply = |protocol, game_supported| Reply::Hello {
            protocol,
            game_supported,
            plugin: "0.1.0".into(),
        };
        assert_eq!(check_hello(&reply(PROTOCOL_VERSION, true)), Ok(()));
        assert_eq!(
            check_hello(&reply(PROTOCOL_VERSION + 1, true)),
            Err(HandshakeError::Protocol)
        );
        assert_eq!(
            check_hello(&reply(PROTOCOL_VERSION, false)),
            Err(HandshakeError::UnsupportedGame)
        );
        assert_eq!(
            check_hello(&Reply::Ok),
            Err(HandshakeError::UnexpectedReply)
        );
    }

    #[test]
    fn smooth_scenes_defaults_on_only_for_readable_settings() {
        assert!(smooth_scenes(b"{}"));
        assert!(smooth_scenes(br#"{"overlay":{"digit":0}}"#));
        assert!(!smooth_scenes(br#"{"overlay":{"native_fps":true}}"#));
        assert!(!smooth_scenes(b"{"));
    }

    #[test]
    fn help_migrates_and_swaps_without_losing_existing_keys() {
        let mut settings = OverlaySettings::default();
        let keys = PlaybackKeys::STANDARD.assign(0, 1);
        settings.resolve_help(keys);
        assert_eq!(settings.help, 2);
        let swapped = settings.bind_help(keys, 1);
        assert_eq!(settings.help, 1);
        assert_eq!(swapped.numbers(), [2, 6, 7, 8, 9]);
        settings.help = 255;
        settings.resolve_help(swapped);
        assert_eq!(settings.help, 1);
    }

    #[test]
    fn overlay_settings_validate_and_round_trip() {
        let custom = OverlaySettings {
            disabled: true,
            digit: 0,
            ..Default::default()
        };
        assert_eq!(
            from_line::<OverlaySettings>(&to_line(&custom)).unwrap(),
            custom
        );
        for json in ["{}", r#"{"digit":10}"#] {
            assert_eq!(
                from_line::<OverlaySettings>(json).unwrap(),
                OverlaySettings::default()
            );
        }
    }

    #[test]
    fn graphics_event_round_trip() {
        for driver in [None, Some(u64::MAX)] {
            let event = Event::Graphics {
                vendor: 0x10de,
                device: 0x2204,
                driver,
                windowed: true,
            };
            assert_eq!(from_line::<Event>(&to_line(&event)).unwrap(), event);
        }
    }

    #[test]
    fn queue_events_remain_compatible() {
        #[derive(Debug, Deserialize, PartialEq)]
        #[serde(tag = "event", rename_all = "snake_case")]
        enum Legacy {
            ReplayQueued,
        }
        let old = r#"{"event":"replay_queued"}"#;
        assert_eq!(
            from_line::<Event>(old).unwrap(),
            Event::ReplayQueued { reason: None }
        );
        for why in [
            WaitReason::Loading,
            WaitReason::Fight,
            WaitReason::OnlineMenu,
            WaitReason::Returning,
            WaitReason::Playback,
        ] {
            let event = Event::ReplayQueued { reason: Some(why) };
            let line = to_line(&event);
            assert_eq!(from_line::<Event>(&line).unwrap(), event);
            assert_eq!(from_line::<Legacy>(&line).unwrap(), Legacy::ReplayQueued);
        }
    }

    #[test]
    fn tracked_replay_messages_keep_request_identity() {
        let request = u64::MAX;
        for cmd in [
            Command::QueuePlay {
                request,
                overlay_serial: Some(12),
                path: "Матч 1.mkxr".into(),
                english: false,
            },
            Command::CheckPlay {
                request,
                cancel: false,
            },
            Command::CheckPlay {
                request,
                cancel: true,
            },
        ] {
            assert_eq!(from_line::<Command>(&to_line(&cmd)).unwrap(), cmd);
        }
        for reply in [
            Reply::Pending {
                reason: WaitReason::Fight,
            },
            Reply::Cancelled,
            Reply::Started,
            Reply::Expired,
        ] {
            assert_eq!(from_line::<Reply>(&to_line(&reply)).unwrap(), reply);
        }
    }

    #[test]
    fn round_trip() {
        let c = Command::Play {
            english: false,
            path: r"C:\r\a.mkxr".into(),
        };
        assert_eq!(
            to_line(&c),
            "{\"cmd\":\"play\",\"path\":\"C:\\\\r\\\\a.mkxr\"}\n"
        );
        assert_eq!(from_line::<Command>(&to_line(&c)).unwrap(), c);
        let localized = Command::Play {
            path: "a.mkxr".into(),
            english: true,
        };
        assert_eq!(
            from_line::<Command>(&to_line(&localized)).unwrap(),
            localized
        );
        let e = Event::ReplaySpeed { speed: 0.5 };
        assert_eq!(from_line::<Event>(&to_line(&e)).unwrap(), e);
        assert!(from_line::<Command>("{\"cmd\":\"nope\"}").is_err());
    }
}
