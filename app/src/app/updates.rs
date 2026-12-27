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
    let version = match &p.outcome {
        Outcome::Available(v) if mkx_update::release_url(v).is_some() => v.as_str(),
        _ => "",
    };
    ui.set_release_version(version.into());
    ui.set_update_status(match p.outcome {
        Outcome::Never => 0,
        Outcome::Failed => 1,
        Outcome::Current => 2,
        Outcome::Available(_) if version.is_empty() || p.failed_recheck => 1,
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

pub(super) fn install(ui: &MainWindow, state: &Rc<RefCell<State>>) -> slint::Timer {
    ui.on_release_notes(notes);
    let root = super::settings::exe_dir();
    ui.set_updates_readonly(!crate::upgrade::writable(&root));
    let prefs = state.borrow();
    let p = &prefs.settings.updates;
    render(ui, p);
    if !ui.get_updates_readonly() && mkx_update::queued(&root, p) {
        ui.set_package_status(1);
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
        let changed = p.mode != current.mode || p.beta != current.beta;
        if save(&ui, &mut s, p) && changed {
            ui.set_package_status(0);
            if !ui.get_updates_readonly() {
                let _ = mkx_update::discard(&super::settings::exe_dir());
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
        p.record_check(now(), result, ui.get_package_status() == 1);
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
    ui.on_check_updates(move |manual| {
        let Some(ui) = weak.upgrade() else { return };
        if ui.get_checking_updates()
            || ui.get_switching()
            || !ui.get_session_owner()
            || ui.get_game_running()
            || ui.get_game_starting()
        {
            return;
        }
        let mut p = active(&ui, &mut s.borrow_mut()).clone();
        if ui.get_updates_readonly() && p.mode == Mode::Auto {
            p.mode = Mode::Notify;
        }
        let start = now();
        if !p.due(start, manual) {
            return;
        }
        let ready = ui.get_package_status() == 1;
        ui.set_checking_updates(true);
        ui.set_update_save_failed(false);
        let weak = ui.as_weak();
        if std::thread::Builder::new()
            .name("release-check".into())
            .spawn(move || {
                let result =
                    mkx_update::check(&p, manual, start, || matches!(win::checked_pid(), Ok(None)));
                let mut package_status = 0;
                if ready && mkx_update::reusable(&super::settings::exe_dir(), &p, &result) {
                    package_status = 1;
                } else if let Outcome::Available(version) = &result
                    && p.mode == Mode::Auto
                {
                    let root = super::settings::exe_dir();
                    if !crate::upgrade::writable(&root) {
                        package_status = 3;
                    } else {
                        let _ = weak.upgrade_in_event_loop(|ui| ui.set_downloading(true));
                        match mkx_update::download(&root, version, || {
                            matches!(win::checked_pid(), Ok(None))
                        }) {
                            Ok(mut stage) => {
                                package_status = if stage.queue(&root).is_ok() { 1 } else { 3 };
                            }
                            Err(_) => package_status = 2,
                        }
                    }
                }
                let _ = weak.upgrade_in_event_loop(move |ui| {
                    if result != Outcome::Never {
                        if package_status == 3 {
                            ui.set_updates_readonly(true);
                        }
                        ui.set_package_status(package_status);
                    }
                    let mut version = String::new();
                    let status = match result {
                        Outcome::Never => 0,
                        Outcome::Failed => 1,
                        Outcome::Current => 2,
                        Outcome::Available(v) => {
                            version = v;
                            3
                        }
                        Outcome::Skipped => 4,
                    };
                    ui.invoke_finish_check(status, version.into());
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
    let weak = ui.as_weak();
    slint::Timer::single_shot(Duration::from_secs(15), move || {
        if let Some(ui) = weak.upgrade() {
            ui.invoke_check_updates(false);
        }
    });
    timer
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
    ui.set_package_status(1);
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
