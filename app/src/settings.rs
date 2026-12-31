//! Launcher settings shared by copies running under the same Windows account.

use mkx_locale::tr;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub(crate) enum Language {
    #[default]
    System,
    Ru,
    En,
}

impl Language {
    fn is_system(&self) -> bool {
        *self == Self::System
    }

    fn english(self, windows_language: u16) -> bool {
        match self {
            // Primary language occupies the low ten bits of a Windows LANGID.
            Self::System => windows_language & 0x03ff != 0x19,
            Self::En => true,
            Self::Ru => false,
        }
    }

    pub(crate) fn apply(self) {
        // SAFETY: no parameters or caller-owned buffers.
        let id = unsafe { windows_sys::Win32::Globalization::GetUserDefaultUILanguage() };
        mkx_locale::set_english(self.english(id));
    }
}

const VERSION: u32 = 1;
const MAX_SIZE: u64 = 1024 * 1024;

#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Recording {
    Off,
    #[default]
    All,
    Online,
}

impl Recording {
    pub(crate) fn filter(self) -> Option<bool> {
        match self {
            Self::All => Some(false),
            Self::Online => Some(true),
            Self::Off => None,
        }
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub(crate) struct Settings {
    // Zero denotes the unversioned configuration read by early builds.
    #[serde(default)]
    version: u32,
    #[serde(default)]
    pub(crate) recording: Recording,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub(crate) flat_history: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub(crate) mine_left: bool,
    /// Optional per-user consent for the exact desktop copy, ASI and game binding.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(crate) game_start: Vec<u8>,
    #[serde(
        default,
        deserialize_with = "mkx_ipc::relay::read_preference",
        skip_serializing_if = "mkx_ipc::relay::Preference::is_default"
    )]
    pub(crate) relay: mkx_ipc::relay::Preference,
    #[serde(default, skip_serializing_if = "mkx_update::Preferences::is_default")]
    pub(crate) updates: mkx_update::Preferences,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) dismissed_report: Option<String>,
    #[serde(default, skip_serializing_if = "Language::is_system")]
    pub(crate) language: Language,
    #[serde(default, skip_serializing_if = "mkx_ipc::SpeedKeys::is_default")]
    pub(crate) speed_keys: mkx_ipc::SpeedKeys,
    #[serde(default, skip_serializing_if = "mkx_ipc::PauseKeys::is_default")]
    pub(crate) pause_keys: mkx_ipc::PauseKeys,
    #[serde(default, skip_serializing_if = "mkx_ipc::HudKeys::is_default")]
    pub(crate) hud_keys: mkx_ipc::HudKeys,
    #[serde(default, skip_serializing_if = "mkx_ipc::OverlaySettings::is_default")]
    pub(crate) overlay: mkx_ipc::OverlaySettings,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub(crate) reduce_motion: bool,
    // Keep the existing wire key. An absent preference means no lighting.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) dark_home: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) gpu_acceleration: Option<bool>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub(crate) associated: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub(crate) association_pending: bool,
    /// Game root chosen by the user (empty: find through Steam).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) game_dir: Option<PathBuf>,
    /// Recordings folder (empty: `records` under the data root).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) archive_dir: Option<PathBuf>,
    #[serde(flatten)]
    extra: BTreeMap<String, serde_json::Value>,
    // Archive transfers save a clone on a worker thread. Keep one shared
    // snapshot of the last successful write for subsequent UI saves.
    #[serde(skip)]
    saved: Arc<Mutex<Option<Vec<u8>>>>,
}

impl Settings {
    pub(crate) fn use_gpu(&self) -> bool {
        self.gpu_acceleration.unwrap_or(true)
    }

    pub(crate) fn playback_keys(&self) -> mkx_ipc::PlaybackKeys {
        mkx_ipc::PlaybackKeys::new(self.speed_keys, self.pause_keys)
    }

    pub(crate) fn set_playback_keys(&mut self, keys: mkx_ipc::PlaybackKeys) {
        (self.speed_keys, self.pause_keys) = keys.split();
    }
}

/// Folder of the launcher exe.
pub(crate) fn exe_dir() -> PathBuf {
    std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(Path::to_path_buf))
        .unwrap_or_default()
}

static DATA: std::sync::OnceLock<PathBuf> = std::sync::OnceLock::new();

