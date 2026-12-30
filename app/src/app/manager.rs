//! Optional manager. UI rows are projections, never file paths supplied by the UI.
//! Keep ZIP decoding, game resource hashing and restoration off the event loop.
mod check;
mod launch;
mod operations;
mod picker;
mod prompts;

use super::*;
use crate::ui::{ModEntry, ModTableData};
use engine::{custom, loader};
use mkx_mod_manager::{self as engine, Category, Kind, Method, Package, Snapshot, Status};
use operations::{Inventory, any_session, execute};
use prompts::{ask, explain};
use std::io::{self, ErrorKind};
use std::thread::JoinHandle;

#[derive(Default)]
pub(super) struct Controller {
    snapshot: Snapshot,
    collapsed: std::collections::BTreeSet<Group>,
    pending: Option<Command>,
    job: Option<JoinHandle<Work>>,
    // Integration is opt-out for this launch only, independently of the files.
    disabled: bool,
    checking: bool,
    problems: Vec<engine::reconcile::Problem>,
    stale: bool,
    checked: bool,
    previous: Option<Selection>,
    returned: Vec<engine::SavedInstall>,
    loader: Option<loader::State>,
    loader_change: Option<loader::Change>,
    extra: bool,
}

#[derive(Clone, Debug)]
struct Selection {
    game: PathBuf,
    ids: Vec<String>,
}

impl Selection {
    fn restore(&self, game: &Path, lib: &Path) -> io::Result<()> {
        if self.game != game || any_session(lib)? || self.ids.is_empty() {
            return Err(ErrorKind::InvalidInput.into());
        }
        let ordered = engine::package::activation_order(lib, &self.ids)?;
        for id in &ordered {
            if let Err(e) = operations::enable(game, lib, id) {
                if idle() {
                    operations::restore(game, lib, false)?;
                }
                return Err(e);
            }
        }
        Ok(())
    }
}

#[derive(Clone, Debug)]
enum Command {
    Authors,
    Scan,
    Rescan,
    Repair(Vec<engine::reconcile::Problem>, Option<loader::Change>),
    Inspect(Vec<PathBuf>),
    Import(Box<engine::package::Batch>),
    ChooseOriginal(String),
    SaveOriginal(String, PathBuf),
    Detach(String),
    Enable(String),
    EnableSaved(String),
    Disable(String),
    Adopt(String),
    Remove(String),
    Rename(String, String),
    Locate(String),
    Hub(bool),
    Restore,
    Previous(Selection),
    CheckLaunch,
    Launch(Box<launch::Plan>),
    Connect,
    Loader(bool),
    Switch(String, String),
    PutBack(String),
    Rebuild,
}
struct Work {
    command: Command,
    result: io::Result<()>,
    snapshot: io::Result<Inventory>,
}

fn library() -> PathBuf {
    let dir = settings::data_dir();
    if dir == settings::exe_dir() {
        dir.join("mods")
    } else {
        dir.parent().unwrap_or(&dir).join("mods")
    }
}

fn idle() -> bool {
    matches!(win::checked_pid(), Ok(None))
}

pub(super) fn start_discovery(ui: &MainWindow, s: &State) {
    if s.desktop.is_none() || s.manager.recovery() || s.manager.job.is_some() {
        return;
    }
    if let Some(game) = s.game.as_ref().filter(|g| g.build.is_some()) {
        let root = game.root.clone();
        let lib = library();
        if s.manager.checking {
            let weak = ui.as_weak();
            slint::Timer::single_shot(Duration::ZERO, move || {
                if let Some(ui) = weak.upgrade() {
                    ui.invoke_manager_action("refresh".into(), -1);
                }
            });
        } else {
            std::thread::spawn(move || operations::initial_inventory(root, lib));
        }
    }
}

pub(super) fn label(m: &mods::Item) -> SharedString {
    let path = m.path.display().to_string();
    path.into()
}

#[derive(Clone, Copy, Eq, Ord, PartialEq, PartialOrd)]
enum Group {
    Installed(Category),
    Changed,
    Library(Category),
}

impl Controller {
    pub(super) fn select_game(&mut self, root: &Path) {
        if self.previous.as_ref().is_some_and(|s| s.game != root) {
            self.previous = None;
        }
    }

    fn group(&self, p: &Package) -> Group {
        if installed(p) {
            Group::Installed(p.category())
        } else if p.id.is_empty()
            || p.status == Status::Changed && self.problems.iter().any(|q| q.id() == p.id)
        {
            Group::Changed
        } else {
            Group::Library(p.category())
        }
    }

    fn group_at(&self, source: i32) -> Option<Group> {
        if source == 0 {
            return Some(Group::Installed(Category::Mod));
        }
        self.package(source).map(|p| self.group(p))
    }

    fn toggle_group(&mut self, source: i32) {
        if let Some(key) = self.group_at(source)
            && !self.collapsed.remove(&key)
        {
            self.collapsed.insert(key);
        }
    }

