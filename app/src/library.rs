//! One worker per selected folder. Never block the UI on a rebuild.
use crate::ui::{MainWindow, NoticeKind};
use mkx_archive::Entry;
use mkx_locale::tr;
use notify::{RecursiveMode, Watcher};
use slint::Weak;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::mpsc::{self, Receiver, Sender};
use std::time::Duration;

pub(crate) fn folder_status(
    transfer: bool,
    report: mkx_archive::relocate::Report,
) -> (String, bool) {
    let partial = report.copied != 0 || report.remaining != 0;
    let text = if !transfer {
        tr!(
            "Папка изменена. Прежние записи оставлены на месте.",
            "Folder changed. Existing recordings left in place."
        )
        .to_owned()
    } else if partial {
        let mut message = tr!(
            format,
            "Новая папка выбрана. Перенесено файлов: {}.",
            "Folder changed. Files moved: {}.",
            report.moved
        );
        if report.copied != 0 {
            message.push_str(&tr!(
                format,
                "\nСкопировано без удаления оригиналов: {}.",
                "\nCopied without removing originals: {}.",
                report.copied
            ));
        }
        if report.remaining != 0 {
            message.push_str(&tr!(
                format,
                "\nПроверьте файлы в старой папке: {}.",
                "\nFiles to check in the previous folder: {}.",
                report.remaining
            ));
        }
        message
    } else {
        tr!(
            format,
            "Перенесено файлов: {}.",
            "Files moved: {}.",
            report.moved
        )
    };
    (text, partial)
}

fn history_notice(problem: mkx_archive::HistoryProblem) -> String {
    use mkx_archive::HistoryProblem;
    match problem {
        HistoryProblem::Key => tr!(
            "Не удалось открыть историю матчей. Если у вас есть резервная копия, проверьте, все ли файлы хаба на месте.",
            "Could not open match history. If you have a backup, check that all hub files are in place."
        ),
        HistoryProblem::Storage => tr!(
            "Не удалось открыть историю матчей. Проверьте доступ к папке данных хаба и свободное место на диске.",
            "Could not open match history. Check access to the hub data folder and free disk space."
        ),
        HistoryProblem::Integrity => tr!(
            "История не прошла проверку. Часть результатов может быть изменена или потеряна. Проверьте резервную копию перед восстановлением.",
            "History verification failed. Some results may have changed or gone missing. Check your backup before restoring it."
        ),
        HistoryProblem::Checkpoint => tr!(
            "Не удалось завершить обновление истории. Проверьте права на запись в папку данных хаба и перезапустите его.",
            "Could not finish updating match history. Check write access to the hub data folder and restart the hub."
        ),
    }.to_owned()
}

pub(crate) struct Update {
    pub(crate) entries: Vec<Entry>,
    pub(crate) sets: mkx_archive::sets::Sets,
    pub(crate) search: Option<mkx_archive::search::SearchIndex>,
    pub(crate) message: Option<(NoticeKind, String)>,
}

pub(crate) struct Library {
    requests: Arc<Sender<bool>>,
    pub(crate) results: Receiver<Update>,
}

// The worker owns the watcher. A strong sender in its callback would keep
// receiver.recv() alive after the window switches to another library.
fn watch(dir: &Path, changes: std::sync::Weak<Sender<bool>>) -> Option<notify::RecommendedWatcher> {
    if changes.strong_count() == 0 || std::fs::create_dir_all(dir).is_err() {
        return None;
    }
    let mut watcher = notify::recommended_watcher(move |result: notify::Result<notify::Event>| {
        // SQLite writes to the same folder. Only recordings invalidate the list.
        if let Ok(event) = result
            && (event.need_rescan()
                || event.paths.iter().any(|p| {
                    p.extension()
                        .is_some_and(|x| x.eq_ignore_ascii_case("mkxr"))
                }))
            && let Some(requests) = changes.upgrade()
        {
            let _ = requests.send(false);
        }
    })
    .ok()?;
    watcher.watch(dir, RecursiveMode::NonRecursive).ok()?;
    Some(watcher)
}

