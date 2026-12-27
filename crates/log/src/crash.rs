//! Small local diagnostic reports, independent of the log writer and its lock.
use super::{Component, directory, regular, timestamp};
use std::fs::{self, File};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::Once;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::SystemTime;

const KEEP: usize = 10;
const MAX_REPORT: usize = 8192;
const PROBLEM: &str = "MKX Hub recording error v1\n";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RecordingError {
    GameSave,
    ReadSlot,
    ArchiveWrite,
    ScoreWrite,
}

impl RecordingError {
    fn parse(value: &str) -> Option<Self> {
        match value {
            "GameSave" => Some(Self::GameSave),
            "ReadSlot" => Some(Self::ReadSlot),
            "ArchiveWrite" => Some(Self::ArchiveWrite),
            "ScoreWrite" => Some(Self::ScoreWrite),
            _ => None,
        }
    }

    pub fn save(self, root: &Path) -> io::Result<()> {
        self.save_at(root, None)
    }

    pub fn save_at(self, root: &Path, path: Option<&Path>) -> io::Result<()> {
        let mut text = format!(
            "{PROBLEM}time={}\ncomponent=Plugin\nversion={}\noperation={self:?}\n",
            timestamp(),
            env!("CARGO_PKG_VERSION")
        );
        if let Some(masked) = path.and_then(super::paths::recording) {
            text.push_str("path=");
            text.push_str(&masked);
            text.push('\n');
        }
        save(root, "plugin-recording-", &text)
    }
}
const SIGNATURE: &str = "MKX Hub panic v1\n";

pub fn report_directory(root: &Path) -> io::Result<PathBuf> {
    let dir = directory(root)?.join("crash");
    match fs::create_dir(&dir) {
        Err(e) if e.kind() != io::ErrorKind::AlreadyExists => return Err(e),
        _ => {}
    }
    regular(&dir, true)?;
    Ok(dir)
}

const STARTUP: &str = "MKX Hub startup v1\n";

const GAME_EXIT: &str = "MKX Hub game exit v1\n";

/// Reports and feedback URLs accept only our release tags, never free-form
/// identifiers from plugin messages or a file edited outside the hub.
pub fn valid_version(version: &str) -> bool {
    fn number(part: &str) -> bool {
        part.len() <= 5 && part.bytes().all(|b| b.is_ascii_digit()) && part.parse::<u16>().is_ok()
    }
    let base = match version
        .split_once("-beta.")
        .or_else(|| version.split_once("-rc."))
    {
        Some((base, n)) if number(n) => base,
        Some(_) => return false,
        None => version,
    };
    base.split('.').count() == 3 && base.split('.').all(number)
}

// Only recognize specific exception statuses. An arbitrary nonzero exit,
// Ctrl+C or a lost IPC channel says nothing about a game crash.
fn exception(code: u32) -> bool {
    matches!(
        code,
        0xc0000005 | // access violation
        0xc000001d | // illegal instruction
        0xc0000094 | // integer division by zero
        0xc00000fd | // stack overflow
        0xc0000374 | // heap corruption
        0xc0000409 | // fail fast
        0xc0000602 | // fail fast exception
        0xe06d7363 // unhandled C++ exception
    )
}

pub(super) fn valid_offsets(offsets: &[u32]) -> bool {
    (1..=24).contains(&offsets.len()) && offsets.iter().all(|v| (0x1000..0x0400_0000).contains(v))
}

fn stack_line(offsets: &[u32], key: &str) -> String {
    if !valid_offsets(offsets) {
        return String::new();
    }
    let items = offsets
        .iter()
        .map(|v| format!("{v:08X}"))
        .collect::<Vec<_>>()
        .join(",");
    format!("{key}={items}\n")
}

fn valid_stack(line: &str, key: &str) -> bool {
    let Some(list) = line.strip_prefix(key) else {
        return false;
    };
    list.split(',').count() <= 24
        && list.split(',').all(|field| {
            field.len() == 8
                && field.bytes().all(|c| c.is_ascii_hexdigit())
                && u32::from_str_radix(field, 16).is_ok_and(|v| valid_offsets(&[v]))
        })
}

