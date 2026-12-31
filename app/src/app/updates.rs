//! UI owns preferences. Only the background worker opens the network.
use super::{MainWindow, NoticeKind, State, win};
use mkx_locale::tr;
use mkx_update::{Mode, Outcome, Preferences};
use slint::ComponentHandle;
use std::{
    cell::RefCell,
    rc::Rc,
    time::{Duration, SystemTime},
};

fn now() -> u64 {
    SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}

fn notes(english: bool) -> slint::SharedString {
    let source = if english {
        include_str!("../../../CHANGELOG.md")
    } else {
        include_str!("../../../CHANGELOG.ru.md")
    };
    let version = format!("[{}]", env!("CARGO_PKG_VERSION"));
    let mut sections = source.split("\n## ").skip(1);
    let current = sections
        .clone()
        .find(|s| s.starts_with(&version))
        .or_else(|| sections.next())
        .unwrap_or_default();
    // Prefer the short, translated highlights over the full developer log.
    let section = current.split("\n### ").nth(1).unwrap_or_default();
    let mut body = String::new();
    for line in section.lines().skip(1) {
        if let Some(item) = line.strip_prefix("- ") {
            if !body.is_empty() {
                body.push_str("\n\n");
            }
            body.push_str("• ");
            body.push_str(&item.replace('`', ""));
        } else if line.starts_with("  ") {
            body.push(' ');
            body.push_str(line.trim());
        }
    }
    body.trim().into()
}

fn render(ui: &MainWindow, p: &Preferences) {
    ui.set_update_mode(if ui.get_updates_readonly() && p.mode == Mode::Auto {
        Mode::Notify
    } else {
        p.mode
    } as i32);
    ui.set_updates_confirmed(p.confirmed);
    ui.set_update_beta(p.beta);
    let version = p.available_version().unwrap_or_default();
    ui.set_release_version(version.into());
    ui.set_update_status(match p.outcome {
        Outcome::Never => 0,
        Outcome::Failed => 1,
        Outcome::Current => 2,
        Outcome::Available(_) if p.failed_recheck => 1,
        Outcome::Available(_) if version.is_empty() => 0,
        Outcome::Available(_) => 3,
        Outcome::Skipped => 4,
    });
    let checked = if p.checked == 0 {
        String::new()
    } else {
        mkx_archive::search::timestamp_label(p.checked as i64)
    };
    ui.set_last_check(checked.into());
}

// Write access can return while the launcher is running. An unrelated
// settings save must never persist consent given only for this session.
fn active<'a>(ui: &MainWindow, s: &'a mut State) -> &'a mut Preferences {
    if ui.get_updates_readonly() {
        s.session_updates
            .get_or_insert_with(|| s.settings.updates.clone())
    } else {
        &mut s.settings.updates
    }
}

fn save(ui: &MainWindow, s: &mut State, next: Preferences) -> bool {
    if ui.get_updates_readonly() {
        render(ui, &next);
        s.session_updates = Some(next);
        return true;
    }
    let old = std::mem::replace(&mut s.settings.updates, next);
    let saved = s.settings.save();
    if let Err(ref e) = saved {
        s.settings.updates = old;
        ui.invoke_notify(
            NoticeKind::Warning,
            tr!(
                format,
                "Не удалось сохранить настройки обновлений. {e}",
                "Could not save your update preferences. {e}"
            )
            .into(),
        );
    }
    render(ui, &s.settings.updates);
    saved.is_ok()
}

// Keep in sync with the update-file states in MainWindow.
const READY: i32 = 1;
const DOWNLOAD_FAILED: i32 = 2;
const READ_ONLY: i32 = 3;
const AFTER_GAME: i32 = 4;

#[derive(Debug, PartialEq, Eq)]
enum Work {
    Catalog,
    Resume,
}

fn work(p: &Preferences, start: u64, immediate: bool, busy: bool, waiting: bool) -> Option<Work> {
    if p.due(start, immediate) && (!busy || immediate) {
        return Some(Work::Catalog);
    }
    if waiting && !busy && p.mode == Mode::Auto && p.available_version().is_some() {
        return Some(Work::Resume);
    }
    None
}