    fn manual_lab<'a>(&'a self, p: &Package) -> Option<&'a Package> {
        (p.kind == Kind::FrameLab && self.active_lab().is_none())
            .then(|| {
                self.snapshot.installed.iter().find(|q| {
                    q.kind == Kind::FrameLab && q.status == Status::Installed && q.id != p.id
                })
            })
            .flatten()
    }

    fn dependent(&self, p: &Package) -> Option<&Package> {
        let provider = if installed(p) {
            p
        } else if let Some(manual) = self.manual_lab(p) {
            manual
        } else if switchable(p, self.active_lab()) {
            self.snapshot
                .library
                .iter()
                .find(|q| Some(q.id.as_str()) == self.active_lab())?
        } else {
            return None;
        };
        self.snapshot
            .library
            .iter()
            .find(|q| q.status == Status::Active && q.requires.contains(&provider.id))
    }

    fn damaged_copy(&self, p: &Package) -> bool {
        !self.recovery()
            && p.status == Status::Changed
            && !p.id.is_empty()
            && self.snapshot.library.iter().any(|q| q.id == p.id)
            && !self.snapshot.installed.iter().any(|q| q.id == p.id)
    }

    fn integrated(&self, bound: bool) -> bool {
        bound
            && matches!(
                self.loader,
                Some(loader::State::Bundled | loader::State::Replaced)
            )
    }

    fn hub_action(&self, bound: bool) -> Option<Command> {
        if self.recovery() {
            return None;
        }
        if self.disabled {
            return Some(Command::Hub(true));
        }
        if matches!(
            self.loader,
            Some(loader::State::Legacy | loader::State::Foreign)
        ) {
            return None;
        }
        Some(if self.integrated(bound) {
            Command::Hub(false)
        } else {
            Command::Connect
        })
    }

    fn active_lab(&self) -> Option<&str> {
        self.snapshot
            .library
            .iter()
            .find(|p| p.kind == Kind::FrameLab && p.status == Status::Active)
            .map(|p| p.id.as_str())
    }

    // Bulk changes affect managed packages only. Integration has its own
    // switch and must survive both recovery and restoring a previous set.
    fn apply_control(&mut self, command: &Command) {
        match command {
            Command::Restore => self.stale = false,
            Command::Previous(_) => self.previous = None,
            Command::Hub(on) => self.disabled = !on,
            Command::Connect => self.disabled = false,
            _ => {}
        }
    }

    fn paused(&self) -> bool {
        self.disabled
    }

    fn package(&self, n: i32) -> Option<&Package> {
        self.snapshot
            .library
            .iter()
            .chain(&self.snapshot.installed)
            .chain(self.returned.iter().map(|saved| &saved.package))
            .nth(usize::try_from(n.checked_sub(1)?).ok()?)
    }

    fn saved(&self, id: &str) -> Option<&engine::SavedInstall> {
        self.returned.iter().find(|saved| saved.package.id == id)
    }

    fn is_saved_row(&self, n: i32) -> bool {
        n > 0 && n as usize > self.snapshot.library.len() + self.snapshot.installed.len()
    }

    // One row per verified package, regardless of how many copies exist.
    // Unknown files have no ID and must remain distinct. Carry the original
    // index through grouping so details and actions always use the same item.
    fn rows(&self) -> Vec<(i32, &Package)> {
        let lib = &self.snapshot.library;
        let game = &self.snapshot.installed;
        let mut ids = std::collections::BTreeSet::new();
        let mut rows: Vec<_> = game
            .iter()
            .enumerate()
            .map(|(i, p)| (lib.len() + i, p))
            .chain(lib.iter().enumerate())
            .chain(
                self.returned
                    .iter()
                    .enumerate()
                    .map(|(i, s)| (lib.len() + game.len() + i, &s.package)),
            )
            .filter(|(_, p)| p.id.is_empty() || ids.insert(p.id.as_str()))
            .map(|(i, p)| ((i + 1) as i32, p))
            .collect();
        rows.sort_by(|(_, a), (_, b)| {
            (self.group(a), a.kind != Kind::Loader, display_name(a)).cmp(&(
                self.group(b),
                b.kind != Kind::Loader,
                display_name(b),
            ))
        });
        rows
    }

    fn change(&self, index: i32, p: &Package) -> Option<Command> {
        let id = p.id.clone();
        let saved = self.saved(&id);
        if self.dependent(p).is_some() && !p.needs_original() {
            return None;
        }
        if self.is_saved_row(index) {
            let item = saved.filter(|s| s.can_restore())?;
            if item.restore_only {
                return Some(Command::PutBack(id));
            }
            return matches!(
                self.loader,
                Some(loader::State::Bundled | loader::State::Legacy | loader::State::Replaced)
            )
            .then_some(Command::EnableSaved(id));
        }
        match p.status {
            _ if p.kind == Kind::Loader => match self.loader {
                Some(loader::State::Legacy) => Some(Command::Loader(true)),
                Some(loader::State::Replaced) => Some(Command::Loader(false)),
                _ => None,
            },
            Status::Ready if switchable(p, self.active_lab()) => {
                Some(Command::Switch(self.active_lab()?.into(), id))
            }
            Status::Ready if p.conflicts.is_empty() => Some(Command::Enable(id)),
            Status::Active => Some(Command::Disable(id)),
            Status::Installed if p.needs_original() => {
                Some(Command::ChooseOriginal(p.conflicts[0].clone()))
            }
            Status::Installed if detachable(p) => Some(Command::Detach(id)),
            Status::Installed if adoptable(p) => Some(Command::Adopt(id)),
            Status::Installed if saved.is_some_and(|s| s.can_restore() && s.restore_only) => {
                Some(Command::PutBack(id))
            }
            _ => None,
        }
    }

    fn recovery(&self) -> bool {
        self.stale || self.snapshot.pending
    }

    fn update(&self, ui: &MainWindow) {
        let active = self
            .snapshot
            .library
            .iter()
            .any(|p| p.status == Status::Active);
        ui.set_manager_active(active || self.recovery());
        ui.set_manager_manual(
            self.snapshot
                .installed
                .iter()
                .any(|p| adoptable(p) || custom::is_custom(&p.id)),
        );
        ui.set_manager_saved(self.returned.iter().any(engine::SavedInstall::can_restore));
        ui.set_manager_previous(self.previous.is_some());
        ui.set_manager_paused(self.paused());
        ui.set_manager_recovery(self.recovery());
        let enabled = !self.paused() && !self.recovery();
        let legacy = self.loader == Some(loader::State::Legacy);
        let foreign = self.loader == Some(loader::State::Foreign);
        let connected = self.integrated(ui.get_connected());
        let row = ModEntry {
            name: format!("MKX Hub {}", env!("CARGO_PKG_VERSION")).into(),
            note: if self.recovery() {
                tr!(
                    "Проверьте изменения в папке игры, чтобы продолжить.",
                    "Review game folder changes to continue."
                )
            } else if self.disabled {
                tr!(
                    "Пауза до перезапуска хаба. Привязка игры сохранена.",
                    "Paused until the hub restarts. Game binding is unchanged."
                )
            } else if foreign {
                tr!(
                    "Неизвестный загрузчик. Откройте его описание ниже.",
                    "Unknown loader. Open its details below."
                )
            } else if legacy {
                tr!(
                    "Для записи и оверлея нужен загрузчик хаба.",
                    "Recording and the overlay need the hub loader."
                )
            } else if !connected {
                tr!(
                    "Игра не подключена. Нажмите «Настроить» для записи и оверлея.",
                    "Game not connected. Select Set up for recording and the overlay."
                )
            } else {
                tr!(
                    "История, запись и оверлей. Пауза не удаляет файлы.",
                    "History, recording and overlay. Pausing keeps the files."
                )
            }
            .into(),
            status: if self.recovery() || self.disabled {
                tr!("На паузе", "Paused")
            } else if connected {
                tr!("Включён", "Enabled")
            } else {
                tr!("Нет связи", "Not connected")
            }
            .into(),
            active: enabled && connected,
            warning: legacy || foreign || self.recovery(),
            action: match self.hub_action(ui.get_connected()) {
                Some(Command::Hub(true)) => tr!("Включить", "Resume"),
                Some(Command::Hub(false)) => tr!("Пауза", "Pause"),
                Some(Command::Connect) => tr!("Настроить", "Set up"),
                _ => "",
            }
            .into(),
            group: tr!("Моды", "Mods").into(),
            ..Default::default()
        };
        let (installed, library) = self.tables(row, active);
        ui.set_manager_installed(installed);
        ui.set_manager_library(library);
    }

    // Split only after deduplication. Keep the original source index so
    // both tables can share the same actions, including after a rescan.
    fn tables(&self, hub: ModEntry, active: bool) -> (ModTableData, ModTableData) {
        let legacy = self.loader == Some(loader::State::Legacy);
        let foreign = self.loader == Some(loader::State::Foreign);
        let mut installed_rows = vec![hub];
        let mut library_rows = Vec::new();
        let current = self.active_lab();
        let mut group = Group::Installed(Category::Mod);
        for (index, p) in self.rows() {
            let mut item = entry(p);
            if self.damaged_copy(p) {
                item.status = tr!("Есть изменения", "Modified").into();
                item.note = tr!(
                    "Копия повреждена. Нажмите на название, чтобы найти её.",
                    "Damaged copy. Select the name to locate it."
                )
                .into();
            }
            item.source = index;
            if item.location.is_empty() {
                item.location = if (index as usize) <= self.snapshot.library.len() {
                    tr!("В библиотеке", "In library")
                } else {
                    tr!("В папке игры", "In game folder")
                }
                .into();
            }
            let section = self.group(p);
            if group != section {
                group = section;
                item.group = match group {
                    Group::Installed(category) | Group::Library(category) => {
                        group_title(category).into()
                    }
                    Group::Changed => tr!("Изменённые файлы", "Changed files").into(),
                };
            }
            if self.is_saved_row(index) {
                item.remove = false;
            }
            let change = self.change(index, p);
            if matches!(change, Some(Command::PutBack(_))) {
                item.active = false;
                item.warning = true;
                item.status = tr!("Не все файлы", "Incomplete").into();
                item.note = tr!(
                    "Можно вернуть недостающие файлы прежней установки.",
                    "You can restore missing files from the original installation."
                )
                .into();
                item.action = tr!("Восстановить", "Restore").into();
            } else if self.is_saved_row(index) && change.is_none() && p.conflicts.is_empty() {
                item.warning = true;
                item.note = tr!(
                    "Для установки нужен проверенный загрузчик.",
                    "A verified loader is required to install this mod."
                )
                .into();
            }
            if p.kind == Kind::Loader {
                if legacy {
                    item.name = tr!("Сторонний загрузчик", "Third-party loader").into();
                    item.note = tr!(
                        "С ним не работает плагин хаба. Оригинал можно вернуть.",
                        "Does not load the hub plugin. A backup allows restoration."
                    )
                    .into();
                    item.action = tr!("Заменить", "Replace").into();
                } else if self.loader == Some(loader::State::Replaced) {
                    item.note = tr!(
                        "Хаб сохранил копию прежнего загрузчика.",
                        "The previous loader is backed up."
                    )
                    .into();
                    item.action = tr!("Вернуть", "Restore").into();
                } else if foreign {
                    item.note = tr!(
                        "Хаб не менял файл. Нажмите на название, чтобы узнать, что делать.",
                        "File unchanged. Select the name for instructions."
                    )
                    .into();
                }
            } else if !self.is_saved_row(index) && switchable(p, current) {
                item.warning = false;
                item.note = tr!(
                    "Хаб заменит установленную версию Frame Lab.",
                    "This replaces the installed version of Frame Lab."
                )
                .into();
                item.action = tr!("С заменой…", "Replace…").into();
            } else if self.loader == Some(loader::State::Legacy)
                && p.status == Status::Ready
                && p.conflicts.is_empty()
                && p.files.iter().any(|f| f.ends_with(".asi"))
            {
                item.note = tr!(
                    "Для записи и оверлея замените сторонний загрузчик.",
                    "Replace the third-party loader for recording and the overlay."
                )
                .into();
            }
            if p.kind == Kind::Loader && active {
                item.action = SharedString::default();
                if legacy {
                    item.note = tr!(
                        "Отключите моды из библиотеки перед заменой загрузчика.",
                        "Disable library mods before replacing the loader."
                    )
                    .into();
                }
            }
            if p.status == Status::Ready
                && !matches!(change, Some(Command::Switch(..)))
                && let Some(reason) = blocked_by(&self.snapshot, p)
            {
                item.warning = true;
                item.note = reason.into();
            }
            if change.is_none() {
                item.blocked = p.status == Status::Ready;
                item.action = if item.blocked {
                    tr!("Установить", "Install").into()
                } else {
                    SharedString::default()
                };
            }
            if let Some(dependent) = self.dependent(p).filter(|_| !p.needs_original()) {
                let name = display_name(dependent);
                item.note = tr!(
                    format,
                    "Сначала отключите «{name}».",
                    "Disable {name} first."
                )
                .into();
                item.warning = true;
                item.blocked = true;
                item.action = if installed(p) {
                    tr!("Отключить", "Disable")
                } else {
                    tr!("Сменить версию", "Switch version")
                }
                .into();
            } else if p.status == Status::Ready && change.is_some() && self.manual_lab(p).is_some()
            {
                item.action = tr!("Сменить версию", "Switch version").into();
                item.note = tr!(
                    "При отключении вернётся прежняя версия.",
                    "Disabling restores the previous version."
                )
                .into();
            } else if let Some(id) = p
                .conflicts
                .first()
                .and_then(|c| c.strip_prefix("requires/"))
                && let Some(base) = self
                    .snapshot
                    .library
                    .iter()
                    .find(|q| q.id == id && q.status == Status::Ready)
            {
                let name = display_name(base);
                item.note = tr!(
                    format,
                    "Сначала установите «{name}» из библиотеки.",
                    "Install {name} from the library first."
                )
                .into();
            }
            if self.loader_change == Some(loader::Change::Missing)
                && installed(p)
                && p.files.iter().any(|f| f.ends_with(".asi"))
            {
                item.warning = true;
                item.note = tr!(
                    "Файлы на месте. Для запуска нужен dinput8.dll.",
                    "Files are in place. A dinput8.dll loader is required."
                )
                .into();
            }
            if let Some(problem) = self.problems.iter().find(|q| q.id() == p.id) {
                item.location = tr!("В папке игры", "In game folder").into();
                item.status = tr!("Проверить", "Check files").into();
                item.note = if problem.library_missing() {
                    tr!(
                        "Копия в библиотеке отсутствует или повреждена.",
                        "Library copy missing or damaged."
                    )
                    .to_owned()
                } else if let Some(dependency) =
                    p.conflicts.iter().find_map(|s| s.strip_prefix("requires/"))
                {
                    tr!(
                        format,
                        "Не хватает мода {dependency}.",
                        "Missing mod {dependency}."
                    )
                } else {
                    (if problem.changed().next().is_some() {
                        tr!(
                            "Файлы изменены вне хаба. Хаб оставит их на месте.",
                            "Files changed outside the hub will stay in place."
                        )
                    } else if problem.missing().next().is_some()
                        || problem.restored().next().is_some()
                    {
                        tr!(
                            "Не хватает файлов комплекта.",
                            "Some package files are missing."
                        )
                    } else {
                        tr!(
                            "Проверьте установку и резервные копии.",
                            "Check the installation and backups."
                        )
                    })
                    .to_owned()
                }
                .into();
                item.warning = true;
            }
            match section {
                Group::Installed(_) | Group::Changed => installed_rows.push(item),
                Group::Library(_) => library_rows.push(item),
            }
        }
        let table = |mut rows: Vec<ModEntry>| {
            let total = rows.len() as i32;
            let mut headings = 0;
            let mut expanded_rows = 0;
            // Keep the first item as the disclosure header when folded.
            // Hidden actions must not be reachable via Tab or accessibility.
            for group in rows.chunk_by_mut(|_, next| next.group.is_empty()) {
                headings += 1;
                let len = group.len() as i32;
                group[0].group_count = len;
                if self
                    .group_at(group[0].source)
                    .is_some_and(|key| self.collapsed.contains(&key))
                {
                    for item in group {
                        item.collapsed = true;
                    }
                } else {
                    expanded_rows += len;
                }
            }
            rows.retain(|row| !row.collapsed || row.group_count > 0);
            ModTableData {
                headings,
                total,
                expanded_rows,
                items: ModelRc::new(VecModel::from(rows)),
            }
        };
        (table(installed_rows), table(library_rows))
    }
}