impl Library {
    pub(crate) fn start(dir: PathBuf, window: Weak<MainWindow>) -> Self {
        let (requests, receiver) = mpsc::channel();
        let (sender, results) = mpsc::channel();
        let requests = Arc::new(requests);
        let owner = Arc::downgrade(&requests);
        std::thread::spawn(move || {
            let watcher = watch(&dir, owner.clone());
            let watching = watcher.is_some();
            mkx_log::log!("archive watching={watching}");
            let mut previously_reported = None;
            let mut first = true;
            loop {
                let mut rebuild = false;
                if !first {
                    let Ok(request) = receiver.recv() else { break };
                    rebuild = request;
                    // Coalesce rename/write notifications without polling while idle.
                    std::thread::sleep(Duration::from_millis(100));
                    for force in receiver.try_iter() {
                        rebuild |= force;
                    }
                }
                if owner.strong_count() == 0 {
                    break;
                }
                first = false;
                let (entries, message) = match mkx_archive::sync_in(
                    &crate::settings::history_dir(),
                    &dir,
                    rebuild,
                ) {
                    Ok(snapshot) => {
                        mkx_log::log!(
                            "archive sync rebuild={rebuild} recovered={} entries={} skipped={}",
                            snapshot.recovered,
                            snapshot.entries.len(),
                            snapshot.skipped
                        );
                        let warning = |text| Some((NoticeKind::Warning, text));
                        let message = if snapshot.skipped != 0 {
                            warning(tr!(
                                format,
                                "Не удалось прочитать записей: {}",
                                "Unreadable recordings: {}",
                                snapshot.skipped
                            ))
                        } else if !watching {
                            warning(
                                tr!("Не удаётся отслеживать изменения в папке. Обновите список вручную.", "Folder changes cannot be tracked. Refresh the list manually.").into(),
                            )
                        } else if snapshot.recovered {
                            warning(
                                tr!(
                                    "Индекс восстановлен. Повреждённая база сохранена отдельно.",
                                    "Index restored. The damaged database was saved separately."
                                )
                                .into(),
                            )
                        } else if rebuild {
                            Some((
                                NoticeKind::Success,
                                tr!(
                                    format,
                                    "Список обновлён. Записей: {}",
                                    "List refreshed. Recordings: {}",
                                    snapshot.entries.len()
                                ),
                            ))
                        } else {
                            None
                        };
                        (snapshot.into_history(), message)
                    }
                    Err(error) if error.is::<std::io::Error>() && std::fs::read_dir(&dir).is_err() => (
                        mkx_archive::disconnected(&crate::settings::history_dir()).unwrap_or_default(),
                        Some((NoticeKind::Warning,tr!(
                            "Нет доступа к папке записей. Проверьте подключение диска и обновите список.",
                            "Cannot access the recordings folder. Check the drive and refresh the list."
                        ).into())),
                    ),
                    Err(_) => (
                        {
                            mkx_log::log!("archive index unavailable, scanning files");
                            mkx_archive::scan(&dir)
                        },
                        Some((
                            NoticeKind::Warning,
                            tr!(
                                "Индекс недоступен. Записи прочитаны из файлов.",
                                "Index unavailable. Loaded recordings from files."
                            )
                            .into(),
                        )),
                    ),
                };
                if owner.strong_count() == 0 {
                    break;
                }
                // Warn once per error state. A manual recheck always reports its result.
                let current = mkx_archive::history_problem();
                let message = match current {
                    Some(issue) if rebuild || previously_reported != current => {
                        Some((NoticeKind::Warning, history_notice(issue)))
                    }
                    Some(_) => None,
                    None => message,
                };
                previously_reported = current;
                let search = mkx_archive::search::SearchIndex::build(&entries).ok();
                let output = Update {
                    sets: mkx_archive::sets::Sets::build(&entries),
                    entries,
                    search,
                    message,
                };
                if sender.send(output).is_err()
                    || window
                        .upgrade_in_event_loop(|ui| ui.invoke_archive_ready())
                        .is_err()
                {
                    break;
                }
            }
        });
        Self { requests, results }
    }

