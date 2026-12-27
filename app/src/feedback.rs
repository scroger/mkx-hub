//! Feedback stays local until a user chooses to open a GitHub form.
use crate::{
    settings,
    ui::{FeedbackAction, MainWindow, NoticeKind},
    win,
};
use mkx_locale::tr;
use slint::ComponentHandle;
use std::{
    io::{self, Cursor, Read, Write},
    path::{Path, PathBuf},
};

pub(crate) fn functions(issues: &[mkx_log::StartupIssue], english: bool) -> String {
    use mkx_log::StartupIssue::*;
    let mut names = Vec::new();
    for issue in issues {
        let (ru, en) = match issue {
            SmoothScenes => ("60 FPS в меню и роликах", "60 FPS menus and cinematics"),
            RecordingPreference => (
                "запись при выключенной настройке MKX",
                "recording with MKX recording turned off",
            ),
            RecordingStart | RecordingSave | RecordingSaved => {
                ("автозапись", "automatic recording")
            }
            GameThread | Playback => ("просмотр записей", "replay playback"),
            ReplayNames => ("имена игроков в повторе", "player names in replays"),
            PracticeReset => ("фреймдата в тренировке", "practice frame data"),
            Reaction | DamageRow => ("фреймдата при ударе", "frame data on contact"),
            Backdrop => ("подложка фреймдаты", "frame data backdrop"),
            BlockPanel => ("счётчик преимущества на блоке", "block advantage counter"),
            Indicators | Shaders | Present => (
                "индикаторы повтора и оверлей",
                "replay indicators and overlay",
            ),
            OverlayInput => ("управление оверлеем", "overlay controls"),
            RoundResult => ("определение счёта", "round scoring"),
        };
        let name = if english { en } else { ru };
        if !names.contains(&name) {
            names.push(name);
        }
    }
    names.join(", ")
}

fn url(idea: bool, plugin: &str, build: &str) -> String {
    let template = if idea {
        "feature_request"
    } else {
        "bug_report"
    };
    let version = env!("CARGO_PKG_VERSION");
    let mut link = format!(
        "{}/issues/new?template={template}.yml&version={version}",
        env!("CARGO_PKG_REPOSITORY")
    );
    // The game process supplies the version. Never pass arbitrary IPC data as URL parameters.
    if mkx_log::valid_version(plugin) {
        link.push_str(&format!("&plugin={plugin}"));
    }
    if (4..=6).contains(&build.len()) && build.bytes().all(|b| b.is_ascii_digit()) {
        link.push_str(&format!("&windows=Windows%20build%20{build}"));
    }
    link
}

fn package(root: &Path, text: &str, previous: &str) -> io::Result<PathBuf> {
    if !mkx_log::shareable(text) {
        return Err(io::ErrorKind::InvalidData.into());
    }
    let dir = mkx_log::directory(root)?;
    let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
    zip.start_file(
        "report.txt",
        zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored),
    )?;
    zip.write_all(text.as_bytes())?;
    let bytes = zip.finish()?.into_inner();
    // Only reuse an unchanged copy of this exact preview. Never overwrite
    // or delete a file that someone replaced after the first attempt.
    if previous.starts_with("MKX-Hub-report-")
        && previous.ends_with(".zip")
        && previous
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'.' | b'-' | b'_'))
    {
        let path = dir.join(previous);
        if matches_package(&path, &bytes) {
            return Ok(path);
        }
    }
    let mut tmp = tempfile::NamedTempFile::new_in(&dir)?;
    tmp.write_all(&bytes)?;
    tmp.as_file().sync_all()?;
    let path = dir.join(format!(
        "MKX-Hub-report-{}.zip",
        tmp.path()
            .file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .trim_start_matches('.')
    ));
    tmp.persist_noclobber(&path).map_err(|e| e.error)?;
    Ok(path)
}

fn matches_package(path: &Path, expected: &[u8]) -> bool {
    use std::os::windows::fs::MetadataExt;
    let Ok(meta) = path.symlink_metadata() else {
        return false;
    };
    if !meta.is_file() || meta.file_attributes() & 0x400 != 0 || meta.len() != expected.len() as u64
    {
        return false;
    }
    let Ok(file) = std::fs::File::open(path) else {
        return false;
    };
    let mut actual = Vec::with_capacity(expected.len());
    file.take(expected.len() as u64 + 1)
        .read_to_end(&mut actual)
        .is_ok()
        && actual == expected
}

fn copy_text(text: &str) -> bool {
    if text.is_empty() {
        return false;
    }
    // Never sleep on the UI thread if another process owns the clipboard.
    let Ok(_clipboard) = clipboard_win::Clipboard::new() else {
        return false;
    };
    clipboard_win::raw::set_string(text).is_ok()
}

pub(crate) fn install(ui: &MainWindow) {
    install_form(ui, settings::data_dir(), win::reveal_file, win::open_form);
    install_folder(ui);
}