fn installed(p: &Package) -> bool {
    matches!(p.status, Status::Active | Status::Installed)
}

fn requires_review(p: &Package) -> bool {
    p.kind == Kind::Unknown
        || p.kind == Kind::Shader
        || engine::package::needs_review(p) && engine::package::is_package(&p.id)
}

fn group_title(category: Category) -> &'static str {
    match category {
        Category::Mod => tr!("Моды", "Mods"),
        Category::Skin => tr!("Скины", "Skins"),
        Category::Arena => tr!("Арены", "Arenas"),
        Category::Effect => tr!("Эффекты", "Effects"),
        Category::Interface => tr!("Интерфейс", "Interface"),
        Category::Music => tr!("Музыка", "Music"),
        Category::Sound => tr!("Звуки", "Sounds"),
    }
}

fn method_title(p: &Package) -> &'static str {
    match p.method() {
        Method::Loader => tr!("Загрузчик", "Loader"),
        Method::Plugin => {
            if p.files.iter().any(|f| f.ends_with(".ini")) {
                tr!("Плагин с настройками", "Plugin with settings")
            } else {
                tr!("Плагин", "Plugin")
            }
        }
        Method::PluginWithCore => tr!(
            "Плагин с дополнительной библиотекой",
            "Plugin with a companion library"
        ),
        Method::Patch => tr!("Изменение файла игры", "Game file patch"),
        Method::Replace => tr!("Замена файла игры", "Game file replacement"),
        Method::Shaders => tr!("Графические эффекты", "Visual effects"),
        Method::Composite => tr!("Комплект ресурсов и скриптов", "Resources and scripts"),
        Method::Unrecognized => tr!("Файл не распознан", "Unrecognized file"),
    }
}

fn can_rename(p: &Package) -> bool {
    p.naming != engine::names::Naming::Fixed
        && !p.id.is_empty()
        && matches!(p.status, Status::Ready | Status::Active | Status::Installed)
}

fn display_name(p: &Package) -> &str {
    if let engine::names::Naming::Local(name) = &p.naming {
        name
    } else if p.name == p.id && (custom::is_custom(&p.id) || engine::package::is_package(&p.id)) {
        tr!("Неизвестный мод", "Unknown mod")
    } else {
        &p.name
    }
}

fn blocked_by(data: &Snapshot, p: &Package) -> Option<String> {
    let owners = data.owners(p);
    let owner = owners.first()?;
    let name = display_name(owner);
    if owner.needs_original() {
        return Some(tr!(
            format,
            "Сначала укажите оригинал для «{name}».",
            "Select the original for {name} first."
        ));
    }
    if owner.status == Status::Active || adoptable(owner) || detachable(owner) {
        Some(tr!(
            format,
            "Сначала отключите «{name}».",
            "Disable {name} first."
        ))
    } else {
        Some(tr!(
            format,
            "Файл занят. Проверьте «{name}».",
            "File in use. Check {name}."
        ))
    }
}

fn switchable(p: &Package, active: Option<&str>) -> bool {
    p.status == Status::Ready
        && p.kind == Kind::FrameLab
        && active.is_some_and(|id| id != p.id)
        && p.conflicts.iter().all(|path| {
            path == "Binaries/Retail/MKXFrameLab_core.dll"
                || path == "Binaries/Retail/MKXFrameLab.asi"
        })
}

fn detachable(p: &Package) -> bool {
    p.status == Status::Installed
        && p.conflicts.is_empty()
        && (custom::is_custom(&p.id) || engine::package::is_package(&p.id))
}

