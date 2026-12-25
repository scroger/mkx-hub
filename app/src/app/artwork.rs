//! Desktop artwork is local to the selected installation. Each group is
//! requested once per installation. A late reply cannot replace newer art.
use super::MainWindow;
use mkx_archive::art;
use slint::{ComponentHandle, Image, Model, ModelRc, Rgba8Pixel, SharedPixelBuffer, VecModel};
use std::path::PathBuf;

fn image(bytes: &[u8], (w, h): (u32, u32)) -> Image {
    Image::from_rgba8(SharedPixelBuffer::<Rgba8Pixel>::clone_from_slice(
        bytes, w, h,
    ))
}

pub(super) fn home_mode(ui: &MainWindow) -> art::backdrop::HomeMode {
    art::backdrop::HomeMode::select(
        ui.get_home_light(),
        ui.get_animations() && ui.get_hardware_window(),
    )
}

// Mouse movement out of the picture must take precedence over a stale
// keyboard focus ring, just like navigation in the overlay.
pub(super) fn input(ui: &MainWindow, event: &slint::winit_030::winit::event::WindowEvent) {
    if !ui.get_home_light() {
        return;
    }
    use slint::winit_030::winit::{
        event::{ElementState, WindowEvent},
        keyboard::{Key, NamedKey},
    };
    match event {
        WindowEvent::CursorMoved { .. }
        | WindowEvent::CursorLeft { .. }
        | WindowEvent::MouseInput { .. }
            if ui.get_keyboard_nav() =>
        {
            ui.set_keyboard_nav(false)
        }
        WindowEvent::KeyboardInput { event: key, .. }
            if key.state == ElementState::Pressed
                && matches!(
                    key.logical_key,
                    Key::Named(
                        NamedKey::Tab
                            | NamedKey::ArrowUp
                            | NamedKey::ArrowDown
                            | NamedKey::ArrowLeft
                            | NamedKey::ArrowRight
                    )
                ) =>
        {
            ui.set_keyboard_nav(true)
        }
        _ => {}
    }
}

pub(super) fn bind(ui: &MainWindow, assets: Option<PathBuf>, generation: i32) {
    ui.set_marks_ready(false);
    ui.set_portraits_ready(false);
    ui.set_art(ModelRc::default());
    ui.set_emblem(Image::default());
    ui.set_dragon(Image::default());
    ui.set_wordmark(Image::default());
    ui.set_profile_scenery(Image::default());
    ui.set_requested_portraits(false);
    ui.set_requested_scenery(false);
    let Some(folder) = assets else {
        ui.on_load_art(|_, _| {});
        return;
    };

    let target = ui.as_weak();
    let source = folder.clone();
    ui.on_load_art(move |portraits, scenery| {
        let weak = target.clone();
        let folder = source.clone();
        let task = std::thread::Builder::new()
            .name("roster-art".into())
            .spawn(move || {
                let icons = portraits.then(|| art::load(&folder));
                let strip = if scenery {
                    art::backdrop::menu_strip(&folder)
                } else {
                    None
                };
                let _ = weak.upgrade_in_event_loop(move |ui| {
                    if ui.get_art_generation() != generation {
                        return;
                    }
                    if let Some(icons) = icons {
                        let images = icons
                            .into_iter()
                            .map(|pixels| {
                                pixels
                                    .map(|(side, bytes)| image(&bytes, (side, side)))
                                    .unwrap_or_default()
                            })
                            .collect::<Vec<_>>();
                        ui.set_art(ModelRc::new(VecModel::from(images)));
                        ui.set_portraits_ready(true);
                    }
                    if let Some(bytes) = strip {
                        ui.set_profile_scenery(image(
                            &bytes,
                            (art::backdrop::WIDTH, art::backdrop::STRIP_HEIGHT),
                        ));
                    }
                });
            });
        if portraits
            && task.is_err()
            && let Some(ui) = target.upgrade()
        {
            ui.set_portraits_ready(true);
        }
    });

    let weak = ui.as_weak();
    let task = std::thread::Builder::new()
        .name("home-marks".into())
        .spawn(move || {
            let brand = art::load_brand(&folder, art::about::show_emblem());
            let avatar = art::unknown_avatar(&folder);
            let _ = weak.upgrade_in_event_loop(move |ui| {
                if ui.get_art_generation() != generation {
                    return;
                }
                ui.set_marks_ready(true);
                if let Some(brand) = brand {
                    ui.set_dragon(image(&brand.dragon, art::Brand::DRAGON));
                    if !brand.emblem.is_empty() {
                        ui.set_emblem(image(&brand.emblem, art::Brand::EMBLEM));
                    }
                    ui.set_wordmark(image(&brand.title, art::Brand::TITLE));
                }
                if let art::UnknownAvatar::Random(rgba) = avatar
                    && ui.get_art().row_count() == 0
                {
                    let slot = art::random_slot() as usize;
                    let mut slots = vec![Image::default(); slot + 1];
                    slots[slot] = image(&rgba, (128, 128));
                    ui.set_art(ModelRc::new(VecModel::from(slots)));
                }
            });
        });
    if task.is_err() {
        ui.set_marks_ready(true);
    }
}
