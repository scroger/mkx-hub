//! Permission to open this desktop copy at game start. Hashing and DPAPI run
//! on a worker; no process is launched by this settings screen.
use super::{MainWindow, State, connection, settings};
use crate::ui::NoticeKind;
use mkx_game::hub_start;
use mkx_locale::tr;
use slint::ComponentHandle;
use std::{cell::RefCell, rc::Rc};

fn save(ui: &MainWindow, st: &mut State, grant: Vec<u8>) {
    let enabled = !grant.is_empty();
    let mut next = st.settings.clone();
    next.game_start = grant;
    if next.save().is_err() {
        ui.invoke_notify(
            NoticeKind::Warning,
            tr!(
                "Не удалось сохранить настройку запуска. Перезапустите хаб и попробуйте снова.",
                "Could not save your startup preference. Restart the hub and try again."
            )
            .into(),
        );
        return;
    }
    st.settings = next;
    ui.set_start_with_game(enabled);
    ui.set_start_needs_review(false);
}

fn finish(
    weak: slint::Weak<MainWindow>,
    state: Rc<RefCell<State>>,
    retail: std::path::PathBuf,
    job: std::thread::JoinHandle<Option<Vec<u8>>>,
) {
    if !job.is_finished() {
        slint::Timer::single_shot(std::time::Duration::from_millis(32), move || {
            finish(weak, state, retail, job)
        });
        return;
    }
    let Some(ui) = weak.upgrade() else { return };
    ui.set_start_checking(false);
    let mut st = state.borrow_mut();
    let grant = job.join().ok().flatten().filter(|_| {
        ui.get_connected()
            && ui.get_session_owner()
            && !ui.get_mods_suspended()
            && st.game.as_ref().is_some_and(|g| g.retail == retail)
    });
    if let Some(bytes) = grant {
        save(&ui, &mut st, bytes);
    } else {
        ui.invoke_notify(NoticeKind::Warning,tr!("Не удалось включить запуск. Проверьте связь с MKX и запустите хаб без прав администратора с локального диска.","Cannot enable startup. Check game integration and run the hub from a local drive without administrator rights.").into());
    }
}

pub(super) fn check(ui: &MainWindow, st: &State) {
    if st.settings.game_start.is_empty() {
        return;
    }
    let Some(game) = &st.game else { return };
    let grant = st.settings.game_start.clone();
    let retail = game.retail.clone();
    let active = connection::active_plugin(&settings::exe_dir());
    let weak = ui.as_weak();
    let generation = ui.get_art_generation();
    std::thread::spawn(move || {
        let valid = hub_start::selected(&grant, &retail, &active);
        let _ = weak.upgrade_in_event_loop(move |ui| {
            if ui.get_art_generation() == generation
                && ui.get_start_with_game()
                && !ui.get_start_checking()
            {
                ui.set_start_needs_review(!valid);
            }
        });
    });
}

pub(super) fn install(ui: &MainWindow, state: &Rc<RefCell<State>>) {
    ui.set_start_with_game(!state.borrow().settings.game_start.is_empty());
    let weak = ui.as_weak();
    let s = state.clone();
    ui.on_toggle_game_start(move |enabled| {
        let Some(ui) = weak.upgrade() else { return };
        if ui.get_start_checking() || !ui.get_session_owner() {
            return;
        }
        if !enabled {
            save(&ui, &mut s.borrow_mut(), Vec::new());
            return;
        }
        let Some(retail) = s
            .borrow()
            .game
            .as_ref()
            .filter(|g| g.build.is_some())
            .map(|g| g.retail.clone())
        else {
            return;
        };
        if !ui.get_connected() || !ui.get_can_record() || ui.get_mods_suspended() {
            return;
        }
        let plugin = connection::active_plugin(&settings::exe_dir());
        ui.set_start_checking(true);
        let path = retail.clone();
        let job = std::thread::spawn(move || {
            if connection::connected(&path, &plugin) && connection::verify_loader(&path).is_ok() {
                hub_start::consent(&path)
                    .ok()
                    .filter(|grant| hub_start::selected(grant, &path, &plugin))
            } else {
                None
            }
        });
        finish(ui.as_weak(), s.clone(), retail, job);
    });
}