fn adoptable(p: &Package) -> bool {
    p.status == Status::Installed
        && p.conflicts.is_empty()
        && matches!(
            p.kind,
            Kind::FrameLab | Kind::Hook | Kind::Hook60 | Kind::Shader
        )
        && !p.files.iter().any(|f| f.starts_with("Asset/"))
}

fn entry(p: &Package) -> ModEntry {
    let ready = p.status == Status::Ready;
    let active = p.status == Status::Active;
    let installed = active || p.status == Status::Installed;
    let uncertain = matches!(
        p.kind,
        Kind::Hook | Kind::Hook60 | Kind::Shader | Kind::Unknown
    ) || (p.kind == Kind::Loader && p.name == "dinput8.dll");
    let incomplete = p.status == Status::Incomplete;
    let warning = uncertain
        || matches!(
            p.status,
            Status::Changed | Status::Unsupported | Status::Incomplete | Status::Outdated
        )
        || !p.conflicts.is_empty();
    let status = match p.status {
        Status::Incomplete => tr!("Неполная копия", "Incomplete"),
        Status::Outdated => tr!("Старая версия", "Older version"),
        Status::Changed => tr!("Изменён", "Changed"),
        Status::Unsupported => tr!("Не распознан", "Unknown"),
        Status::Active | Status::Installed => tr!("Установлено", "Installed"),
        Status::Ready => tr!("Не установлено", "Not installed"),
    };
    let location = if installed {
        tr!("В папке игры", "In game folder")
    } else if ready {
        tr!("В библиотеке", "In library")
    } else {
        ""
    };
    let category = method_title(p);
    let note = if incomplete {
        tr!(
            "Не хватает файлов. Удалите копию и добавьте мод заново.",
            "Files are missing. Delete this copy and add the mod again."
        )
        .to_owned()
    } else if p.needs_original() {
        tr!(
            "Нет оригинала. Укажите файл или проверьте MKX в Steam.",
            "Original missing. Choose a copy or verify the game in Steam."
        )
        .to_owned()
    } else if p.status == Status::Outdated {
        tr!(
            "Проверьте комплект Replay. Добавьте полный ZIP с INI.",
            "Check the Replay package. Add a complete ZIP with the INI."
        )
        .to_owned()
    } else if let Some(path) = p.conflicts.first() {
        if path.ends_with(".ini") && !ready {
            tr!(
                "Настройки изменены или отсутствуют",
                "Settings changed or missing"
            )
            .to_owned()
        } else if p.method() == Method::Replace
            && path.starts_with("Asset/")
            && engine::stock::lookup(path).is_none()
        {
            tr!(
                "Для этого файла нет проверенного оригинала.",
                "No verified original is known for this file."
            )
            .to_owned()
        } else if let Some(id) = path.strip_prefix("conflict/") {
            tr!(format, "Сначала отключите «{id}».", "Disable {id} first.")
        } else if let Some(id) = path
            .strip_prefix("requires/")
            .filter(|s| *s != "shader-runtime")
        {
            let id = engine::package::plugin_name(id).unwrap_or(id);
            tr!(
                format,
                "Нужен мод «{id}». Установите его из библиотеки или добавьте.",
                "Install {id} from your library or add it first."
            )
        } else if path.ends_with("dinput8.dll") {
            tr!(
                "Нужен проверенный загрузчик. Откройте настройки игры.",
                "A verified loader is required. Open Game settings."
            )
            .to_owned()
        } else if path == "requires/shader-runtime"
            || path.ends_with("z_3dmigoto.asi") && p.kind == Kind::Shader
        {
            tr!(
                "Нужен комплект с подходящим модулем шейдеров.",
                "Add a package with a matching shader runtime."
            )
            .to_owned()
        } else {
            tr!(
                format,
                "Файл занят или изменён · {}",
                "In use or changed · {}",
                path.rsplit('/').next().unwrap_or(path)
            )
        }
    } else if p.kind == Kind::Loader {
        tr!(
            "Загружает моды при запуске игры.",
            "Loads mods when the game starts."
        )
        .to_owned()
    } else if p.kind == Kind::Unknown && p.id.is_empty() {
        tr!(
            "Нажмите на название, чтобы посмотреть файл.",
            "Select the name to see the file."
        )
        .to_owned()
    } else if p.kind == Kind::Shader {
        tr!("Оформление и эффекты игры", "Game visuals and effects").to_owned()
    } else if detachable(p) {
        tr!(
            "Копия останется в библиотеке.",
            "Disabling keeps a copy in the library."
        )
        .to_owned()
    } else if p.status == Status::Installed && !adoptable(p) {
        tr!(
            "Сохраните копию файлов и проверьте игру в Steam.",
            "Back up the files and verify the game in Steam."
        )
        .to_owned()
    } else {
        let (size, unit) = if p.size < 1024 * 1024 {
            (p.size as f64 / 1024., tr!("КиБ", "KiB"))
        } else {
            (p.size as f64 / 1048576., tr!("МиБ", "MiB"))
        };
        format!(
            "{category} · {} {} · {size:.1} {unit}",
            tr!("Файлов", "Files"),
            p.files.len()
        )
    };
    let note = if uncertain && !incomplete && p.conflicts.is_empty() {
        format!(
            "{} · {note}",
            tr!("Возможна несовместимость", "Compatibility untested")
        )
    } else {
        note
    };
    let action = if p.needs_original() {
        tr!("Указать оригинал…", "Select original…")
    } else if active || adoptable(p) || detachable(p) {
        tr!("Отключить", "Disable")
    } else if ready && p.conflicts.is_empty() {
        tr!("Установить", "Install")
    } else {
        ""
    };
    ModEntry {
        name: display_name(p).into(),
        note: note.into(),
        status: status.into(),
        action: action.into(),
        active: installed && !p.needs_original(),
        needs_original: p.needs_original(),
        warning,
        location: location.into(),
        remove: ready || incomplete,
        ..Default::default()
    }
}

#[cfg(test)]
#[test]
fn missing_loader_needs_setup_even_with_the_original_binding() {
    let mut m = Controller {
        loader: Some(loader::State::Missing),
        ..Default::default()
    };
    assert!(matches!(m.hub_action(true), Some(Command::Connect)));
    m.loader = Some(loader::State::Foreign);
    assert!(m.hub_action(false).is_none() && m.hub_action(true).is_none());
    m.loader = Some(loader::State::Bundled);
    assert!(matches!(m.hub_action(true), Some(Command::Hub(false))));
    assert!(matches!(m.hub_action(false), Some(Command::Connect)));
}

#[cfg(test)]
#[test]
fn untested_compatibility_is_not_a_file_conflict() {
    let mut p = Package {
        id: "mkxhook".into(),
        kind: Kind::Hook,
        name: "MKXHook".into(),
        status: Status::Ready,
        files: vec!["Binaries/Retail/MKXHook.asi".into()],
        conflicts: vec![],
        size: 1,
        sha256: String::new(),
        online: Default::default(),
        compatibility_note: String::new(),
        naming: Default::default(),
        attribution: Default::default(),
        requires: vec![],
        runtimes: vec![],
        import_key: String::new(),
        loader: None,
    };
    assert!(entry(&p).warning && !entry(&p).action.is_empty());
    for prefix in ["custom-", "pack-"] {
        let mut external = p.clone();
        external.id = format!("{prefix}{}", "a".repeat(64));
        external.status = Status::Installed;
        let row = entry(&external);
        assert!(detachable(&external) && !row.action.is_empty() && !row.note.contains("Steam"));
        external.conflicts.push("Asset/CHAR_Subzero_A.xxx".into());
        assert!(!detachable(&external));
    }
    p.status = Status::Incomplete;
    assert!(entry(&p).remove && entry(&p).action.is_empty());
    p.status = Status::Changed;
    assert!(!entry(&p).remove);
    p.status = Status::Ready;
    p.conflicts.push("Binaries/Retail/MKXHook.asi".into());
    assert!(entry(&p).action.is_empty());
    p.conflicts.clear();
    p.status = Status::Active;
    let mut m = Controller::default();
    m.snapshot.library.push(p);
    assert!(!m.paused());
    m.disabled = true;
    assert!(m.paused());
}