/// Windows reports store local wall time. Older portable reports use Unix milliseconds.
pub(crate) fn report_time(text: &str) -> String {
    let Some(time) = text
        .lines()
        .nth(1)
        .and_then(|line| line.strip_prefix("time="))
    else {
        return String::new();
    };
    if time.len() == 13
        && time.bytes().all(|c| c.is_ascii_digit())
        && let Ok(ms) = time.parse::<i64>()
    {
        return mkx_archive::search::timestamp_label(ms / 1000);
    }
    // Only the timestamp from a validated report is displayed, never the
    // file creation date, which can change when a backup is restored.
    if time.len() != 23 || !time.is_ascii() {
        return String::new();
    }
    format!(
        "{}.{}.{}  {}",
        &time[8..10],
        &time[5..7],
        &time[..4],
        &time[11..19]
    )
}

pub(crate) fn cancel(ui: &MainWindow) {
    // A previous attempt must not dismiss a report opened in the meantime.
    ui.set_report_job(ui.get_report_job().wrapping_add(1));
    ui.set_report_busy(false);
}

fn browser_error() -> String {
    tr!(
        "Не удалось открыть GitHub. Скопируйте ссылку и вставьте её в браузер.",
        "Could not open GitHub. Copy the link and paste it into your browser."
    )
    .to_string()
}

fn open_attachment(
    ui: &MainWindow,
    path: PathBuf,
    link: String,
    show_only: bool,
    reveal: fn(&Path) -> bool,
    browse: fn(&str) -> bool,
) {
    use std::{cell::Cell, rc::Rc};
    let name = path
        .file_name()
        .unwrap_or_default()
        .to_string_lossy()
        .into_owned();
    let show = show_only || ui.get_report_zip().as_str() != name;
    ui.set_report_zip(name.clone().into());
    ui.set_report_link(link.as_str().into());
    let ticket = ui.get_report_job();
    // An unavailable Explorer must not prevent the browser from opening.
    // These callbacks run on the UI thread, in either order.
    let results = Rc::new(Cell::new([
        (!show).then_some(true),
        show_only.then_some(true),
    ]));
    let finish = move |ui: &MainWindow, index: usize, ok: bool| {
        if ui.get_report_job() != ticket || !ui.get_reviewing() {
            return;
        }
        let mut both = results.get();
        both[index] = Some(ok);
        results.set(both);
        let [Some(folder), Some(browser)] = both else {
            return;
        };
        ui.set_report_busy(false);
        if !folder {
            let mut message = tr!(
                format,
                "Проводник не открылся. ZIP сохранён в папке logs в данных хаба.\n{name}",
                "File Explorer did not open. The ZIP is in the logs folder in the hub data directory.\n{name}"
            );
            if !browser {
                message.push('\n');
                message.push_str(&browser_error());
            }
            ui.set_report_error(message.into());
        } else if !browser {
            ui.set_report_error(browser_error().into());
        } else if !show_only {
            ui.invoke_dismiss_report();
            ui.invoke_notify(
                NoticeKind::Info,
                tr!(
                    "ZIP готов. При желании прикрепите его к форме GitHub.",
                    "ZIP ready. You can attach it to the GitHub form."
                )
                .into(),
            );
        }
    };
    if show {
        let done = finish.clone();
        win::shell(ui, move || reveal(&path), move |ui, ok| done(ui, 0, ok));
    }
    if !show_only {
        win::shell(ui, move || browse(&link), move |ui, ok| finish(ui, 1, ok));
    }
}

pub(crate) fn install_form(
    ui: &MainWindow,
    root: PathBuf,
    reveal: fn(&Path) -> bool,
    browse: fn(&str) -> bool,
) {
    ui.on_copy_text(|text| copy_text(&text));
    let weak = ui.as_weak();
    ui.on_feedback(move |action| {
        let Some(ui) = weak.upgrade() else { return };
        let report = matches!(action, FeedbackAction::Report | FeedbackAction::ShowZip);
        let version = if report {
            ui.get_report_version()
        } else {
            ui.get_live_version()
        };
        let link = url(
            action == FeedbackAction::Idea,
            &version,
            &win::windows_build(),
        );
        if !report {
            let fallback = link.clone();
            win::shell(
                &ui,
                move || browse(&link),
                move |ui, opened| {
                    if !opened {
                        ui.invoke_warning(
                            browser_error().into(),
                            crate::ui::NoticeAction::CopyLink,
                            fallback.into(),
                        );
                    }
                },
            );
            return;
        }
        if !ui.get_reviewing() || ui.get_report_busy() {
            return;
        }
        let ticket = ui.get_report_job().wrapping_add(1);
        ui.set_report_job(ticket);
        ui.set_report_busy(true);
        ui.set_report_error(Default::default());
        let root = root.clone();
        let text = ui.get_report_text().to_string();
        let previous = ui.get_report_zip().to_string();
        let show_only = action == FeedbackAction::ShowZip;
        win::off_ui(
            &ui,
            move || package(&root, &text, &previous).ok(),
            move |ui, path| {
                if ui.get_report_job() != ticket || !ui.get_reviewing() {
                    return;
                }
                let Some(path) = path else {
                    ui.set_report_busy(false);
                    ui.set_report_zip(Default::default());
                    ui.set_report_link(Default::default());
                    ui.set_report_error(
                        tr!(
                            "Не удалось подтвердить создание ZIP. Проверьте место на диске и доступ к папке logs.",
                            "Could not confirm ZIP creation. Check disk space and access to the logs folder."
                        ).into(),
                    );
                    return;
                };
                open_attachment(ui, path, link, show_only, reveal, browse);
            },
        );
    });
}

