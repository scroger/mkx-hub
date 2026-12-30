//! Result of an explicit folder check. Only bounded counters and enums go
//! into the diagnostic log. Never log manifest paths or mod names.
use super::*;
use engine::toc::{Report, State as FileState};

#[derive(Debug, PartialEq, Eq)]
enum Issue {
    Review,
    Access,
    Missing,
    Unchecked,
    Incomplete,
    Damaged,
    Loader,
    Changed,
}

fn issue(report: &Report, data: &Snapshot) -> Option<Issue> {
    let tables = [report.table, report.clear];
    let sizes = report.sizes.as_ref();
    if data.pending {
        Some(Issue::Review)
    } else if tables.contains(&FileState::Unreadable) || sizes.is_some_and(|s| s.unreadable > 0) {
        Some(Issue::Access)
    } else if tables.contains(&FileState::Missing) || sizes.is_some_and(|s| s.missing > 0) {
        Some(Issue::Missing)
    } else if sizes.is_none_or(|s| s.listed == 0) {
        Some(Issue::Unchecked)
    } else if data.library.iter().any(|p| p.status == Status::Incomplete) {
        Some(Issue::Incomplete)
    } else if data.library.iter().any(|p| p.status == Status::Changed) {
        Some(Issue::Damaged)
    } else if data
        .installed
        .iter()
        .any(|p| p.kind == Kind::Loader && p.status == Status::Changed)
    {
        Some(Issue::Loader)
    } else if tables.contains(&FileState::Different)
        || sizes.is_some_and(|s| s.different != s.managed)
        || report.sources.different > 0
    {
        Some(Issue::Changed)
    } else {
        None
    }
}

pub(super) fn record(report: &Report, data: &Snapshot) {
    let s = &report.sources;
    log!(
        "game inventory: result={:?} table={:?} clear={:?} listed/missing/size/read/managed={:?} steam_build={} manifests={}/{} paths={} content_steam={} content_catalog={} content_different={}",
        issue(report, data),
        report.table,
        report.clear,
        report
            .sizes
            .as_ref()
            .map(|n| (n.listed, n.missing, n.different, n.unreadable, n.managed)),
        s.build,
        s.cached,
        s.depots,
        s.entries,
        s.steam_checked,
        s.fallback_checked,
        s.different
    );
}

pub(super) fn show(ui: &MainWindow, ctrl: &mut Controller, report: &Report) {
    let message = match issue(report, &ctrl.snapshot) {
        None => {
            ui.invoke_notify(
                NoticeKind::Success,
                tr!(
                    "Папка игры проверена. Проблем не найдено.",
                    "Game folder checked. No issues found."
                )
                .into(),
            );
            return;
        }
        Some(Issue::Review) => tr!(
            "Файлы модов изменились. В разделе «Моды» нажмите «Проверить изменения».",
            "Mod files have changed. Select Review changes in Mods."
        ),
        Some(Issue::Access) => access(),
        Some(Issue::Missing) => tr!(
            "Не хватает файлов MKX. Сохраните копии модов и проверьте целостность файлов игры в Steam.",
            "Some MKX files are missing. Back up your mods and verify game files in Steam."
        ),
        Some(Issue::Unchecked) => tr!(
            "Не удалось получить список файлов игры. Запустите Steam и повторите проверку.",
            "The game file list is unavailable. Start Steam and try again."
        ),
        Some(Issue::Incomplete) => tr!(
            "В библиотеке есть неполная копия мода. Удалите её через корзину и добавьте мод заново.",
            "A mod in your library is incomplete. Use the trash icon to delete that copy, then add the mod again."
        ),
        Some(Issue::Damaged) => tr!(
            "Копия мода в библиотеке изменилась. Нажмите на название мода, чтобы узнать, как вернуть рабочую копию.",
            "A mod in your library has changed. Select its name to see how to restore a working copy."
        ),
        Some(Issue::Loader) => tr!(
            "Хаб не распознал загрузчик модов. В разделе «Моды» нажмите на dinput8.dll, чтобы открыть инструкцию.",
            "The hub doesn’t recognize the mod loader. Select dinput8.dll in Mods for instructions."
        ),
        Some(Issue::Changed) => tr!(
            "Файлы MKX отличаются от оригинала. Отключите моды и повторите проверку. Если отличия остались, проверьте файлы игры в Steam.",
            "Some MKX files differ from the originals. Disable mods and check again. If differences remain, verify game files in Steam."
        ),
    };
    failure(ui, ctrl, message);
}