#[cfg(test)]
#[test]
fn library_rows_preserve_identity_across_groups_and_copies() {
    use slint::Model as _;

    fn sample(id: &str, kind: Kind, file: &str) -> Package {
        Package {
            id: id.into(),
            name: id.into(),
            kind,
            status: Status::Ready,
            files: vec![file.to_string()],
            conflicts: vec![],
            size: 1,
            sha256: String::new(),
            online: Default::default(),
            compatibility_note: String::new(),
            naming: Default::default(),
            attribution: Default::default(),
            requires: vec![],
            runtimes: vec![],
            import_key: String::new(),
            loader: None,
        }
    }
    let skin = sample("smoke", Kind::Patch, "Asset/CHAR_Triborg_A.xxx");
    let stage = sample("stage", Kind::Patch, "Asset/BGND_TrainingRoom.xxx");
    let hook = sample("hook", Kind::Hook, "Binaries/Retail/MKXHook.asi");
    let mut other = hook.clone();
    other.id = "hook60".into();
    other.conflicts.push(other.files[0].clone());
    let mut manual = hook.clone();
    manual.status = Status::Installed;
    let mut m = Controller {
        loader: Some(loader::State::Bundled),
        ..Default::default()
    };
    m.snapshot.library = vec![skin.clone(), hook.clone(), stage.clone()];
    m.snapshot.installed.push(manual);
    m.returned = vec![
        engine::SavedInstall {
            package: hook,
            restore_only: false,
        },
        engine::SavedInstall {
            package: other,
            restore_only: false,
        },
    ];
    assert_eq!(skin.category(), Category::Skin);
    assert_eq!(stage.category(), Category::Arena);
    assert_eq!(
        sample("red", Kind::Shader, "Binaries/Retail/z_3dmigoto.asi").category(),
        Category::Effect
    );
    let lists = |controller: &Controller| {
        let hub = ModEntry {
            group: group_title(Category::Mod).into(),
            ..Default::default()
        };
        controller.tables(
            hub,
            controller
                .snapshot
                .library
                .iter()
                .any(|p| p.status == Status::Active),
        )
    };
    let sources =
        |table: &ModTableData| table.items.iter().map(|row| row.source).collect::<Vec<_>>();
    let (installed, library) = lists(&m);
    assert_eq!(sources(&installed), [0, 4]);
    assert_eq!(sources(&library), [6, 1, 3]);
    assert_eq!(installed.headings, 1);
    assert_eq!(library.headings, 3);
    assert_eq!(
        library.items.row_data(2).unwrap().group,
        group_title(Category::Arena)
    );
    assert!(installed.items.iter().all(|row| !row.remove));
    assert!(!library.items.row_data(0).unwrap().remove);
    assert!(library.items.row_data(2).unwrap().remove);
    m.toggle_group(0);
    let (folded, shelf) = lists(&m);
    assert_eq!(sources(&folded), [0]);
    assert_eq!(
        (folded.total, folded.headings, folded.expanded_rows),
        (2, 1, 0)
    );
    assert_eq!(folded.items.row_data(0).unwrap().group_count, 2);
    assert!(folded.items.row_data(0).unwrap().collapsed);
    assert!(!shelf.items.row_data(0).unwrap().collapsed);
    m.toggle_group(6);
    m.toggle_group(0);
    let (restored, shelf) = lists(&m);
    assert_eq!(sources(&restored), [0, 4]);
    assert_eq!((shelf.total, shelf.expanded_rows), (3, 2));
    assert!(shelf.items.row_data(0).unwrap().collapsed);
    assert_eq!(shelf.items.row_data(1).unwrap().source, 1);
    m.toggle_group(6);
    m.toggle_group(3); // Arena in the library, independent of installed arenas.
    m.toggle_group(-1);
    assert!(lists(&m).1.items.row_data(2).unwrap().collapsed);
    let rows = m.rows();
    assert_eq!(
        rows.iter().map(|(i, _)| *i).collect::<Vec<_>>(),
        [4, 6, 1, 3]
    );
    for &(i, p) in &rows {
        assert_eq!(m.package(i), Some(p));
        match p.id.as_str() {
            "hook" => assert!(matches!(m.change(i,p),Some(Command::Adopt(id)) if id==p.id)),
            "hook60" => assert!(m.change(i, p).is_none()),
            _ => assert!(matches!(m.change(i,p),Some(Command::Enable(id)) if id==p.id)),
        }
    }
    m.snapshot.library[0].status = Status::Active;
    let (installed, library) = lists(&m);
    assert_eq!(sources(&installed), [0, 4, 1]);
    assert_eq!(sources(&library), [6, 3]);
    assert_eq!(installed.headings, 2);
    assert_eq!(library.headings, 2);
    assert!(
        matches!(m.change(1, m.package(1).unwrap()), Some(Command::Disable(id)) if id == "smoke")
    );
    assert_eq!(
        m.rows().iter().map(|(i, _)| *i).collect::<Vec<_>>(),
        [4, 1, 6, 3]
    );
    let mut fx = sample(
        "gold",
        Kind::Shader,
        "Binaries/Retail/ShaderFixes/gold.hlsl",
    );
    fx.status = Status::Active;
    m.snapshot.library.push(fx);
    m.snapshot.library[2].status = Status::Active;
    let (installed, _) = lists(&m);
    assert_eq!(sources(&installed), [0, 5, 1, 3, 4]);
    assert_eq!(installed.headings, 4);
    assert!(!installed.items.row_data(3).unwrap().collapsed);
    assert!(m.collapsed.contains(&Group::Library(Category::Arena)));
    assert_eq!(
        installed.items.row_data(3).unwrap().group,
        group_title(Category::Arena)
    );
    assert_eq!(
        installed.items.row_data(4).unwrap().group,
        group_title(Category::Effect)
    );
    m.snapshot.installed.clear();
    m.snapshot.library.clear();
    let (index, p) = m.rows()[0];
    assert!(matches!(m.change(index, p), Some(Command::EnableSaved(_))));
    m.returned[0].restore_only = true;
    let (index, p) = m.rows()[0];
    assert!(matches!(m.change(index, p), Some(Command::PutBack(_))));
    let mut unknown = sample("", Kind::Unknown, "manual.asi");
    unknown.status = Status::Unsupported;
    assert!(matches!(m.group(&unknown), Group::Changed));
    m.snapshot.installed = vec![
        sample("", Kind::Unknown, "a.asi"),
        sample("", Kind::Unknown, "b.asi"),
    ];
    assert_eq!(m.rows().len(), 4);
    let (installed, library) = lists(&m);
    assert_eq!(sources(&installed), [0, 1, 2]);
    assert_eq!(installed.headings, 2);
    assert_eq!(sources(&library), [3, 4]);
    let (installed, library) = lists(&Controller::default());
    assert_eq!(sources(&installed), [0]);
    assert!(sources(&library).is_empty() && library.headings == 0);
    let mut slot = sample("raiden-c", Kind::Skin, "Asset/CHAR_Raiden_C.xxx");
    slot.conflicts = slot.files.clone();
    let mut owner = slot.clone();
    owner.status = Status::Active;
    owner.id = "midnight".into();
    owner.name = "Raiden C • Midnight".into();
    m.snapshot.library.push(owner);
    assert!(blocked_by(&m.snapshot, &slot).is_some_and(|s| s.contains("Raiden C • Midnight")));
    slot.sha256 = "073dafd54085a9ed0482c17a941fe4462d68077eef30eb81f29f4e9eb3bc5bdd".into();
    assert!(blocked_by(&m.snapshot, &slot).is_some_and(|s| s.contains("Raiden C • Midnight")));
    assert!(m.change(1, &slot).is_none());
    slot.conflicts.clear();
    assert!(matches!(m.change(1, &slot), Some(Command::Enable(_))));
    assert!(!entry(&slot).action.is_empty());
}

#[cfg(test)]
#[test]
fn disabling_packages_and_restoring_the_selection_preserve_hub_state() {
    for disabled in [false, true] {
        let selection = Selection {
            game: PathBuf::new(),
            ids: vec!["frame-lab-1".into()],
        };
        let mut controller = Controller {
            disabled,
            stale: true,
            previous: Some(selection.clone()),
            ..Default::default()
        };
        controller.apply_control(&Command::Restore);
        assert_eq!(controller.paused(), disabled);
        assert!(!controller.recovery());
        assert!(controller.previous.is_some());
        controller.apply_control(&Command::Hub(disabled));
        controller.apply_control(&Command::Previous(selection));
        assert_eq!(controller.paused(), !disabled);
        controller.previous = Some(Selection {
            game: "Folder1".into(),
            ids: vec!["a".into()],
        });
        controller.select_game(Path::new("Folder1"));
        assert!(controller.previous.is_some());
        controller.select_game(Path::new("Folder2"));
        assert!(controller.previous.is_none());
        assert!(controller.previous.is_none());
    }
}