pub(crate) fn select_data_dir(updating: bool) -> io::Result<()> {
    let program = exe_dir();
    let mut root = mkx_game::storage::data_root(&program)?;
    // The beta.1 parent requires a startup handshake within 30 seconds.
    // Ask about the copy on the next normal launch, never during that wait.
    if updating && !root.try_exists()? && program.join("settings.json").is_file() {
        root = program;
    }
    DATA.set(root)
        .map_err(|_| io::ErrorKind::AlreadyExists.into())
}

pub(crate) fn data_dir() -> PathBuf {
    #[cfg(test)]
    if DATA.get().is_none() {
        return exe_dir();
    }
    DATA.get()
        .expect("data directory selected at startup")
        .clone()
}

pub(crate) fn history_dir() -> PathBuf {
    data_dir().join("records")
}

fn path() -> PathBuf {
    data_dir().join("settings.json")
}

fn replace(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let mut file =
        tempfile::NamedTempFile::new_in(path.parent().ok_or(io::ErrorKind::InvalidInput)?)?;
    file.write_all(bytes)?;
    file.as_file().sync_all()?;
    file.persist(path).map_err(|e| e.error)?;
    Ok(())
}

// Keep the reason, not the translated text, when the UI language changes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum LoadError {
    NewerVersion,
    Invalid,
    TooLarge,
    Inaccessible,
}

impl LoadError {
    pub(crate) fn message(self) -> &'static str {
        match self {
            Self::NewerVersion => tr!(
                "Настройки сохранены в более новой версии лаунчера. Автозапись отключена. Обновите лаунчер и запустите его снова.",
                "A newer launcher saved these settings. Auto-recording is off. Update the launcher and restart it."
            ),
            Self::Invalid => tr!(
                "Автозапись отключена. Не удалось прочитать settings.json. Проверьте файл в папке данных хаба и перезапустите лаунчер.",
                "Auto-recording is off. Could not read settings.json. Check the file in the hub data folder and restart the launcher."
            ),
            Self::TooLarge => tr!(
                "Файл settings.json больше 1 МиБ. Автозапись отключена. Проверьте файл в папке данных хаба и перезапустите лаунчер.",
                "The settings.json file exceeds 1 MiB. Auto-recording is off. Check the file in the hub data folder and restart the launcher."
            ),
            Self::Inaccessible => tr!(
                "Автозапись отключена. Проверьте доступ к файлу settings.json в папке данных хаба и перезапустите лаунчер.",
                "Auto-recording is off. Check access to settings.json in the hub data folder and restart the launcher."
            ),
        }
    }
}

fn read_file(path: &Path) -> io::Result<Option<Vec<u8>>> {
    let file = match std::fs::File::open(path) {
        Ok(file) => file,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e),
    };
    let mut bytes = Vec::new();
    file.take(MAX_SIZE + 1).read_to_end(&mut bytes)?;
    if bytes.len() as u64 > MAX_SIZE {
        return Err(io::Error::new(
            io::ErrorKind::FileTooLarge,
            tr!(
                "Файл настроек больше 1 МиБ.",
                "Settings file exceeds 1 MiB."
            ),
        ));
    }
    Ok(Some(bytes))
}

impl Settings {
    pub(crate) fn home_light(&self) -> bool {
        self.dark_home == Some(false)
    }

    pub(crate) fn unavailable() -> Self {
        Self {
            recording: Recording::Off,
            ..Self::default()
        }
    }

    pub(crate) fn load() -> Result<Self, LoadError> {
        Self::read(&path())
    }

    fn read(path: &Path) -> Result<Self, LoadError> {
        let Some(bytes) = read_file(path).map_err(|e| match e.kind() {
            io::ErrorKind::FileTooLarge => LoadError::TooLarge,
            _ => LoadError::Inaccessible,
        })?
        else {
            return Ok(Self::default());
        };
        let raw = bytes.strip_prefix(&[0xef, 0xbb, 0xbf]).unwrap_or(&bytes);
        let mut settings: Self = serde_json::from_slice(raw).map_err(|_| {
            // New releases may also change the type of a known field.
            #[derive(Deserialize)]
            struct Header {
                version: u32,
            }
            if serde_json::from_slice::<Header>(raw).is_ok_and(|h| h.version > VERSION) {
                LoadError::NewerVersion
            } else {
                LoadError::Invalid
            }
        })?;
        if settings.version > VERSION {
            return Err(LoadError::NewerVersion);
        }
        settings.overlay.resolve_help(settings.playback_keys());
        settings.saved = Arc::new(Mutex::new(Some(bytes)));
        Ok(settings)
    }