/// The exit status cannot identify the faulting module.
pub fn game_exit(root: &Path, code: u32, plugin: &str, offsets: &[u32]) -> io::Result<()> {
    if !exception(code) || !valid_version(plugin) {
        return Ok(());
    }
    let stack = stack_line(offsets, "plugin_rva");
    let report = format!(
        "{GAME_EXIT}time={}\ncomponent=Game\nversion={}\nplugin={plugin}\nexit=0x{code:08X}\n{stack}",
        timestamp(),
        env!("CARGO_PKG_VERSION")
    );
    save(root, "game-exit-", &report)
}

macro_rules! startup_issues {
    ($($issue:ident),+ $(,)?) => {
        /// Only fixed diagnostic codes may leave the plugin.
        #[derive(Clone, Copy, Debug, PartialEq, Eq)]
        pub enum StartupIssue { $($issue),+ }
        impl StartupIssue {const ALL: &'static [Self] = &[$(Self::$issue),+];}
    }
}
startup_issues! {
    SmoothScenes,
    RecordingStart,
    RecordingSave,
    RecordingSaved,
    GameThread,
    Playback,
    ReplayNames,
    PracticeReset,
    Reaction,
    DamageRow,
    Backdrop,
    BlockPanel,
    Indicators,
    Shaders,
    Present,
    OverlayInput,
    RoundResult,
    RecordingPreference,
}

#[derive(Debug, Default)]
pub struct StartupIssues(Vec<StartupIssue>);

impl StartupIssues {
    pub fn record(&mut self, issue: StartupIssue) {
        if !self.0.contains(&issue) {
            self.0.push(issue);
        }
    }

    pub fn save(
        self,
        root: &Path,
        protocol: u32,
        build_timestamp: u32,
        image_size: u32,
    ) -> io::Result<()> {
        if self.0.is_empty() {
            return Ok(());
        }
        let report = format!(
            "{STARTUP}time={}\ncomponent=Plugin\nversion={}\nipc={protocol}\ngame={build_timestamp:08x}-{image_size:08x}\nunavailable={:?}\n",
            timestamp(),
            env!("CARGO_PKG_VERSION"),
            self.0
        );
        save(root, "plugin-startup-", &report)
    }
}

fn prefix(component: Component) -> &'static str {
    match component {
        Component::Launcher => "launcher-panic-",
        Component::Plugin => "plugin-panic-",
    }
}

fn rotate(root: &Path, component: Component) -> io::Result<()> {
    if matches!(component, Component::Plugin) {
        rotate_kind(root, "plugin-recording-")?;
        rotate_kind(root, "plugin-startup-")?;
    } else {
        rotate_kind(root, "game-exit-")?;
    }
    rotate_kind(root, prefix(component))
}

// Keep startup diagnostics separate so repeated failures cannot evict panic reports.
fn read_small(path: &Path) -> Option<String> {
    use std::io::Read;
    regular(path, false).ok()?;
    let file = File::open(path).ok()?;
    if file.metadata().ok()?.len() > MAX_REPORT as u64 {
        return None;
    }
    let mut text = String::new();
    file.take(MAX_REPORT as u64 + 1)
        .read_to_string(&mut text)
        .ok()?;
    (text.len() <= MAX_REPORT).then_some(text)
}