fn access() -> &'static str {
    tr!(
        "Не удалось прочитать часть файлов. Закройте MKX, проверьте доступ к папке игры и повторите проверку.",
        "Some files could not be read. Close MKX, check access to the game folder and try again."
    )
}

pub(super) fn failed(ui: &MainWindow, ctrl: &mut Controller, kind: ErrorKind) {
    let message = match kind {
        ErrorKind::WouldBlock => tr!(
            "Файлы заняты. Закройте MKX и повторите проверку.",
            "Files are in use. Close MKX and try again."
        ),
        ErrorKind::NotFound => tr!(
            "Файл или папка не найдены. Проверьте путь к MKX в разделе «Настройки» → «Игра» и повторите проверку.",
            "A file or folder is missing. Check the MKX folder in Settings → Game and try again."
        ),
        ErrorKind::InvalidData | ErrorKind::InvalidInput => tr!(
            "Хаб не смог проверить файлы модов. Проверьте папку игры и библиотеку модов, затем повторите попытку.",
            "The hub couldn’t verify the mods. Check the game folder and mod library, then try again."
        ),
        _ => access(),
    };
    failure(ui, ctrl, message);
}

fn failure(ui: &MainWindow, ctrl: &mut Controller, message: &str) {
    ctrl.pending = None;
    ui.set_manager_authors(false);
    ui.set_manager_detail_source(-1);
    ui.set_manager_links(ModelRc::default());
    ui.set_manager_launch(false);
    ui.set_manager_title(tr!("Проверка не пройдена", "Game folder check failed").into());
    ui.set_manager_details(message.into());
    ui.set_manager_accept(SharedString::default());
    ui.set_manager_prompt(true);
}

#[cfg(test)]
mod tests {
    use super::*;
    use engine::toc::Sizes;

    #[test]
    fn no_success_on_skipped_table_read_failure_or_same_size_change() {
        let mut data = Snapshot::default();
        let mut report = Report {
            sources: Default::default(),
            table: FileState::Original,
            clear: FileState::Original,
            sizes: Some(Sizes {
                listed: 3767,
                ..Default::default()
            }),
        };
        assert_eq!(issue(&report, &data), None);
        report.sources.entries = 3855;
        report.sources.depots = 21;
        report.sources.cached = 19;
        assert_eq!(issue(&report, &data), None);
        report.sources.different = 1;
        assert_eq!(issue(&report, &data), Some(Issue::Changed));
        report.sources.different = 0;
        report.table = FileState::Different;
        assert_eq!(issue(&report, &data), Some(Issue::Changed));
        report.table = FileState::Original;
        report.sizes.as_mut().unwrap().different = 1;
        assert_eq!(issue(&report, &data), Some(Issue::Changed));
        report.sizes.as_mut().unwrap().different = 12;
        report.sizes.as_mut().unwrap().managed = 12;
        assert_eq!(issue(&report, &data), None);
        report.sizes.as_mut().unwrap().managed = 11;
        assert_eq!(issue(&report, &data), Some(Issue::Changed));
        report.sizes.as_mut().unwrap().missing = 1;
        assert_eq!(issue(&report, &data), Some(Issue::Missing));
        report.sizes.as_mut().unwrap().unreadable = 1;
        assert_eq!(issue(&report, &data), Some(Issue::Access));
        report.sizes = None;
        assert_eq!(issue(&report, &data), Some(Issue::Unchecked));
        report.clear = FileState::Missing;
        assert_eq!(issue(&report, &data), Some(Issue::Missing));
        report.clear = FileState::Unreadable;
        assert_eq!(issue(&report, &data), Some(Issue::Access));
        data.pending = true;
        assert_eq!(issue(&report, &data), Some(Issue::Review));
    }
}