    pub(crate) fn is_new(&self) -> bool {
        self.saved.lock().is_ok_and(|s| s.is_none())
    }

    pub(crate) fn initialize(&mut self) -> io::Result<()> {
        self.initialize_at(&path())
    }

    fn initialize_at(&mut self, path: &Path) -> io::Result<()> {
        if self.version == VERSION {
            return Ok(());
        }
        self.version = VERSION;
        self.save_at(path)
    }

    pub(crate) fn save(&self) -> io::Result<()> {
        self.save_at(&path()).inspect_err(|error| {
            mkx_log::log!("settings write failed kind={:?}", error.kind());
        })
    }

    fn save_at(&self, path: &Path) -> io::Result<()> {
        let mut saved = self
            .saved
            .lock()
            .map_err(|_| io::Error::other(tr!("Настройки заняты.", "Settings busy.")))?;
        let bytes = serde_json::to_vec_pretty(self)?;
        if bytes.len() as u64 > MAX_SIZE {
            return Err(io::Error::other(tr!(
                "Файл настроек больше 1 МиБ.",
                "Settings file exceeds 1 MiB."
            )));
        }
        if read_file(path)? != *saved {
            return Err(io::Error::other(tr!(
                "Файл настроек изменился. Перезапустите лаунчер.",
                "Settings file changed. Restart the launcher."
            )));
        }
        replace(path, &bytes)?;
        *saved = Some(bytes);
        Ok(())
    }

    pub(crate) fn write_plugin_path(&self) -> io::Result<()> {
        let dir = self.archive_dir();
        let value = dir
            .to_str()
            .filter(|s| !s.contains(['\r', '\n']) && s.trim() == *s)
            .ok_or_else(|| {
                io::Error::other(tr!(
                    "Некорректный путь к записям.",
                    "Invalid recordings path."
                ))
            })?;
        replace(
            &data_dir().join("MKX-Hub.cfg"),
            format!("archive_dir = {value}\r\n").as_bytes(),
        )
    }

    pub(crate) fn switch_from(&self, old: &Self) -> io::Result<()> {
        self.write_plugin_path()?;
        if let Err(e) = self.save() {
            old.write_plugin_path()?;
            return Err(e);
        }
        Ok(())
    }