fn rotate_kind(root: &Path, prefix: &str) -> io::Result<()> {
    let dir = directory(root)?.join("crash");
    regular(&dir, true)?;
    let mut reports = Vec::new();
    for entry in fs::read_dir(dir)?.flatten() {
        let path = entry.path();
        let Some(id) = path
            .file_name()
            .and_then(|n| n.to_str())
            .and_then(|n| n.strip_prefix(prefix))
            .and_then(|n| n.strip_suffix(".txt"))
        else {
            continue;
        };
        let mut fields = id.split('-');
        if !matches!((fields.next(), fields.next(), fields.next(), fields.next()),
            (Some(t), Some(p), Some(i), None) if t.parse::<u128>().is_ok() && p.parse::<u32>().is_ok() && i.parse::<u32>().is_ok())
            || !read_small(&path).is_some_and(|text| validate(&text, prefix).is_some())
        {
            continue;
        }
        reports.push((entry.metadata()?.modified()?, path));
    }
    reports.sort_unstable_by(|a, b| b.cmp(a));
    for (_, path) in reports.into_iter().skip(KEEP) {
        let _ = fs::remove_file(path);
    }
    Ok(())
}

fn save(root: &Path, prefix: &str, report: &str) -> io::Result<()> {
    static SERIAL: AtomicU32 = AtomicU32::new(0);
    let elapsed = SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .unwrap_or_default();
    let destination = report_directory(root)?.join(format!(
        "{}{}-{}-{}.txt",
        prefix,
        elapsed.as_nanos(),
        std::process::id(),
        SERIAL.fetch_add(1, Ordering::Relaxed)
    ));
    let mut text = report.trim_end_matches('\n').to_owned();
    super::context::append(&mut text);
    text.push('\n');
    if validate(&text, prefix).is_none() {
        return Err(io::ErrorKind::InvalidData.into());
    }
    File::create_new(destination)?.write_all(text.as_bytes())
}

#[cfg(windows)]
fn panic_stack() -> String {
    use windows_sys::Win32::System::Diagnostics::Debug::{
        RtlCaptureStackBackTrace, RtlPcToFileHeader,
    };
    fn image(pc: *const std::ffi::c_void) -> usize {
        let mut base = std::ptr::null_mut();
        // SAFETY: resolve only the address of this function or a captured frame.
        unsafe { RtlPcToFileHeader(pc, &mut base) as usize }
    }
    let base = image(panic_stack as *const () as *const _);
    if base == 0 {
        return String::new();
    }
    let mut frames = [std::ptr::null_mut(); 48];
    // SAFETY: writable fixed array, sized for every requested frame.
    let count = unsafe {
        RtlCaptureStackBackTrace(
            1,
            frames.len() as u32,
            frames.as_mut_ptr(),
            std::ptr::null_mut(),
        )
    };
    let offsets = frames
        .into_iter()
        .take(count as usize)
        .filter(|pc| image(*pc) == base)
        .filter_map(|pc| u32::try_from((pc as usize).checked_sub(base)?).ok())
        .take(24)
        .collect::<Vec<_>>();
    stack_line(&offsets, "module_rva")
}

fn write_report(
    root: &Path,
    component: Component,
    site: Option<(&str, u32, u32)>,
) -> io::Result<()> {
    // No panic payload, thread name, user values or absolute build paths.
    let (path, line, column) = site.unwrap_or(("", 0, 0));
    let source = path
        .rsplit(['/', '\\'])
        .next()
        .filter(|s| valid_source(s))
        .unwrap_or("unknown");
    #[cfg(windows)]
    let frames = panic_stack();
    #[cfg(not(windows))]
    let frames = "";
    let report = format!(
        "{SIGNATURE}time={}\ncomponent={component:?}\nversion={}\nsource={source}:{line}:{column}\n{frames}",
        timestamp(),
        env!("CARGO_PKG_VERSION")
    );
    save(root, prefix(component), &report)
}

/// Snapshot for preview. Keep the same bytes when the user chooses to share.
#[derive(Debug)]
pub struct Report {
    pub name: String,
    pub text: String,
    pub issues: Vec<StartupIssue>,
    pub plugin_version: Option<String>,
    pub game_exit: bool,
    pub recording_error: Option<RecordingError>,
}