pub(super) fn resume_after_game(ui: &MainWindow) {
    if ui.get_package_status() == AFTER_GAME && !ui.get_game_running() {
        ui.invoke_check_updates(false);
    }
}

pub(super) fn install(ui: &MainWindow, state: &Rc<RefCell<State>>) -> slint::Timer {
    ui.on_release_notes(notes);
    let root = super::settings::exe_dir();
    ui.set_updates_readonly(!crate::upgrade::writable(&root));
    let prefs = state.borrow();
    let p = &prefs.settings.updates;
    render(ui, p);
    if !ui.get_updates_readonly() && mkx_update::queued(&root, p) {
        ui.set_package_status(READY);
    }

    drop(prefs);
    let weak = ui.as_weak();
    let s = state.clone();
    ui.on_choose_updates(move |mode, beta| {
        let Some(ui) = weak.upgrade() else { return };
        if ui.get_checking_updates() || !ui.get_session_owner() || ui.get_switching() {
            return;
        }
        let mut s = s.borrow_mut();
        let current = active(&ui, &mut s);
        let mut p = current.clone();
        let mode = match mode {
            0 => Mode::Auto,
            1 => Mode::Notify,
            2 => Mode::Off,
            _ => return,
        };
        if p.beta != beta {
            p.failed_recheck = false;
            p.outcome = Outcome::Never;
        }
        p.mode = mode;
        p.beta = beta;
        p.confirmed = true;
        let changed = !current.confirmed || p.mode != current.mode || p.beta != current.beta;
        if save(&ui, &mut s, p) && changed {
            ui.set_package_status(0);
            if !ui.get_updates_readonly() {
                let _ = mkx_update::discard(&super::settings::exe_dir());
            }
            drop(s);
            if mode != Mode::Off && !ui.get_preparing() {
                ui.invoke_check_updates(true);
            }
        }
    });
    let weak = ui.as_weak();
    let s = state.clone();
    ui.on_skip_update(move || {
        let Some(ui) = weak.upgrade() else { return };
        if ui.get_checking_updates() || !ui.get_session_owner() || ui.get_switching() {
            return;
        }
        let mut s = s.borrow_mut();
        let current = active(&ui, &mut s);
        let mut p = current.clone();
        if let Outcome::Available(v) = p.outcome {
            p.skipped = Some(v);
            p.failed_recheck = false;
            p.outcome = Outcome::Skipped;
            if !save(&ui, &mut s, p) {
                return;
            }
            ui.set_package_status(0);
            if !ui.get_updates_readonly() {
                let _ = mkx_update::discard(&super::settings::exe_dir());
            }
        }
    });
    let weak = ui.as_weak();
    ui.on_open_release(move || {
        let Some(ui) = weak.upgrade() else { return };
        let version = ui.get_release_version().to_string();
        win::shell(
            &ui,
            move || win::open_release(&version),
            |ui, opened| {
                if !opened {
                    ui.invoke_notify(
                        NoticeKind::Warning,
                        tr!(
                            "Не удалось открыть страницу релиза.",
                            "Could not open the release page."
                        )
                        .into(),
                    );
                }
            },
        );
    });
    let weak = ui.as_weak();
    let s = state.clone();
    ui.on_finish_check(move |status, version| {
        let Some(ui) = weak.upgrade() else { return };
        ui.set_checking_updates(false);
        ui.set_downloading(false);
        if status == 0 {
            return;
        }
        let mut s = s.borrow_mut();
        let p = active(&ui, &mut s);
        let result = match status {
            2 => Outcome::Current,
            3 => Outcome::Available(version.to_string()),
            4 => Outcome::Skipped,
            _ => Outcome::Failed,
        };
        p.record_check(now(), result, ui.get_package_status() == READY);
        render(&ui, p);
        if !ui.get_updates_readonly()
            && !ui.get_switching()
            && ui.get_session_owner()
            && s.settings.save().is_err()
        {
            ui.set_update_save_failed(true);
        }
    });
    let weak = ui.as_weak();
    let s = state.clone();
    ui.on_check_updates(move |immediate| {
        let Some(ui) = weak.upgrade() else { return };
        if ui.get_checking_updates()
            || ui.get_switching()
            || !ui.get_session_owner()
            || ui.get_preparing()
        {
            return;
        }
        let mut p = active(&ui, &mut s.borrow_mut()).clone();
        if ui.get_updates_readonly() && p.mode == Mode::Auto {
            p.mode = Mode::Notify;
        }
        let start = now();
        let busy = ui.get_game_running() || ui.get_game_starting();
        let Some(job) = work(
            &p,
            start,
            immediate,
            busy,
            ui.get_package_status() == AFTER_GAME,
        ) else {
            return;
        };
        let ready = ui.get_package_status() == READY;
        ui.set_checking_updates(true);
        ui.set_update_save_failed(false);
        let weak = ui.as_weak();
        if std::thread::Builder::new()
            .name("release-check".into())
            .spawn(move || {
                // Metadata only. A running game defers the package transfer, not discovery.
                let result = match job {
                    Work::Resume => p.outcome.clone(),
                    Work::Catalog => mkx_update::check(&p, immediate, start, || true),
                };
                let root = super::settings::exe_dir();
                let idle = || matches!(win::checked_pid(), Ok(None));
                let package_status = if ready && mkx_update::reusable(&root, &p, &result) {
                    READY
                } else if let Outcome::Available(version) = &result
                    && p.mode == Mode::Auto
                {
                    if busy || !idle() {
                        AFTER_GAME
                    } else if !crate::upgrade::writable(&root) {
                        READ_ONLY
                    } else {
                        let found = version.clone();
                        let _ = weak.upgrade_in_event_loop(move |ui| {
                            ui.set_release_version(found.into());
                            ui.set_package_status(0);
                            ui.set_downloading(true);
                        });
                        match mkx_update::download(&root, version, idle) {
                            Ok(mut stage) => {
                                if stage.queue(&root).is_ok() {
                                    READY
                                } else {
                                    READ_ONLY
                                }
                            }
                            Err(e) if e.kind() == std::io::ErrorKind::Interrupted || !idle() => {
                                AFTER_GAME
                            }
                            Err(_) => DOWNLOAD_FAILED,
                        }
                    }
                } else {
                    0
                };
                let _ = weak.upgrade_in_event_loop(move |ui| {
                    if result != Outcome::Never {
                        if package_status == READ_ONLY {
                            ui.set_updates_readonly(true);
                        }
                        ui.set_package_status(package_status);
                    }
                    let mut version = String::new();
                    // Resuming only a transfer should not move the time of the catalog check.
                    let status = if job == Work::Resume {
                        0
                    } else {
                        match result {
                            Outcome::Never => 0,
                            Outcome::Failed => 1,
                            Outcome::Current => 2,
                            Outcome::Available(v) => {
                                version = v;
                                3
                            }
                            Outcome::Skipped => 4,
                        }
                    };
                    ui.invoke_finish_check(status, version.into());
                    // The game can exit while the request is still in flight.
                    if busy && package_status == AFTER_GAME {
                        resume_after_game(&ui);
                    }
                });
            })
            .is_err()
        {
            ui.invoke_finish_check(1, Default::default());
        }
    });
    let timer = slint::Timer::default();
    let weak = ui.as_weak();
    timer.start(
        slint::TimerMode::Repeated,
        Duration::from_secs(60),
        move || {
            if let Some(ui) = weak.upgrade() {
                ui.invoke_check_updates(false);
            }
        },
    );
    timer
}