fn install_folder(ui: &MainWindow) {
    let weak = ui.as_weak();
    ui.on_report_folder(move || {
        let Some(ui) = weak.upgrade() else { return };
        let root = settings::data_dir();
        win::shell(
            &ui,
            move || mkx_log::report_directory(&root).is_ok_and(|dir| win::open_folder(&dir)),
            |ui, ok| {
                if !ok {
                    ui.invoke_notify(
                        NoticeKind::Warning,
                        tr!(
                            "Не удалось открыть папку отчётов.",
                            "Could not open the reports folder."
                        )
                        .into(),
                    );
                }
            },
        );
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn report_time_uses_the_local_timestamp_not_the_time_of_opening() {
        assert_eq!(
            report_time("MKX Hub game exit v1\ntime=2026-12-27 18:21:58.678\ncomponent=Game\n"),
            "27.12.2026  18:21:58"
        );
        assert_eq!(
            report_time("report\ntime=1798384918678\n"),
            mkx_archive::search::timestamp_label(1798384918)
        );
        assert!(report_time("no timestamp").is_empty());
    }

    #[test]
    fn only_versions_reach_forms() {
        for (idea, template) in [(true, "feature_request"), (false, "bug_report")] {
            assert!(url(idea, "1.0.0-beta.1", "").ends_with("&plugin=1.0.0-beta.1"));
            assert!(url(idea, "1.0.0-rc.1", "").ends_with("&plugin=1.0.0-rc.1"));
            assert_eq!(url(idea, "1.0.0-rc.1&body=hidden", ""), url(idea, "", ""));
            assert_eq!(url(idea, "1.0.0-beta.1&body=hidden", ""), url(idea, "", ""));
            let link = url(idea, "1.2.3", "26100");
            assert_eq!(
                link,
                format!(
                    "https://github.com/scroger/mkx-hub/issues/new?template={template}.yml&version={}&plugin=1.2.3&windows=Windows%20build%2026100",
                    env!("CARGO_PKG_VERSION")
                )
            );
            assert_eq!(
                url(idea, "1.0.0&body=nick", "12345&token"),
                url(idea, "", "")
            );
        }
    }
    #[test]
    fn retries_reuse_only_the_unmodified_preview() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        mkx_log::RecordingError::GameSave.save(root).unwrap();
        let report = mkx_log::latest_report(root).unwrap();
        let path = package(root, &report.text, "").unwrap();
        let name = path.file_name().unwrap().to_str().unwrap();
        assert_eq!(package(root, &report.text, name).unwrap(), path);
        assert!(package(root, "private", name).is_err());
        let mut modified = std::fs::read(&path).unwrap();
        modified[0] ^= 1;
        std::fs::write(&path, &modified).unwrap();
        assert_ne!(package(root, &report.text, name).unwrap(), path);
        assert_eq!(std::fs::read(&path).unwrap(), modified);
        std::fs::remove_file(&path).unwrap();
        assert!(package(root, &report.text, name).unwrap().is_file());
    }

    #[test]
    fn attachment_contains_only_preview() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        let dir = mkx_log::directory(root).unwrap();
        std::fs::write(dir.join("plugin.log"), "private").unwrap();
        let reports = mkx_log::report_directory(root).unwrap();
        std::fs::write(reports.join("local-plugin-1234.dmp"), "private dump").unwrap();
        for bad in ["", "private", "MKX Hub panic v1\nsource=Ivan.rs:1:1\n"] {
            assert!(package(root, bad, "").is_err());
        }
        for issue in [
            mkx_log::RecordingError::ArchiveWrite,
            mkx_log::RecordingError::ScoreWrite,
        ] {
            issue.save(root).unwrap();
            let preview = mkx_log::latest_report(root).unwrap().text;
            assert!(package(root, &format!("{preview}extra=secret\n"), "").is_err());
            assert!(!preview.contains("private"));
            let path = package(root, &preview, "").unwrap();
            let mut archive = zip::ZipArchive::new(std::fs::File::open(path).unwrap()).unwrap();
            assert_eq!(archive.len(), 1);
            let mut text = String::new();
            archive
                .by_name("report.txt")
                .unwrap()
                .read_to_string(&mut text)
                .unwrap();
            assert_eq!(text, preview);
        }
    }
}