/// Ignore unrecognized files in the portable folder, including extra lines in
/// otherwise valid reports. The caller never needs to open a path from the UI.
pub fn latest_report(root: &Path) -> Option<Report> {
    let dir = directory(root).ok()?.join("crash");
    regular(&dir, true).ok()?;
    fs::read_dir(dir)
        .ok()?
        .flatten()
        .filter_map(|entry| {
            let path = entry.path();
            let name = path.file_name()?.to_str()?;
            let (kind, id) = KINDS
                .into_iter()
                .find_map(|p| Some((p, name.strip_prefix(p)?.strip_suffix(".txt")?)))?;
            let mut parts = id.split('-');
            let stamp = parts.next()?.parse::<u128>().ok()?;
            parts.next()?.parse::<u32>().ok()?;
            let seq = parts.next()?.parse::<u32>().ok()?;
            if parts.next().is_some() {
                return None;
            }
            let text = read_small(&path)?;
            let (version, issues, recording_error) = validate(&text, kind)?;
            let plugin_version = (kind != "launcher-panic-").then(|| version.to_owned());
            Some((
                (stamp, seq),
                Report {
                    name: name.to_owned(),
                    text,
                    issues,
                    plugin_version,
                    game_exit: kind == "game-exit-",
                    recording_error,
                },
            ))
        })
        .max_by_key(|item| item.0)
        .map(|(_, report)| report)
}

const KINDS: [&str; 5] = [
    "launcher-panic-",
    "plugin-panic-",
    "plugin-startup-",
    "game-exit-",
    "plugin-recording-",
];

/// Check the exact preview again at the ZIP boundary, without reopening its file.
pub fn shareable(text: &str) -> bool {
    KINDS.iter().any(|kind| validate(text, kind).is_some())
}

fn number(value: &str) -> bool {
    value.parse::<u32>().is_ok_and(|v| v.to_string() == value)
}

fn validate<'a>(
    text: &'a str,
    kind: &str,
) -> Option<(&'a str, Vec<StartupIssue>, Option<RecordingError>)> {
    if text.len() > MAX_REPORT {
        return None;
    }
    let mut problem = None;
    let (signature, component) = match kind {
        "game-exit-" => (GAME_EXIT, "component=Game"),
        "plugin-recording-" => (PROBLEM, "component=Plugin"),
        "plugin-startup-" => (STARTUP, "component=Plugin"),
        "plugin-panic-" => (SIGNATURE, "component=Plugin"),
        "launcher-panic-" => (SIGNATURE, "component=Launcher"),
        _ => return None,
    };
    let mut issues = Vec::new();
    let body = text.strip_prefix(signature)?.strip_suffix('\n')?;
    let core = if let Some((core, context)) = body.split_once("\nplatform=") {
        if !super::context::valid(context) {
            return None;
        }
        core
    } else {
        body
    };
    let mut fields = core.split('\n');
    let time = fields.next()?.strip_prefix("time=")?;
    let pattern = b"####-##-## ##:##:##.###";
    if !(time.len() == 13 && time.bytes().all(|c| c.is_ascii_digit())
        || time.len() == pattern.len()
            && time.bytes().zip(pattern).all(|(c, &p)| {
                if p == b'#' {
                    c.is_ascii_digit()
                } else {
                    c == p
                }
            }))
    {
        return None;
    }
    if fields.next()? != component {
        return None;
    }
    let version = fields.next()?.strip_prefix("version=")?;
    if !valid_version(version) {
        return None;
    }
    if kind == "game-exit-" {
        let plugin = fields.next()?.strip_prefix("plugin=")?;
        let value = fields.next()?.strip_prefix("exit=0x")?;
        if !valid_version(plugin)
            || value.len() != 8
            || !exception(u32::from_str_radix(value, 16).ok()?)
            || fields
                .next()
                .is_some_and(|field| !valid_stack(field, "plugin_rva="))
            || fields.next().is_some()
        {
            return None;
        }
        return Some((plugin, issues, None));
    }
    if kind == "plugin-recording-" {
        problem = Some(RecordingError::parse(
            fields.next()?.strip_prefix("operation=")?,
        )?);
        if let Some(line) = fields.next()
            && !super::paths::valid(line.strip_prefix("path=")?)
        {
            return None;
        }
    } else if kind == "plugin-startup-" {
        if !number(fields.next()?.strip_prefix("ipc=")?) {
            return None;
        }
        let (stamp, size) = fields.next()?.strip_prefix("game=")?.split_once('-')?;
        for part in [stamp, size] {
            if part.len() != 8 || !part.bytes().all(|b| b.is_ascii_hexdigit()) {
                return None;
            }
        }
        let codes = fields
            .next()?
            .strip_prefix("unavailable=[")?
            .strip_suffix(']')?;
        for code in codes.split(", ") {
            let item = *StartupIssue::ALL
                .iter()
                .find(|item| format!("{item:?}") == code)?;
            if issues.contains(&item) {
                return None;
            }
            issues.push(item);
        }
    } else {
        let mut site = fields.next()?.strip_prefix("source=")?.split(':');
        let file = site.next()?;
        if file != "unknown" && !valid_source(file) {
            return None;
        }
        if !number(site.next()?)
            || !number(site.next()?)
            || site.next().is_some()
            || fields
                .next()
                .is_some_and(|field| !valid_stack(field, "module_rva="))
        {
            return None;
        }
    }
    fields
        .next()
        .is_none()
        .then_some((version, issues, problem))
}

