use super::*;
use engine::{custom, loader, package};

pub(super) fn any_session(lib: &Path) -> io::Result<bool> {
    Ok(engine::has_session(lib)? || custom::has_session(lib)? || package::has_session(lib)?)
}

pub(super) fn restore(game: &Path, lib: &Path, explicit: bool) -> io::Result<()> {
    // One damaged backup must not prevent a separate package from returning.
    let packs = package::restore_all(game, lib, idle, explicit);
    let custom = if explicit {
        custom::recover(game, lib, idle)
    } else {
        custom::restore_all(game, lib, idle)
    };
    let known = if explicit {
        engine::recover(game, lib, idle)
    } else {
        engine::restore_all(game, lib, idle)
    };
    packs.and(custom).and(known)?;
    if explicit && matches!(loader::state(game, lib), Ok(loader::State::Interrupted)) {
        loader::restore(game, lib, idle)?;
    }
    Ok(())
}

pub(super) fn enable(game: &Path, lib: &Path, id: &str) -> io::Result<()> {
    if package::is_package(id) {
        package::enable(game, lib, id, idle)
    } else if custom::is_custom(id) {
        custom::enable(game, lib, id, idle)
    } else {
        engine::enable(game, lib, id, idle)
    }
}

fn attach(g: &GameFolder) -> io::Result<()> {
    let app = settings::exe_dir();
    let plugin = connection::active_plugin(&app);
    if connection::legacy_loader(&g.retail) {
        return Err(io::Error::new(ErrorKind::Unsupported, "legacy"));
    }
    let review = mods::scan(&g.retail, &app).map_err(io::Error::other)?;
    if connection::connected(&g.retail, &plugin)
        && mods::exists(&g.retail.join("dinput8.dll")).map_err(io::Error::other)?
    {
        return Ok(());
    }
    if review.files.is_empty() {
        connection::change(&g.retail, &plugin, false)
    } else if review.group.is_some() {
        connection::connect_group(&g.retail, &app, &review)
    } else {
        connection::connect_lab(&g.retail, &app, &review)
    }
    .map_err(io::Error::other)
}

pub(super) struct Inventory {
    pub data: Snapshot,
    pub problems: Vec<engine::reconcile::Problem>,
    pub returned: Vec<engine::SavedInstall>,
    pub loader: loader::State,
    pub loader_change: Option<loader::Change>,
    pub extra: bool,
    pub tables: Option<engine::toc::Report>,
}

// Keep verified ASI files in the installed section when only their loader
// is gone. The pending gate still prevents launch until the next full scan.
fn missing_loader(data: &mut Snapshot, problems: &mut Vec<engine::reconcile::Problem>) {
    problems.retain(|issue| {
        if !issue.library_missing()
            && issue.files_intact()
            && let Some(p) = data.library.iter_mut().find(|p| p.id == issue.id())
            && p.files.iter().any(|f| f.ends_with(".asi"))
            && !p.conflicts.iter().any(|f| f.starts_with("requires/"))
        {
            p.status = Status::Active;
            return false;
        }
        true
    });
}

fn inventory(game: &Path, lib: &Path, mode: custom::Discovery) -> io::Result<Inventory> {
    let (mut data, mut problems) = engine::reconcile::inventory(game, lib, idle)?;
    let loader = loader::state(game, lib)?;
    let loader_change = if loader == loader::State::Interrupted {
        data.pending = true;
        let change = loader::review(game, lib)?;
        if change == loader::Change::Missing {
            missing_loader(&mut data, &mut problems);
        }
        Some(change)
    } else {
        None
    };
    let mut returned = engine::saved_installs(game, lib)?;
    returned.retain(|copy| {
        data.library.iter().any(|q| q.id == copy.package.id)
            || data.installed.iter().any(|q| q.id == copy.package.id)
            || !lib.join("dismissed").join(&copy.package.id).exists()
    });
    let migrated = returned
        .iter()
        .any(|r| !data.library.iter().any(|p| p.id == r.package.id));
    custom::refresh(game, lib, &mut data, &returned, mode)?;
    if migrated && mode != custom::Discovery::Current {
        // A pre-library copy may just have become an ordinary package.
        for p in engine::scan(game, lib)?.library {
            if !data.library.iter().any(|e| e.id == p.id) {
                data.library.push(p)
            }
        }
    }
    // A bad preference file must not block scans or recovery.
    if let Err(e) = engine::names::apply(lib, &mut data, &mut returned) {
        log!("mod labels unavailable: {:?}", e.kind());
    }
    let extra = engine::extra_shader_files(game)?;
    // Only the explicit folder check walks the entire stock TOC.
    let tables = (mode == custom::Discovery::Rescan).then(|| {
        let report = engine::toc::check_with_mods(game, &data);
        check::record(&report, &data);
        report
    });
    Ok(Inventory {
        tables,
        data,
        problems,
        returned,
        loader,
        loader_change,
        extra,
    })
}