fn original_saved(snapshot: &Snapshot, target: &str) -> String {
    if let Some(item) = snapshot
        .installed
        .iter()
        .find(|p| p.files.iter().any(|file| file == target) && p.needs_original())
    {
        let left = item.conflicts.len();
        let file = item.conflicts[0].rsplit('/').next().unwrap_or_default();
        return tr!(
            format,
            "Оригинал сохранён. Осталось файлов — {left}. Укажите оригинал {file}.",
            "Original saved. Files still needed — {left}. Select the original {file}."
        );
    }
    tr!(
        "Оригинал проверен и сохранён.",
        "Original verified and saved."
    )
    .into()
}

fn reason(e: &io::Error) -> &'static str {
    match e.kind() {
        ErrorKind::WouldBlock => tr!(
            "Сначала закройте MKX и дождитесь завершения операций.",
            "Close MKX and wait for pending operations."
        ),
        ErrorKind::Unsupported | ErrorKind::InvalidInput => tr!(
            "Хаб не распознал комплект. Выберите ZIP, папку или файлы одного мода.",
            "Unrecognized package. Select a ZIP, folder or files from a single mod."
        ),
        ErrorKind::NotFound => tr!(
            "Не хватает файлов. Проверьте папку игры и зависимости мода.",
            "Files are missing. Check the game folder and mod dependencies."
        ),
        ErrorKind::AlreadyExists => tr!(
            "Файл уже занят. Отключите другой мод и проверьте папку игры.",
            "File already in use. Disable the other mod and rescan the game."
        ),
        ErrorKind::PermissionDenied => tr!(
            "Нет доступа к файлу. Закройте игру и проверьте права на папку.",
            "File access denied. Close MKX and check folder permissions."
        ),
        _ => tr!(
            "Проверка не прошла. Проверьте файлы игры и мода. Резервные копии сохранены, если они уже созданы.",
            "Verification failed. Check the game and mod files. Existing backups are kept."
        ),
    }
}

pub(super) fn defer_connection(ui: &MainWindow, ctrl: &mut Controller) -> bool {
    // An unsupported folder cannot own a verified deployment. Keep the
    // folder picker available so the user can locate the original game.
    if ui.get_asset_dir().is_empty() {
        ui.set_manager_active(false);
        ui.set_manager_recovery(false);
        ctrl.checked = false;
        ctrl.checking = false;
        return true;
    }
    if !ctrl.checked {
        let lib = library();
        ctrl.checking =
            any_session(&lib).unwrap_or(true) || loader::has_backup(&lib).unwrap_or(true);
        ctrl.checked = true;
    }
    ui.set_manager_paused(ctrl.paused());
    ui.set_manager_recovery(ctrl.recovery());
    if ctrl.checking || ctrl.recovery() {
        ui.set_manager_active(true);
    }
    if ctrl.recovery() {
        ui.invoke_notify(
            NoticeKind::Warning,
            tr!(
                "В папке игры есть изменения. Откройте «Моды» и проверьте файлы.",
                "Game files changed. Open Mods to review them."
            )
            .into(),
        );
    }
    ctrl.paused() || ctrl.recovery() || ctrl.checking
}

pub(super) fn shutdown(s: &mut State) {
    if let Some(job) = s.manager.job.take() {
        let _ = job.join();
    }
}

fn finish(weak: Weak<MainWindow>, state: Rc<RefCell<State>>, review: bool) {
    let Some(ui) = weak.upgrade() else { return };
    let mut s = state.borrow_mut();
    let Some(job) = s.manager.job.as_ref() else {
        return;
    };
    if !job.is_finished() {
        drop(s);
        slint::Timer::single_shot(Duration::from_millis(32), move || {
            finish(weak, state, review)
        });
        return;
    }
    let job = s.manager.job.take().unwrap();
    let mut resume = false;
    match job.join() {
        Ok(Work {
            command,
            result,
            snapshot: Ok(snapshot),
        }) => {
            if matches!(command, Command::Restore) && result.is_ok() && !s.manager.recovery() {
                let ids: Vec<_> = s
                    .manager
                    .snapshot
                    .library
                    .iter()
                    .filter(|p| p.status == Status::Active)
                    .map(|p| p.id.clone())
                    .collect();
                if !ids.is_empty()
                    && let Some(game) = &s.game
                {
                    s.manager.previous = Some(Selection {
                        game: game.root.clone(),
                        ids,
                    });
                }
            }
            let changes = command.changes()
                || s.manager.checking
                || s.manager.recovery() != snapshot.data.pending;
            s.manager.checking = false;
            s.manager.checked = true;
            s.manager.stale = false;
            s.manager.problems = snapshot.problems;
            s.manager.snapshot = snapshot.data;
            s.manager.returned = snapshot.returned;
            s.manager.loader = Some(snapshot.loader);
            s.manager.loader_change = snapshot.loader_change;
            s.manager.extra = snapshot.extra;
            let mut approved = None;
            match result {
                Err(e) => {
                    let operation = match &command {
                        Command::Remove(_) => "delete-copy",
                        Command::Rename(..) => "local-name",
                        Command::Adopt(_) | Command::Detach(_) => "disable-manual",
                        Command::Disable(_) => "disable",
                        Command::Enable(_) | Command::EnableSaved(_) => "install",
                        Command::PutBack(_) => "restore-manual",
                        Command::Import(_) | Command::Inspect(_) => "import",
                        Command::Repair(..) | Command::Restore => "restore",
                        _ => "other",
                    };
                    log!(
                        "mod manager action failed: op={operation} kind={:?} os={:?}",
                        e.kind(),
                        e.raw_os_error()
                    );
                    ui.invoke_notify(NoticeKind::Warning, explain(&e).into());
                }
                Ok(()) if matches!(&command,Command::Import(batch) if batch.additions().is_empty()) =>
                {
                    ui.invoke_notify(
                        NoticeKind::Info,
                        tr!(
                            "Все выбранные моды уже есть в библиотеке.",
                            "All selected mods are already in your library."
                        )
                        .into(),
                    );
                }
                Ok(())
                    if review
                        && !matches!(&command,Command::Launch(plan) if plan.names.is_empty() && !s.manager.disabled) =>
                {
                    ask(&ui, &mut s.manager, command.clone(), "")
                }
                Ok(()) => match command {
                    Command::Restore
                    | Command::Hub(_)
                    | Command::Previous(_)
                    | Command::Connect => s.manager.apply_control(&command),
                    Command::Repair(..) if !s.manager.recovery() => ui.invoke_notify(
                        NoticeKind::Success,
                        tr!(
                            "Библиотека обновлена. Остальные моды сохранены.",
                            "Library updated. Other mods are unchanged."
                        )
                        .into(),
                    ),
                    Command::Rescan => {
                        if let Some(report) = snapshot.tables {
                            check::show(&ui, &mut s.manager, &report);
                        }
                    }
                    Command::Rename(_, ref name) => ui.invoke_notify(
                        NoticeKind::Success,
                        if name.is_empty() {
                            tr!(
                                "Исходное название восстановлено.",
                                "Original name restored."
                            )
                        } else {
                            tr!("Название сохранено.", "Name saved.")
                        }
                        .into(),
                    ),
                    Command::Remove(ref id) => {
                        if let Some(old) = s.manager.previous.as_mut() {
                            old.ids.retain(|existing| existing != id);
                            if old.ids.is_empty() {
                                s.manager.previous = None;
                            }
                        }
                    }
                    Command::Enable(_)
                    | Command::EnableSaved(_)
                    | Command::Adopt(_)
                    | Command::Detach(_)
                    | Command::Switch(..)
                    | Command::PutBack(_) => s.manager.previous = None,
                    Command::Launch(plan) => approved = Some(*plan),
                    Command::Rebuild => ui.invoke_notify(
                        NoticeKind::Success,
                        tr!("Индекс модов пересобран.", "Mod index rebuilt.").into(),
                    ),
                    Command::SaveOriginal(ref target, _) => ui.invoke_notify(
                        NoticeKind::Success,
                        original_saved(&s.manager.snapshot, target).into(),
                    ),
                    Command::Import(batch) => {
                        let count = batch.additions().len();
                        let skipped = batch.skipped();
                        let message = if skipped > 0 {
                            tr!(
                                format,
                                "Добавлено комплектов — {count}. Пропущено копий — {skipped}.",
                                "Packages added — {count}. Copies skipped — {skipped}."
                            )
                        } else {
                            tr!(
                                format,
                                "Добавлено в библиотеку — {count}.",
                                "Added to the library — {count}."
                            )
                        };
                        ui.invoke_notify(NoticeKind::Success, message.into());
                    }
                    _ => {}
                },
            }
            if changes && idle() {
                refresh_binding(&ui, s.game.as_ref());
                prepare(&ui, &mut s);
            }
            if let Some(plan) = approved {
                resume = launch::accept(&ui, &mut s, plan);
                if !resume {
                    ui.invoke_notify(
                        NoticeKind::Warning,
                        tr!(
                            "Набор модов изменился. Проверьте его и повторите запуск.",
                            "Mods changed. Check them and try launching again."
                        )
                        .into(),
                    );
                }
            }
            s.manager.update(&ui);
        }
        failed => {
            let (explicit, kind) = match failed {
                Ok(Work {
                    command,
                    snapshot: Err(error),
                    ..
                }) => {
                    log!(
                        "mod inventory failed: kind={:?} os={:?}",
                        error.kind(),
                        error.raw_os_error()
                    );
                    (matches!(command, Command::Rescan), error.kind())
                }
                _ => {
                    log!("mod inventory worker stopped");
                    (false, ErrorKind::Other)
                }
            };
            s.manager.checking = false;
            s.manager.problems.clear();
            s.manager.stale = any_session(&library()).unwrap_or(true) || ui.get_manager_active();
            s.manager.snapshot = Snapshot::default();
            s.manager.returned.clear();
            s.manager.update(&ui);
            if explicit {
                check::failed(&ui, &mut s.manager, kind);
            } else {
                ui.invoke_notify(
                    NoticeKind::Warning,
                    tr!(
                        "Не удалось проверить папку. Закройте MKX и проверьте доступ к файлам.",
                        "Could not scan the folder. Close MKX and check file access."
                    )
                    .into(),
                );
            }
        }
    }
    drop(s);
    ui.set_manager_busy(false);
    if resume && idle() {
        ui.invoke_resume_lab(true);
    }
}