// A basename supplied by an edited report could itself be a nickname or Steam ID.
// New or external sources fall back to "unknown" until explicitly approved.
fn valid_source(s: &str) -> bool {
    const SOURCES: &[&str] = &[
        "account.rs",
        "addr.rs",
        "advantage.rs",
        "archive.rs",
        "art.rs",
        "association.rs",
        "badge.rs",
        "brand.rs",
        "calls.rs",
        "combo.rs",
        "connection.rs",
        "context.rs",
        "environment.rs",
        "loader.rs",
        "paths.rs",
        "crash.rs",
        "damage.rs",
        "diagnostics.rs",
        "drop_tests.rs",
        "fade.rs",
        "fault.rs",
        "feedback.rs",
        "frame.rs",
        "hook.rs",
        "hud.rs",
        "icons.rs",
        "index.rs",
        "install.rs",
        "instance.rs",
        "ipc.rs",
        "labels.rs",
        "lib.rs",
        "library.rs",
        "live.rs",
        "main.rs",
        "match_data.rs",
        "merge.rs",
        "mkxr.rs",
        "modes.rs",
        "mods.rs",
        "names.rs",
        "overlay.rs",
        "panel.rs",
        "pause.rs",
        "playback.rs",
        "plugin.rs",
        "preflight.rs",
        "publish.rs",
        "readiness.rs",
        "recent.rs",
        "recording.rs",
        "relocate.rs",
        "replay.rs",
        "round.rs",
        "save.rs",
        "search.rs",
        "session.rs",
        "settings.rs",
        "speed.rs",
        "startup.rs",
        "tray.rs",
        "version.rs",
        "view.rs",
        "win.rs",
        "window.rs",
    ];
    SOURCES.contains(&s)
}