#[test]
fn startup_mode_changes_and_idle_downloads_are_independent_of_daily_polls() {
    let mut p = Preferences {
        confirmed: true,
        checked: 10,
        outcome: Outcome::Available("99.1.0".into()),
        ..Default::default()
    };
    assert_eq!(work(&p, 11, true, false, false), Some(Work::Catalog));
    assert_eq!(work(&p, 11, true, true, false), Some(Work::Catalog));
    assert_eq!(work(&p, 11, false, false, false), None);
    assert_eq!(work(&p, 11, false, true, true), None);
    assert_eq!(work(&p, 11, false, false, true), Some(Work::Resume));
    assert_eq!(work(&p, 86410, false, false, true), Some(Work::Catalog));
    p.mode = Mode::Notify;
    assert_eq!(work(&p, 11, false, false, true), None);
    assert_eq!(work(&p, 11, true, false, false), Some(Work::Catalog));
    p.mode = Mode::Off;
    assert_eq!(work(&p, 11, true, false, true), None);
    p.mode = Mode::Auto;
    p.confirmed = false;
    assert_eq!(work(&p, 11, true, false, true), None);
}

#[test]
fn update_notices_survive_warnings_and_do_not_promise_unverified_installs() {
    let _window = super::install_test_window();
    let ui = MainWindow::new().unwrap();
    ui.global::<crate::ui::Locale>().set_english(true);
    ui.set_updates_confirmed(true);
    ui.set_session_owner(true);
    ui.set_release_version("99.1.0".into());
    ui.set_update_mode(Mode::Auto as i32);
    ui.set_package_status(READY);
    ui.set_mods_restored(true);
    assert!(ui.get_update_visible());
    assert!(
        ui.get_update_message()
            .as_str()
            .contains("install automatically")
    );
    ui.set_frame_lab_active(true);
    assert!(!ui.get_update_visible());
    ui.set_frame_lab_active(false);
    assert!(ui.get_update_visible());
    ui.set_section(crate::ui::Section::Archive);
    ui.set_filter_error("Review your filters".into());
    assert!(!ui.get_update_visible());
    ui.set_filter_error(Default::default());
    assert!(ui.get_update_visible());
    ui.set_package_status(DOWNLOAD_FAILED);
    assert!(
        !ui.get_update_message()
            .as_str()
            .contains("install automatically")
    );
    ui.set_package_status(0);
    ui.set_update_mode(Mode::Notify as i32);
    assert_eq!(
        ui.get_update_message().as_str(),
        "Version 99.1.0 is available."
    );
    ui.set_update_mode(Mode::Off as i32);
    assert!(!ui.get_update_visible());
}