    pub(crate) fn archive_dir(&self) -> PathBuf {
        self.archive_dir.clone().unwrap_or_else(history_dir)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn load_errors_distinguish_newer_incompatible_and_invalid_files() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.json");
        for (contents, expected) in [
            (r#"{"version":99,"recording":42}"#, LoadError::NewerVersion),
            (r#"{"version":99}"#, LoadError::NewerVersion),
            (r#"{"recording":42}"#, LoadError::Invalid),
            (r#"{"recording":"#, LoadError::Invalid),
        ] {
            std::fs::write(&path, contents).unwrap();
            assert_eq!(Settings::read(&path).err(), Some(expected));
            assert_eq!(std::fs::read_to_string(&path).unwrap(), contents);
        }
        std::fs::write(&path, vec![0; MAX_SIZE as usize + 1]).unwrap();
        assert_eq!(Settings::read(&path).err(), Some(LoadError::TooLarge));
        assert_eq!(
            Settings::read(dir.path()).err(),
            Some(LoadError::Inaccessible)
        );
    }

    #[test]
    fn language_selection_and_roundtrip() {
        assert!(!Language::System.english(0x0419));
        assert!(!Language::System.english(0x0819));
        for id in [0x0409, 0x0c0a, 0] {
            assert!(Language::System.english(id));
            assert!(!Language::Ru.english(id));
        }
        assert!(Language::En.english(0x0419));
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.json");
        let mut settings = Settings::read(&path).unwrap();
        assert_eq!(settings.language, Language::System);
        settings.initialize_at(&path).unwrap();
        for choice in [Language::En, Language::Ru, Language::System] {
            settings.language = choice;
            settings.save_at(&path).unwrap();
            assert_eq!(Settings::read(&path).unwrap().language, choice);
        }
    }

    #[test]
    fn gpu_defaults_on_but_preserves_an_explicit_choice_independently_of_motion() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.json");
        assert!(Settings::read(&path).unwrap().use_gpu());
        fs::write(&path, br#"{"version":1,"reduce_motion":true}"#).unwrap();
        let mut s = Settings::read(&path).unwrap();
        assert!(s.use_gpu());
        for value in [false, true, false] {
            s.gpu_acceleration = Some(value);
            s.save_at(&path).unwrap();
            s = Settings::read(&path).unwrap();
            assert_eq!(s.use_gpu(), value);
            assert!(s.reduce_motion);
        }
    }

    #[test]
    fn home_light_is_opt_in_and_remembers_an_explicit_choice() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.json");
        fs::write(
            &path,
            br#"{"version":1,"reduce_motion":true,"gpu_acceleration":false}"#,
        )
        .unwrap();
        let mut s = Settings::read(&path).unwrap();
        assert!(!Settings::default().home_light());
        assert!(!s.home_light());
        for dark in [false, true, false] {
            s.dark_home = Some(dark);
            s.save_at(&path).unwrap();
            s = Settings::read(&path).unwrap();
            assert_eq!(s.home_light(), !dark);
            assert!(!s.use_gpu() && s.reduce_motion);
        }
    }

    #[test]
    fn new_settings_are_portable() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.json");
        let mut settings = Settings::read(&path).unwrap();
        assert!(!path.exists());
        assert_eq!(settings.archive_dir(), exe_dir().join("records"));
        settings.initialize_at(&path).unwrap();
        let json: serde_json::Value = serde_json::from_slice(&fs::read(path).unwrap()).unwrap();
        assert_eq!(json, serde_json::json!({"version":1,"recording":"all"}));
    }

    #[test]
    fn upgrade_unversioned_files_including_utf8_bom() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.json");
        for mode in [None, Some("off"), Some("online"), Some("all")] {
            let mut json = serde_json::json!({
                "game_dir": "C:\\Games\\MK10", "archive_dir": "D:\\Мои записи",
                "extra":{"nested":[42, true]}
            });
            if let Some(value) = mode {
                json["recording"] = value.into();
            }
            let input = format!("\u{feff}{json}");
            fs::write(&path, &input).unwrap();
            let mut settings = Settings::read(&path).unwrap();
            assert_eq!(fs::read_to_string(&path).unwrap(), input);
            settings.initialize_at(&path).unwrap();
            json["version"] = VERSION.into();
            json["recording"] = mode.unwrap_or("all").into();
            let actual: serde_json::Value =
                serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
            assert_eq!(json, actual);
        }
    }

    #[test]
    fn current_file_stays_untouched_and_worker_save_updates_snapshot() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.json");
        let input = r#"{ "version":1,"recording":"off","tag":true }"#;
        fs::write(&path, input).unwrap();
        let mut settings = Settings::read(&path).unwrap();
        settings.initialize_at(&path).unwrap();
        assert_eq!(fs::read_to_string(&path).unwrap(), input);
        let mut worker = settings.clone();
        worker.archive_dir = Some(dir.path().join("other"));
        worker.save_at(&path).unwrap();
        settings.archive_dir = worker.archive_dir;
        settings.recording = Recording::Online;
        settings.save_at(&path).unwrap();
        let saved = Settings::read(&path).unwrap();
        assert_eq!(saved.archive_dir, settings.archive_dir);
        assert!(matches!(saved.recording, Recording::Online));
        assert_eq!(saved.extra["tag"], true);
    }

    #[test]
    fn reject_invalid_future_and_externally_changed_files() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.json");
        for input in [
            "{",
            "[]",
            "null",
            r#"{"version":2}"#,
            r#"{"version":null}"#,
            r#"{"recording":"unknown"}"#,
            r#"{"version":1,"version":0}"#,
        ] {
            fs::write(&path, input).unwrap();
            assert!(Settings::read(&path).is_err());
            assert_eq!(fs::read_to_string(&path).unwrap(), input);
        }
        fs::write(&path, vec![b' '; MAX_SIZE as usize + 1]).unwrap();
        assert!(Settings::read(&path).is_err());
        fs::write(&path, "{}").unwrap();
        let mut settings = Settings::read(&path).unwrap();
        let edited = r#"{"recording":"off"}"#;
        fs::write(&path, edited).unwrap();
        assert!(settings.initialize_at(&path).is_err());
        assert!(settings.save_at(&path).is_err());
        assert_eq!(fs::read_to_string(&path).unwrap(), edited);
    }
}
