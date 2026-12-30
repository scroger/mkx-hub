//! Discover and verify the installation independently of the first frame.
//! The existing tray, file handoff and update paths need a fully checked
//! session before acknowledging their request, so they still wait here.
use super::{
    GameFolder, MainWindow, Section, Settings, State, connection, game_folder, prepare,
    refresh_startup, rescan, set_game, settings, update_game, win,
};
use slint::Weak;
use std::cell::RefCell;
use std::rc::Rc;
use std::thread::JoinHandle;
use std::time::Duration;

pub(super) struct Discovery {
    folder: Option<GameFolder>,
    pid: Option<u32>,
    account: Option<u32>,
}

fn discover(settings: Option<&Settings>) -> Discovery {
    let folder = settings.and_then(game_folder);
    let (pid, account) = win::processes().unwrap_or_default();
    Discovery {
        folder,
        pid,
        account,
    }
}

pub(super) fn begin(settings: &Settings) -> Option<JoinHandle<Discovery>> {
    let settings = settings.clone();
    std::thread::Builder::new()
        .name("game-discovery".into())
        .spawn(move || discover(Some(&settings)))
        .ok()
}

pub(super) fn complete(
    weak: Weak<MainWindow>,
    state: Rc<RefCell<State>>,
    task: Option<JoinHandle<Discovery>>,
    offer_association: bool,
    background: bool,
) {
    let Some(ui) = weak.upgrade() else { return };
    if task.as_ref().is_some_and(|job| !job.is_finished()) {
        slint::Timer::single_shot(Duration::from_millis(16), move || {
            complete(weak, state, task, offer_association, background);
        });
        return;
    }
    let mut s = state.borrow_mut();
    let Discovery {
        folder,
        pid,
        account,
    } = task.and_then(|job| job.join().ok()).unwrap_or_else(|| {
        let skip = s.desktop.is_none() && !ui.get_settings_warning().is_empty();
        discover((!skip).then_some(&s.settings))
    });
    if folder.is_none() && ui.get_settings_warning().is_empty() && ui.get_section() == Section::Game
    {
        refresh_startup(&ui);
        ui.set_section(Section::Settings);
    }
    set_game(&ui, &mut s, folder);
    rescan(&ui, &mut s);
    ui.set_viewer(mkx_ui::viewer_id(account.unwrap_or_default()).into());
    update_game(&ui, &mut s, pid);
    prepare(&ui, &mut s);
    if !ui.get_manager_paused() && !ui.get_manager_recovery() {
        super::game_start::check(&ui, &s);
    }
    let pending = offer_association && (background || ui.get_mod_dialog());
    ui.set_offer_association(offer_association && !background);
    if let Some(game) = &s.game
        && ui.get_can_record()
        && !ui.get_game_running()
    {
        let plugin = connection::active_plugin(&settings::exe_dir());
        if let Some(install) = connection::offer(&game.retail, &plugin, ui.get_connected()) {
            ui.set_needs_loader(install);
            ui.set_offer_plugin(true);
        }
    }
    if s.settings.association_pending != pending {
        s.settings.association_pending = pending;
        let _ = s.settings.save();
    }
    #[cfg(feature = "mod-manager")]
    super::manager::start_discovery(&ui, &s);
    drop(s);
    // Releasing this gate can immediately dispatch a waiting recording.
    ui.set_preparing(false);
    // Session ownership is known and the settings borrow has been released.
    // The catalog request itself never runs on the UI thread.
    ui.invoke_check_updates(true);
}

#[cfg(test)]
mod tests {
    use super::*;
    use slint::platform::{self, PointerEventButton, WindowEvent};
    use slint::{ComponentHandle, LogicalPosition, PhysicalSize, Rgb8Pixel};
    use std::cell::Cell;

    #[test]
    fn lighting_needs_a_gpu_window_and_preserves_the_saved_preference() {
        let _window = super::super::install_test_window();
        let ui = MainWindow::new().unwrap();
        ui.set_home_light_choice(true);
        ui.set_gpu_enabled(true);
        assert!(!ui.get_can_light() && !ui.get_home_light());
        ui.set_hardware_window(true);
        assert!(ui.get_can_light() && ui.get_home_light());
        ui.set_gpu_enabled(false);
        assert!(!ui.get_can_light() && !ui.get_home_light());
        ui.set_gpu_enabled(true);
        assert!(ui.get_home_light());
        ui.set_home_light_choice(false);
        ui.set_hardware_window(false);
        ui.set_hardware_window(true);
        assert!(!ui.get_home_light());
    }

    #[test]
    fn first_frame_requires_the_current_profile_picture_and_background() {
        let _window = super::super::install_test_window();
        let ui = MainWindow::new().unwrap();
        ui.set_marks_ready(true);
        ui.set_backdrop_ready(true);
        ui.set_backdrop_portrait(0);
        assert!(ui.get_home_ready());
        ui.set_profile_data(crate::ui::ProfileData {
            position: 1,
            avatar: 9,
            ..Default::default()
        });
        assert!(!ui.get_home_ready());
        ui.set_backdrop_portrait(9);
        assert!(!ui.get_home_ready());
        ui.set_portraits_ready(true);
        assert!(ui.get_home_ready());
        ui.set_backdrop_ready(false);
        assert!(!ui.get_home_ready());
    }

    #[test]
    fn header_uses_the_same_launch_gate_and_does_not_change_pages() {
        let window = super::super::install_test_window();
        let ui = MainWindow::new().unwrap();
        let calls = Rc::new(Cell::new(0));
        let counter = calls.clone();
        ui.on_play_game(move || counter.set(counter.get() + 1));
        ui.set_animations(false);
        ui.set_game_found(true);
        ui.set_updates_confirmed(true);
        ui.show().unwrap();
        window.set_size(PhysicalSize::new(900, 520));
        let mut pixels = vec![Rgb8Pixel::default(); 900 * 520];
        let mut click = || {
            platform::update_timers_and_animations();
            window.request_redraw();
            window.draw_if_needed(|r| {
                r.render(&mut pixels, 900);
            });
            let position = LogicalPosition::new(606., 30.);
            let button = PointerEventButton::Left;
            window.dispatch_event(WindowEvent::PointerMoved { position });
            window.dispatch_event(WindowEvent::PointerPressed { position, button });
            window.dispatch_event(WindowEvent::PointerReleased { position, button });
        };
        for page in [
            Section::Profile,
            Section::Archive,
            Section::Settings,
            Section::About,
        ] {
            ui.set_section(page);
            let before = calls.get();
            click();
            assert_eq!(calls.get(), before + 1);
            assert_eq!(ui.get_section(), page);
        }
        let before = calls.get();
        ui.set_preparing(true);
        click();
        ui.set_preparing(false);
        ui.set_game_starting(true);
        click();
        ui.set_game_starting(false);
        ui.set_game_running(true);
        click();
        ui.set_game_running(false);
        ui.set_mod_error("test".into());
        click();
        assert_eq!(calls.get(), before);
        ui.set_mod_error(Default::default());
        ui.set_game_found(false);
        ui.set_session_owner(false);
        click();
        assert_eq!(ui.get_section(), Section::About);
        ui.set_session_owner(true);
        ui.set_mods_suspended(true);
        click();
        assert_eq!(ui.get_section(), Section::About);
        ui.set_mods_suspended(false);
        click();
        assert_eq!(ui.get_section(), Section::Settings);
        assert_eq!(calls.get(), before);
    }
}