#[test]
#[ignore = "standalone update UI review, no network or disk writes"]
fn package_window() {
    let en = std::env::var("MKX_TEST_UPDATE_LANGUAGE").unwrap() == "en";
    let ui = MainWindow::new().unwrap();
    ui.global::<crate::ui::Locale>().set_english(en);
    ui.set_session_owner(true);
    ui.on_release_notes(notes);
    ui.set_app_version(env!("CARGO_PKG_VERSION").into());
    ui.set_animations(false);
    render(
        &ui,
        &Preferences {
            confirmed: true,
            checked: now(),
            outcome: Outcome::Available("99.1.0".into()),
            ..Default::default()
        },
    );
    ui.set_package_status(READY);
    super::notices::install(&ui);
    ui.invoke_enqueue(
        NoticeKind::Success,
        if en {
            format!("Installed {}", env!("CARGO_PKG_VERSION")).into()
        } else {
            format!("Установлена версия {}", env!("CARGO_PKG_VERSION")).into()
        },
        crate::ui::NoticeAction::Release,
        Default::default(),
    );
    let weak = ui.as_weak();
    ui.on_open_release(move || {
        if let Some(ui) = weak.upgrade() {
            ui.set_package_status(ui.get_package_status() % 3 + 1);
            if ui.get_package_status() == 3 {
                ui.set_updates_readonly(true);
                ui.set_update_mode(1);
            }
        }
    });
    slint::Timer::single_shot(Duration::from_secs(30), || {
        let _ = slint::quit_event_loop();
    });
    ui.run().unwrap();
}

#[test]
fn bilingual_release_notes() {
    let ru = notes(false);
    let en = notes(true);
    assert_ne!(ru, en);
    for text in [ru, en] {
        assert!(text.starts_with("• "));
        assert!(!text.contains("###"));
    }
}