fn start_job(ui: &MainWindow, s: &mut State, game: GameFolder, action: Command) {
    let changes = action.changes();
    if changes {
        if let Some(d) = s.desktop.as_mut() {
            d.pause();
        }
        ui.set_can_record(false);
        ui.set_offer_plugin(false);
    }
    ui.set_manager_busy(true);
    ui.set_manager_prompt(false);
    ui.set_manager_task(
        if matches!(
            action,
            Command::Scan
                | Command::Rescan
                | Command::Inspect(_)
                | Command::CheckLaunch
                | Command::Launch(_)
        ) {
            tr!("Проверяю файлы…", "Checking files…")
        } else {
            tr!("Подготавливаю файлы…", "Preparing files…")
        }
        .into(),
    );
    let lib = library();
    let paused = s.manager.paused();
    s.manager.job = Some(std::thread::spawn(move || {
        execute(game, lib, action, paused)
    }));
}

pub(super) fn drop_files(ui: &MainWindow, paths: Vec<PathBuf>) {
    if !ui.get_manager_can_import() || paths.is_empty() {
        return;
    }
    let Some(paths) = paths
        .iter()
        .map(|p| p.to_str().map(SharedString::from))
        .collect::<Option<Vec<_>>>()
    else {
        ui.invoke_notify(
            NoticeKind::Warning,
            tr!(
                "Не удалось прочитать имя файла.",
                "Could not read the file name."
            )
            .into(),
        );
        return;
    };
    ui.invoke_manager_drop(ModelRc::new(VecModel::from(paths)));
}