    pub(crate) fn refresh(&self) {
        let _ = self.requests.send(false);
    }

    pub(crate) fn rebuild(&self) {
        let _ = self.requests.send(true);
    }
}

#[cfg(test)]
#[test]
fn watcher_does_not_keep_the_previous_library_alive() {
    let temp = tempfile::tempdir().unwrap();
    let dir = temp.path().join("recordings");
    let (sender, receiver) = mpsc::channel();
    let owner = Arc::new(sender);
    let watcher = watch(&dir, Arc::downgrade(&owner)).unwrap();
    assert!(dir.is_dir());
    drop(owner);
    assert_eq!(receiver.try_recv(), Err(mpsc::TryRecvError::Disconnected));
    drop(watcher);
}

fn steam_root() -> Result<PathBuf, String> {
    crate::win::steam_path()
        .filter(|p| p.is_absolute())
        .ok_or_else(|| {
            tr!(
                "Не удалось найти папку Steam.",
                "Could not find the Steam folder."
            )
            .to_owned()
        })
}

pub(crate) fn available(known: &[(u32, PathBuf)]) -> Option<(usize, usize)> {
    mkx_archive::recent::available(&steam_root().ok()?, known).ok()
}

pub(crate) fn import_recent(dir: &std::path::Path) -> Result<String, String> {
    let steam = steam_root()?;
    let result = mkx_archive::recent::import_all_in(&steam, &crate::settings::history_dir(), dir);
    match &result {
        Ok(r) => mkx_log::log!(
            "steam import added={} existing={} updated={} errors={}",
            r.added,
            r.existing,
            r.updated,
            r.errors
        ),
        Err(_) => mkx_log::log!("steam import failed"),
    }
    let report = result.map_err(|_| {
        tr!(
            "Не удалось прочитать папку userdata в Steam.",
            "Could not read the Steam userdata folder."
        )
        .to_owned()
    })?;
    if report == Default::default() {
        return Ok(tr!(
            "В Steam пока нет записей MKX.",
            "No MKX recordings found in Steam."
        )
        .to_owned());
    }
    import_summary(report)
}

pub(crate) fn import_folder(
    source: &std::path::Path,
    dir: &std::path::Path,
) -> Result<String, String> {
    let report =
        mkx_archive::recent::import_folder_in(source, &crate::settings::history_dir(), dir)
            .map_err(|e| {
                if e.kind() == std::io::ErrorKind::InvalidInput {
                    tr!(
                        "Это папка записей хаба. Выберите другую папку.",
                        "This is the hub’s recording folder. Choose a different folder."
                    )
                    .to_owned()
                } else {
                    tr!(
                        "Не удалось прочитать папку. Проверьте права доступа.",
                        "Could not read the folder. Check its permissions."
                    )
                    .to_owned()
                }
            })?;
    if report == Default::default() {
        return Ok(tr!("В папке нет файлов .mkxr или записей RecentRecording0–9. Файлы во вложенных папках не проверялись.","No .mkxr or RecentRecording0–9 files found. Subfolders were skipped.").to_owned());
    }
    mkx_log::log!(
        "folder import added={} existing={} updated={} errors={}",
        report.added,
        report.existing,
        report.updated,
        report.errors
    );
    import_summary(report)
}

fn import_summary(report: mkx_archive::recent::Report) -> Result<String, String> {
    let summary = tr!(
        format,
        "Добавлено: {}\nУже в библиотеке: {}\nОбновлены данные матчей: {}\nОшибок: {}",
        "Added: {}\nAlready in the library: {}\nMatch details updated: {}\nErrors: {}",
        report.added,
        report.existing,
        report.updated,
        report.errors
    );
    if report.errors > 0 {
        Err(summary)
    } else {
        Ok(summary)
    }
}