/// Run only after the first frame and normal session recovery. Discovery
/// copies verified files into the library and never writes to the game.
pub(super) fn initial_inventory(game: PathBuf, lib: PathBuf) {
    if let Err(e) = engine::reference::with_steam(&game, win::steam_path().as_deref(), || {
        inventory(&game, &lib, custom::Discovery::Initial)
    }) {
        log!("initial mod inventory: {:?}", e.kind());
    }
}

impl Command {
    pub(super) fn changes(&self) -> bool {
        matches!(
            self,
            Self::Repair(..)
                | Self::Enable(_)
                | Self::EnableSaved(_)
                | Self::Switch(..)
                | Self::Disable(_)
                | Self::Detach(_)
                | Self::Adopt(_)
                | Self::PutBack(_)
                | Self::Hub(_)
                | Self::Restore
                | Self::Previous(_)
                | Self::Loader(_)
                | Self::Connect
        )
    }

    fn perform(&mut self, game: &GameFolder, lib: &Path) -> io::Result<()> {
        match self {
            Self::Scan | Self::Rescan => return Ok(()),
            Self::ChooseOriginal(_) => return Err(ErrorKind::InvalidInput.into()),
            Self::SaveOriginal(target, path) => {
                engine::originals::save(&game.root, lib, target, path).map_err(|e| {
                    if e.kind() == ErrorKind::InvalidData {
                        io::Error::new(ErrorKind::InvalidData, "wrong-original")
                    } else {
                        e
                    }
                })?;
                return Ok(());
            }
            Self::Inspect(paths) => {
                *self = Self::Import(Box::new(package::review(paths, lib)?));
                return Ok(());
            }
            Self::Import(batch) => return batch.commit(lib),
            Self::Rename(id, name) => {
                let current = inventory(&game.root, lib, custom::Discovery::Current)?;
                let item = current
                    .data
                    .library
                    .iter()
                    .chain(&current.data.installed)
                    .find(|p| &p.id == id && can_rename(p))
                    .ok_or_else(|| io::Error::new(ErrorKind::NotFound, "different-set"))?;
                return engine::names::rename(lib, item, name)
                    .map_err(|e| io::Error::new(e.kind(), "mod-name-save"));
            }
            Self::Remove(id) => {
                // The user can restore a manual install while confirmation
                // is open. Never delete its library copy on a stale selection.
                let current = inventory(&game.root, lib, custom::Discovery::Current)?;
                if current.data.pending
                    || current.data.installed.iter().any(|p| &p.id == id)
                    || !current.data.library.iter().any(|p| {
                        &p.id == id && matches!(p.status, Status::Ready | Status::Incomplete)
                    })
                {
                    return Err(io::Error::new(ErrorKind::InvalidData, "delete-changed"));
                }
                if package::is_package(id) {
                    package::remove(lib, id)
                } else if custom::is_custom(id) {
                    custom::remove(lib, id)
                } else {
                    engine::remove(lib, id)
                }?;
                if let Err(e) = engine::names::forget(lib, id) {
                    log!("could not forget mod label: {:?}", e.kind());
                }
                return Ok(());
            }
            Self::Rebuild => return engine::rebuild(lib),
            _ => (),
        }
        if !idle() {
            return Err(ErrorKind::WouldBlock.into());
        }
        let current = install::check_folder(&game.root)
            .map_err(|_| io::Error::from(ErrorKind::InvalidData))?;
        if current.build.is_none() || current.retail != game.retail {
            return Err(ErrorKind::InvalidData.into());
        }
        // Connection setup takes its own exclusive game access guard.
        if matches!(self, Self::Connect) {
            return attach(game);
        }
        let _access = mkx_game::session::claim_game()?;
        if !idle() {
            return Err(ErrorKind::WouldBlock.into());
        }
        let g = &game.root;
        match self {
            Self::Repair(problems, fix_loader) => {
                if let Some(change) = fix_loader.as_ref() {
                    loader::reconcile(
                        g,
                        lib,
                        &settings::exe_dir().join("Ultimate-ASI-Loader.bin"),
                        change,
                        idle,
                    )?;
                }
                if !problems.is_empty() {
                    engine::reconcile::repair(g, lib, problems, idle)?;
                }
                Ok(())
            }
            Self::Enable(id) => enable(g, lib, id),
            Self::EnableSaved(id) => engine::enable_saved(g, lib, id, idle),
            Self::Switch(from, to) => engine::switch_frame_lab(g, lib, from, to, idle),
            Self::Disable(id) if package::is_package(id) => package::disable(g, lib, id, idle),
            Self::Disable(id) if custom::is_custom(id) => custom::disable(g, lib, id, idle),
            Self::Disable(id) => engine::disable(g, lib, id, idle),
            Self::Adopt(id) => engine::adopt(g, lib, id, idle),
            Self::Detach(id) if package::is_package(id) => package::detach(g, lib, id, idle),
            Self::Detach(id) => custom::disable_external(g, lib, id, idle),
            Self::PutBack(id) => engine::restore_adopted(g, lib, id, idle),
            Self::Restore => restore(g, lib, true),
            Self::Previous(selection) => selection.restore(g, lib),
            Self::Loader(true) => loader::use_bundled(
                g,
                lib,
                &settings::exe_dir().join("Ultimate-ASI-Loader.bin"),
                idle,
            ),
            Self::Loader(false) => {
                if loader::needs_disconnect(g, lib)? {
                    return Err(io::Error::new(ErrorKind::WouldBlock, "detach-first"));
                }
                loader::restore(g, lib, idle)
            }
            Self::Launch(_) | Self::CheckLaunch => {
                package::verify_active(g, lib)?;
                engine::active_code(g, lib)?;
                custom::active_code(g, lib)?;
                Ok(())
            }
            _ => Ok(()),
        }
    }
}

pub(super) fn execute(game: GameFolder, lib: PathBuf, command: Command, paused: bool) -> Work {
    engine::reference::with_steam(&game.root.clone(), win::steam_path().as_deref(), || {
        run(game, lib, command, paused)
    })
}

fn run(game: GameFolder, lib: PathBuf, mut command: Command, paused: bool) -> Work {
    let mut result = command.perform(&game, &lib);
    let scan = match command {
        Command::Scan | Command::Repair(..) => custom::Discovery::Initial,
        Command::Rescan => custom::Discovery::Rescan,
        _ => custom::Discovery::Current,
    };
    let snapshot = inventory(&game.root, &lib, scan);
    if result.is_ok()
        && matches!(command, Command::CheckLaunch | Command::Launch(_))
        && let Ok(inventory) = &snapshot
    {
        result = launch::Plan::from_snapshot(&game, inventory, paused).and_then(|current| {
            if let Command::Launch(expected) = &command {
                if **expected != current {
                    return Err(io::Error::new(ErrorKind::InvalidData, "different-set"));
                }
            } else {
                command = Command::Launch(Box::new(current));
            }
            Ok(())
        });
    }
    Work {
        command,
        result,
        snapshot,
    }
}