pub(super) fn install(ui: &MainWindow, state: &Rc<RefCell<State>>) {
    let weak = ui.as_weak();
    ui.on_manager_visit(move |index| {
        use slint::Model as _;
        let Some(ui) = weak.upgrade().filter(|ui| ui.get_manager_prompt()) else {
            return;
        };
        let Ok(index) = usize::try_from(index) else {
            return;
        };
        let Some(link) = ui.get_manager_links().row_data(index) else {
            return;
        };
        let address = link.url.to_string();
        win::shell(
            &ui,
            move || win::open_mod_link(&address),
            |ui, opened| {
                if !opened {
                    ui.invoke_notify(
                        NoticeKind::Warning,
                        tr!(
                            "Не удалось открыть ссылку. Проверьте браузер по умолчанию в Windows.",
                            "Could not open the link. Check your default browser in Windows."
                        )
                        .into(),
                    );
                }
            },
        );
    });
    ui.set_manager_enabled(true);
    let st = state.clone();
    let weak = ui.as_weak();
    ui.on_manager_drop(move |files| {
        use slint::Model;
        let Some(ui) = weak.upgrade() else { return };
        if !ui.get_manager_can_import() || !idle() {
            return;
        }
        let Ok(mut s) = st.try_borrow_mut() else {
            return;
        };
        let Some(game) = s.game.clone().filter(|g| g.build.is_some()) else {
            return;
        };
        if s.desktop.is_none()
            || s.manager.job.is_some()
            || s.manager.recovery()
            || s.joint
            || s.helper.is_some()
        {
            return;
        }
        let paths = files.iter().map(|p| PathBuf::from(p.as_str())).collect();
        start_job(&ui, &mut s, game, Command::Inspect(paths));
        drop(s);
        finish(weak.clone(), st.clone(), true);
    });
    let st = state.clone();
    let weak = ui.as_weak();
    ui.on_manager_action(move |key, index| {
        let Some(ui) = weak.upgrade() else { return };
        if key == "authors" && ui.get_can_open() && !ui.get_manager_busy() {
            if let Ok(mut s) = st.try_borrow_mut() {
                ask(&ui, &mut s.manager, Command::Authors, "");
            }
            return;
        }
        if key == "confirm" && matches!(st.borrow().manager.pending, Some(Command::Authors)) {
            let game = st.borrow().game.as_ref().map(|g| g.root.clone());
            st.borrow_mut().manager.pending = None;
            ui.set_manager_prompt(false);
            let Some(parent) = rfd::FileDialog::new()
                .set_title(tr!(
                    "Куда сохранить MKX-Hub-ModKit?",
                    "Where should MKX-Hub-ModKit be saved?"
                ))
                .pick_folder()
            else {
                return;
            };
            let lib = library();
            let receiver = ui.as_weak();
            ui.set_manager_task(tr!("Сохраняю примеры…", "Saving examples…").into());
            ui.set_manager_busy(true);
            std::thread::spawn(move || {
                let result = engine::guide::save(&parent, game.as_deref(), &lib);
                let _ = receiver.upgrade_in_event_loop(move |ui| {
                    ui.set_manager_busy(false);
                    match result {
                        Ok(path) => {
                            let folder = path.display();
                            ui.invoke_notify(
                                NoticeKind::Success,
                                tr!(
                                    format,
                                    "Инструкции и примеры сохранены в {folder}",
                                    "Guides and examples saved in {folder}"
                                )
                                .into(),
                            );
                        }
                        Err(e) if e.kind() == ErrorKind::AlreadyExists => ui.invoke_notify(
                            NoticeKind::Warning,
                            tr!(
                                "Папка MKX-Hub-ModKit уже есть. Выберите другое место.",
                                "MKX-Hub-ModKit already exists. Choose another location."
                            )
                            .into(),
                        ),
                        Err(_) => ui.invoke_notify(
                            NoticeKind::Warning,
                            tr!(
                                "Выберите доступную для записи папку вне игры и библиотеки модов.",
                                "Choose a writable folder outside the game and mod library."
                            )
                            .into(),
                        ),
                    }
                });
            });
            return;
        }
        if key == "cancel" {
            let pending = st.borrow_mut().manager.pending.take();
            if matches!(pending, Some(Command::Launch(_))) {
                ui.invoke_resume_lab(false);
            }
            ui.set_manager_prompt(false);
            return;
        }
        if key == "open-manager" {
            st.borrow_mut().manager.pending = None;
            ui.set_manager_prompt(false);
            ui.invoke_resume_lab(false);
            ui.set_section(Section::Mods);
            return;
        }
        if key == "toggle-group" && !ui.get_manager_busy() && !ui.get_manager_prompt() {
            if let Ok(mut s) = st.try_borrow_mut() {
                s.manager.toggle_group(index);
                s.manager.update(&ui);
            }
            return;
        }
        if key == "details" && !ui.get_manager_busy() && !ui.get_manager_prompt() {
            prompts::details(&ui, &mut st.borrow_mut().manager, index);
            return;
        }
        if key == "manage" {
            if ui.get_choosing_lab() {
                ui.set_choosing_lab(false);
                ui.invoke_resume_lab(false);
            } else {
                ui.set_mod_paths(ModelRc::default());
                ui.set_mods_restored(!ui.get_manager_enabled());
            }
            ui.set_section(Section::Mods);
            return;
        }
        if ui.get_manager_busy() || ui.get_preparing() || !ui.get_session_owner() {
            return;
        }
        let refresh = matches!(key.as_str(), "refresh" | "rescan");
        if !refresh
            && (ui.get_game_running()
                || ui.get_game_starting()
                || ui.get_watching()
                || ui.get_switching()
                || ui.get_mods_suspended()
                || ui.get_frame_lab_active()
                || !idle())
        {
            ui.invoke_notify(
                NoticeKind::Warning,
                tr!("Сначала закройте MKX.", "Close MKX first.").into(),
            );
            return;
        }
        let Ok(mut s) = st.try_borrow_mut() else {
            // A navigation callback can fire during a state update.
            if refresh {
                let weak = ui.as_weak();
                slint::Timer::single_shot(Duration::ZERO, move || {
                    if let Some(ui) = weak.upgrade()
                        && ui.get_section() == Section::Mods
                    {
                        ui.invoke_manager_action(key, -1);
                    }
                });
            } else {
                ui.invoke_notify(
                    NoticeKind::Warning,
                    tr!(
                        "Дождитесь завершения операции и повторите попытку.",
                        "Wait for the current operation to finish and try again."
                    )
                    .into(),
                );
            }
            return;
        };
        let Some(game) = s.game.clone().filter(|g| g.build.is_some()) else {
            return;
        };
        if s.desktop.is_none()
            || s.manager.job.is_some()
            || (!refresh && (s.joint || ui.get_group_active() || s.helper.is_some()))
        {
            return;
        }
        let review = matches!(key.as_str(), "import" | "preflight");
        let action = match key.as_str() {
            "refresh" => Command::Scan,
            "rescan" => Command::Rescan,
            "preflight" if !s.manager.recovery() => Command::CheckLaunch,
            "rebuild" => {
                ask(&ui, &mut s.manager, Command::Rebuild, "");
                return;
            }
            "rename"
                if ui.get_manager_prompt()
                    && ui.get_manager_detail_source() == index
                    && !s.manager.recovery() =>
            {
                let Some(p) = s.manager.package(index).filter(|p| can_rename(p)) else {
                    return;
                };
                if s.manager.is_saved_row(index) || !ui.get_manager_editing() {
                    return;
                }
                let id = p.id.clone();
                let input = ui.get_manager_name();
                let name = input.trim();
                if !name.is_empty() && !engine::names::valid(name) {
                    ui.invoke_notify(
                        NoticeKind::Warning,
                        tr!(
                            "Введите название в одну строку, до 80 символов.",
                            "Enter a single line of up to 80 characters."
                        )
                        .into(),
                    );
                    return;
                }
                let name = if name == p.name {
                    String::new()
                } else {
                    name.to_owned()
                };
                s.manager.pending = None;
                Command::Rename(id, name)
            }
            "connect" if !s.manager.recovery() => {
                let cmd = if s.manager.disabled {
                    Command::Hub(true)
                } else if s.manager.loader == Some(loader::State::Legacy) {
                    Command::Loader(true)
                } else {
                    Command::Connect
                };
                ask(&ui, &mut s.manager, cmd, "");
                return;
            }
            "confirm" => {
                let Some(cmd) = s.manager.pending.take() else {
                    return;
                };
                if let Command::Locate(id) = cmd {
                    drop(s);
                    ui.set_manager_prompt(false);
                    let lib = library();
                    win::shell(
                        &ui,
                        move || {
                            engine::copy_folder(&lib, &id).is_ok_and(|dir| win::reveal_file(&dir))
                        },
                        |ui, opened| {
                            if !opened {
                                ui.invoke_notify(
                                    NoticeKind::Warning,
                                    tr!(
                                        "Папка мода недоступна. Нажмите «Проверить папку».",
                                        "Mod folder unavailable. Select Rescan game."
                                    )
                                    .into(),
                                );
                            }
                        },
                    );
                    return;
                }
                if let Command::ChooseOriginal(target) = cmd {
                    drop(s);
                    ui.set_manager_prompt(false);
                    let Some(path) = rfd::FileDialog::new()
                        .set_title(tr!(
                            "Укажите оригинал из MKX",
                            "Select an original MKX file"
                        ))
                        .add_filter(tr!("Файлы игры", "Game files"), &["xxx", "bak", "orig"])
                        .add_filter(tr!("Все файлы", "All files"), &["*"])
                        .pick_file()
                    else {
                        return;
                    };
                    s = st.borrow_mut();
                    if s.manager.job.is_some()
                        || s.game.as_ref().is_none_or(|g| g.root != game.root)
                        || !ui.get_manager_can_edit()
                    {
                        return;
                    }
                    Command::SaveOriginal(target, path)
                } else {
                    cmd
                }
            }
            "import" if ui.get_manager_can_import() && !s.manager.recovery() => {
                drop(s);
                let paths = match picker::pick(mkx_locale::english()) {
                    Ok(Some(paths)) if !paths.is_empty() => paths,
                    Ok(_) => return,
                    Err(_) => {
                        ui.invoke_notify(
                            NoticeKind::Warning,
                            tr!(
                                "Не удалось открыть окно выбора файлов.",
                                "Could not open the file picker."
                            )
                            .into(),
                        );
                        return;
                    }
                };
                s = st.borrow_mut();
                if s.manager.job.is_some()
                    || s.game.as_ref().is_none_or(|g| g.root != game.root)
                    || !ui.get_manager_can_edit()
                {
                    return;
                }
                Command::Inspect(paths)
            }
            "restore" => {
                let cmd = if s.manager.recovery() && !s.manager.stale {
                    Command::Repair(s.manager.problems.clone(), s.manager.loader_change.clone())
                } else {
                    Command::Restore
                };
                ask(&ui, &mut s.manager, cmd, "");
                return;
            }
            "previous" if !s.manager.recovery() => {
                let Some(selection) = s.manager.previous.clone() else {
                    return;
                };
                if selection.game != game.root {
                    return;
                }
                let names: Option<Vec<_>> = selection
                    .ids
                    .iter()
                    .map(|id| {
                        s.manager
                            .snapshot
                            .library
                            .iter()
                            .find(|p| {
                                p.id == *id
                                    && p.status == Status::Ready
                                    && p.conflicts.iter().all(|path| path.starts_with("requires/"))
                            })
                            .map(|p| display_name(p).to_owned())
                    })
                    .collect();
                let Some(names) = names else {
                    ui.invoke_notify(
                        NoticeKind::Warning,
                        tr!(
                            "Набор изменился. Проверьте конфликты и включите моды по одному.",
                            "Selection changed. Check for conflicts and enable mods individually."
                        )
                        .into(),
                    );
                    return;
                };
                ask(
                    &ui,
                    &mut s.manager,
                    Command::Previous(selection),
                    &names.join("\n"),
                );
                return;
            }
            "change" if index == 0 => {
                if let Some(cmd) = s.manager.hub_action(ui.get_connected()) {
                    ask(&ui, &mut s.manager, cmd, "");
                }
                return;
            }
            "change" | "remove" if !s.manager.recovery() => {
                let Some(p) = s.manager.package(index) else {
                    return;
                };
                let command = if key == "remove" {
                    if !matches!(p.status, Status::Ready | Status::Incomplete)
                        || s.manager.is_saved_row(index)
                    {
                        return;
                    }
                    Command::Remove(p.id.clone())
                } else {
                    let Some(cmd) = s.manager.change(index, p) else {
                        return;
                    };
                    cmd
                };
                let name = display_name(p).to_owned();
                ask(&ui, &mut s.manager, command, &name);
                return;
            }
            _ => return,
        };
        start_job(&ui, &mut s, game, action);
        drop(s);
        finish(weak.clone(), st.clone(), review);
    });
}