pub(super) fn install(root: &Path, component: Component) {
    static INSTALL: Once = Once::new();
    INSTALL.call_once(|| {
        let _ = rotate(root, component);
        let root = root.to_owned();
        let previous = std::panic::take_hook();
        std::panic::set_hook(Box::new(move |info| {
            let site = info.location().map(|l| (l.file(), l.line(), l.column()));
            let _ = write_report(&root, component, site);
            previous(info);
        }));
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn panic_report_omits_payload_and_works_while_log_is_locked() {
        const CHILD: &str = "MKX_LOG_PANIC_TEST_DIR";
        if let Some(dir) = std::env::var_os(CHILD) {
            let root = PathBuf::from(dir);
            let component = if root.ends_with("plugin") {
                Component::Plugin
            } else {
                Component::Launcher
            };
            crate::start(&root, component).unwrap();
            crate::line("replay started");
            crate::line(r"replay started C:\Users\Ivan\match.mkxr 76561198000000000 192.0.2.1");
            crate::line("overlay window open");
            crate::line("nick=Иван\nsecret=token");
            let _log = crate::LOG.lock().unwrap();
            assert!(
                std::panic::catch_unwind(|| panic!("nick 76561198000000000 192.0.2.1")).is_err()
            );
            return;
        }
        let tmp = tempfile::tempdir().unwrap();
        for name in ["launcher", "plugin"] {
            let root = tmp.path().join(name);
            fs::create_dir(&root).unwrap();
            let result = std::process::Command::new(std::env::current_exe().unwrap())
                .args([
                    "--exact",
                    "crash::tests::panic_report_omits_payload_and_works_while_log_is_locked",
                ])
                .env(CHILD, &root)
                .output()
                .unwrap();
            assert!(result.status.success());
            let files: Vec<_> = fs::read_dir(report_directory(&root).unwrap())
                .unwrap()
                .collect();
            assert_eq!(files.len(), 1);
            let text = fs::read_to_string(files[0].as_ref().unwrap().path()).unwrap();
            assert!(text.contains("source=crash.rs:") && text.to_lowercase().contains(name));
            assert!(shareable(&text));
            assert!(
                text.contains("state=replay\noverlay=open\nevents=ReplayStarted,OverlayOpen\n")
            );
            #[cfg(windows)]
            assert!(text.contains("module_rva=") && text.contains("platform=windows-x64"));
            for token in [
                "nick",
                "Ivan",
                "Иван",
                "secret",
                "76561198000000000",
                "192.0.2.1",
                "/",
                "\\",
            ] {
                assert!(!text.contains(token));
            }
        }
    }

    #[test]
    fn report_fields_reject_personal_data_and_forged_headers() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        write_report(
            root,
            Component::Plugin,
            Some((r"C:\Users\Ivan\76561198000000000.rs", 1, 2)),
        )
        .unwrap();
        let report = latest_report(root).unwrap();
        assert!(report.text.contains("source=unknown:1:2"));
        let foreign = report_directory(root)
            .unwrap()
            .join("plugin-panic-1-2-3.txt");
        let text = report.text.replace("unknown:1:2", "Ivan.rs:1:2");
        fs::write(&foreign, &text).unwrap();
        for bad in [
            "Ivan.rs",
            "76561198000000000.rs",
            "User_name.rs",
            "Иван.rs",
            "unknown:0000000000000000000001",
            r"C:\Users\Ivan\main.rs",
            "192.0.2.1",
        ] {
            assert!(!shareable(
                &report.text.replace("unknown:1:2", &format!("{bad}:1:2"))
            ));
        }
        for _ in 0..KEEP + 2 {
            write_report(root, Component::Plugin, None).unwrap();
        }
        rotate(root, Component::Plugin).unwrap();
        assert_eq!(fs::read_to_string(foreign).unwrap(), text);
        assert!(
            fs::read_dir(report_directory(root).unwrap())
                .unwrap()
                .count()
                == KEEP + 1
        );
    }

    #[test]
    fn recording_problems_are_typed_and_bounded() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        for problem in [
            RecordingError::GameSave,
            RecordingError::ReadSlot,
            RecordingError::ArchiveWrite,
            RecordingError::ScoreWrite,
        ] {
            problem.save(root).unwrap();
            let report = latest_report(root).unwrap();
            assert_eq!(report.recording_error, Some(problem));
            assert!(shareable(&report.text));
            assert!(!shareable(
                &report.text.replace(&format!("{problem:?}"), "Ivan")
            ));
            assert!(!shareable(&format!(
                "{}platform=windows-x64-12345\nextra=secret\n",
                report.text
            )));
        }
        let current = latest_report(root).unwrap();
        fs::write(
            report_directory(root).unwrap().join(&current.name),
            "X".repeat(MAX_REPORT + 1),
        )
        .unwrap();
        assert_ne!(latest_report(root).unwrap().name, current.name);
    }

    #[test]
    fn only_bounded_module_offsets_may_be_attached() {
        let root = tempfile::tempdir().unwrap();
        game_exit(root.path(), 0xc0000005, "1.2.3", &[0x1000, 0xabcdef]).unwrap();
        let report = latest_report(root.path()).unwrap();
        assert!(report.text.contains("plugin_rva=00001000,00ABCDEF\n"));
        for bad in [
            "00000000",
            "FFFFFFFF",
            "76561198000000000",
            "C:\\Users\\Ivan",
            "00001000\nextra=secret",
            &"00001000,".repeat(25),
        ] {
            assert!(
                validate(&report.text.replace("00001000,00ABCDEF", bad), "game-exit-").is_none()
            );
        }
        assert!(stack_line(&[0xffff_ffff], "plugin_rva").is_empty());
    }

    #[test]
    fn only_known_exception_statuses_create_game_reports() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        for code in [0, 1, 42, 259, 0xc000013a, 0xffffffff] {
            game_exit(root, code, "1.2.3", &[]).unwrap();
        }
        game_exit(root, 0xc0000005, "1.2.3\nnick=Ivan", &[]).unwrap();
        assert!(latest_report(root).is_none());
        for _ in 0..KEEP + 2 {
            game_exit(root, 0xc0000005, "1.2.3", &[]).unwrap();
        }
        let report = latest_report(root).unwrap();
        assert!(report.game_exit);
        assert!(report.text.contains("plugin=1.2.3\nexit=0xC0000005\n"));
        assert_eq!(report.plugin_version.as_deref(), Some("1.2.3"));
        for bad in [
            report.text.replace("1.2.3", "1.2.3\nnick=Ivan"),
            report.text.replace("C0000005", "00000001"),
            report.text.replace("Game", "Plugin"),
        ] {
            assert!(validate(&bad, "game-exit-").is_none());
        }
        rotate(root, Component::Plugin).unwrap();
        assert_eq!(
            fs::read_dir(report_directory(root).unwrap())
                .unwrap()
                .count(),
            KEEP + 2
        );
        rotate(root, Component::Launcher).unwrap();
        assert_eq!(
            fs::read_dir(report_directory(root).unwrap())
                .unwrap()
                .count(),
            KEEP
        );
    }

    #[test]
    fn preview_ignores_foreign_and_appended_content() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        write_report(root, Component::Launcher, Some(("main.rs", 1, 2))).unwrap();
        let first = latest_report(root).unwrap();
        assert!(first.issues.is_empty() && first.plugin_version.is_none());
        let mut issues = StartupIssues::default();
        issues.record(StartupIssue::Playback);
        issues.save(root, 1, 2, 3).unwrap();
        let second = latest_report(root).unwrap();
        assert_eq!(second.issues, [StartupIssue::Playback]);
        assert_eq!(
            second.plugin_version.as_deref(),
            Some(env!("CARGO_PKG_VERSION"))
        );
        let file = report_directory(root).unwrap().join(second.name);
        for bad in [
            format!("{}nick=Ivan\n", second.text),
            second.text.replace("Playback", "Ivan"),
            second.text.replace("Playback", "192.0.2.1"),
            second.text.replace("Playback", "76561198000000000"),
        ] {
            fs::write(&file, bad).unwrap();
            assert_eq!(latest_report(root).unwrap().name, first.name);
        }
    }

    #[test]
    fn report_versions_accept_stable_numbered_beta_and_release_candidates() {
        assert!(valid_version(env!("CARGO_PKG_VERSION")));
        for version in [
            "1.0.0",
            "1.0.0-beta.1",
            "1.0.1-beta.23",
            "1.0.0-rc.1",
            "1.0.1-rc.23",
        ] {
            assert!(valid_version(version));
        }
        for bad in [
            "1.2.3-beta.",
            "1.2.3-beta.1&body=hidden",
            "1.2.3-beta.user",
            "1.2.3-beta.1\nextra",
            "1.2.3-beta.65536",
            "1.2.3-beta.1.1",
            "1.2.3-beta.1-beta.1",
            "1.2.3-rc.",
            "1.2.3-rc.1&body=hidden",
            "1.2.3-rc.user",
            "1.2.3-rc.65536",
            "1.2.3-beta.1-rc.1",
            "1.2.3-rc.1-beta.1",
            "1.2.3-rc.1\nextra",
            "1.2.3+name",
            "1.2.3.4",
        ] {
            assert!(!valid_version(bad));
        }
    }

    #[test]
    fn startup_does_not_replace_an_obstructed_report_directory() {
        let tmp = tempfile::tempdir().unwrap();
        let blocked = directory(tmp.path()).unwrap().join("crash");
        fs::write(&blocked, "untouched").unwrap();
        let mut issues = StartupIssues::default();
        issues.record(StartupIssue::RecordingSave);
        assert!(issues.save(tmp.path(), 1, 2, 3).is_err());
        assert_eq!(fs::read_to_string(blocked).unwrap(), "untouched");
    }

    #[test]
    fn startup_reports_are_grouped_private_and_rotated_separately() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("Ivan");
        fs::create_dir(&root).unwrap();
        StartupIssues::default().save(&root, 1, 2, 3).unwrap();
        assert!(!root.join("logs").exists());
        let dir = report_directory(&root).unwrap();
        fs::write(
            root.join("logs/plugin.log"),
            r"C:\Users\Ivan\nick 76561198000000000 192.0.2.1",
        )
        .unwrap();
        for _ in 0..KEEP + 2 {
            let mut issues = StartupIssues::default();
            issues.record(StartupIssue::OverlayInput);
            issues.record(StartupIssue::OverlayInput);
            issues.record(StartupIssue::Playback);
            issues.save(&root, 1, 2, 3).unwrap();
        }
        assert_eq!(fs::read_dir(&dir).unwrap().count(), KEEP + 2);
        for entry in fs::read_dir(&dir).unwrap() {
            let text = fs::read_to_string(entry.unwrap().path()).unwrap();
            assert!(text.starts_with(STARTUP));
            assert!(
                text.contains(
                    "ipc=1\ngame=00000002-00000003\nunavailable=[OverlayInput, Playback]\n"
                )
            );
            for token in ["Ivan", "nick", "76561198000000000", "192.0.2.1", "/", "\\"] {
                assert!(!text.contains(token));
            }
        }
        write_report(&root, Component::Plugin, None).unwrap();
        let other = dir.join("plugin-startup-4-5-6.txt");
        fs::write(&other, "foreign").unwrap();
        rotate(&root, Component::Plugin).unwrap();
        assert_eq!(fs::read_dir(&dir).unwrap().count(), KEEP + 2);
        assert_eq!(fs::read_to_string(other).unwrap(), "foreign");
    }

    #[test]
    fn rotate_only_recognized_reports_of_this_component() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        let dir = report_directory(root).unwrap();
        let foreign = dir.join("launcher-panic-1-2-3.txt");
        fs::write(&foreign, "keep").unwrap();
        for _ in 0..KEEP + 3 {
            write_report(
                root,
                Component::Launcher,
                Some((r"C:\Users\Ivan\main.rs", 12, 4)),
            )
            .unwrap();
        }
        write_report(root, Component::Plugin, None).unwrap();
        rotate(root, Component::Launcher).unwrap();
        assert_eq!(fs::read_to_string(foreign).unwrap(), "keep");
        assert_eq!(fs::read_dir(&dir).unwrap().count(), KEEP + 2);
        for f in fs::read_dir(dir).unwrap().flatten() {
            assert!(!fs::read_to_string(f.path()).unwrap().contains("Ivan"));
        }
    }
}
