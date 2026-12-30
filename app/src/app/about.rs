//! One in-memory scene per installation, warmed after the first home frame.
use super::MainWindow;
use mkx_archive::art::about;
use slint::{ComponentHandle, Image, Rgb8Pixel, SharedPixelBuffer};
use std::hash::{BuildHasher, RandomState};
use std::path::PathBuf;
use std::sync::OnceLock;

fn wins_living_color(ticket: u64) -> bool {
    ticket.is_multiple_of(20)
}

// Independent of scene selection. A profile change or artwork reload
// must not grant a second chance in the same process.
pub(super) fn living_color_ticket() -> bool {
    static TICKET: OnceLock<bool> = OnceLock::new();
    *TICKET.get_or_init(|| wins_living_color(RandomState::new().hash_one(())))
}

fn layout(scene: about::Scene) -> crate::ui::AboutLayout {
    use crate::ui::AboutLayout;
    match scene {
        about::Scene::Moon => AboutLayout::Moon,
        about::Scene::Panorama => AboutLayout::Panorama,
        about::Scene::Crossroads => AboutLayout::Crossroads,
        about::Scene::Mask | about::Scene::MaskFloor | about::Scene::MaskFloorGoro => {
            AboutLayout::Mask
        }
        about::Scene::Versus => AboutLayout::Versus,
        about::Scene::Smoke | about::Scene::Hat => AboutLayout::Smoke,
    }
}

// Only tickets applicable to the current scene can reveal the special mark.
// A color transition on hover does not change the original draw.
pub(super) fn identity(pick: about::Choice) -> crate::ui::HubStyle {
    use crate::ui::HubStyle;
    use about::Scene;
    match pick.scene {
        Scene::Moon | Scene::Panorama if pick.sleigh => HubStyle::Secret,
        Scene::Panorama if pick.color && about::preview_panorama_color() => HubStyle::Secret,
        Scene::Panorama => HubStyle::Panorama,
        Scene::Crossroads if pick.rocker => HubStyle::Secret,
        Scene::MaskFloorGoro => HubStyle::Secret,
        Scene::MaskFloor if pick.bloody => HubStyle::Secret,
        _ if pick.color => HubStyle::Secret,
        Scene::Moon => HubStyle::Moon,
        Scene::Mask | Scene::MaskFloor => HubStyle::Mask,
        Scene::Hat => HubStyle::Moon,
        Scene::Crossroads | Scene::Smoke => HubStyle::Crossroads,
        Scene::Versus => HubStyle::Panorama,
    }
}

pub(super) fn bind(ui: &MainWindow, assets: Option<PathBuf>, generation: i32) {
    ui.on_preferred_layout(|| layout(about::choice().scene));
    ui.set_about_sky(Image::default());
    ui.set_about_identity(identity(about::choice()));
    ui.set_about_color(Image::default());
    ui.set_about_color_ready(false);
    ui.set_about_loading(false);
    ui.set_about_failed(false);
    ui.set_about_versus(false);
    ui.set_about_width(0);
    ui.set_about_height(0);
    let target = ui.as_weak();
    ui.on_load_about(move |width, height| {
        let Some(ui) = target.upgrade() else { return };
        let Some(folder) = assets.clone() else { return };
        let (w, h) = about::size(width as u32, height as u32);
        let requested = ui.get_requested_versus();
        let mut pick = about::choice();
        if requested {
            pick.scene = about::Scene::Versus;
        }
        let reveal = ui.get_living_color();
        let weak = target.clone();
        ui.set_about_loading(true);
        let task = std::thread::Builder::new()
            .name("about-art".into())
            .spawn(move || {
                let mut pixels = SharedPixelBuffer::<Rgb8Pixel>::new(w, h);
                let mut color = reveal.then(|| SharedPixelBuffer::<Rgb8Pixel>::new(w, h));
                let ready = about::compose_layers(
                    &folder,
                    w,
                    h,
                    pick,
                    pixels.make_mut_bytes(),
                    color.as_mut().map(|p| p.make_mut_bytes()),
                );
                let _ = weak.upgrade_in_event_loop(move |ui| {
                    if ui.get_art_generation() != generation {
                        return;
                    }
                    // A first visit may still be waiting on this job. Publish
                    // only a matching image, so resizing cannot reveal stale art.
                    if (width, height) != (ui.get_sky_width(), ui.get_sky_height())
                        || requested != ui.get_requested_versus()
                    {
                        ui.set_about_loading(false);
                        return;
                    }
                    if let Some((scene, paired)) = ready {
                        ui.set_about_failed(false);
                        ui.set_about_width(width);
                        ui.set_about_height(height);
                        ui.set_about_color_ready(reveal);
                        ui.set_about_color(
                            color
                                .filter(|_| paired)
                                .map(Image::from_rgb8)
                                .unwrap_or_default(),
                        );
                        ui.set_about_layout(layout(scene));
                        ui.set_about_identity(identity(about::Choice { scene, ..pick }));
                        ui.set_about_sky(Image::from_rgb8(pixels));
                    } else {
                        ui.set_about_sky(Image::default());
                        ui.set_about_color(Image::default());
                        ui.set_about_failed(true);
                    }
                    ui.set_about_versus(requested);
                    ui.set_about_loading(false);
                });
            });
        if task.is_err() {
            ui.set_about_versus(requested);
            ui.set_about_loading(false);
            ui.set_about_failed(true);
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::HubStyle;
    use about::Scene;

    #[test]
    fn living_color_has_one_independent_chance_in_twenty_per_session() {
        for start in [0, 7, 94, u64::MAX - 20] {
            assert_eq!(
                (start..start + 20)
                    .filter(|&t| wins_living_color(t))
                    .count(),
                1
            );
        }
        let first = living_color_ticket();
        assert!((0..32).all(|_| living_color_ticket() == first));
    }

    #[test]
    fn random_color_requires_active_home_lighting_but_the_flag_does_not() {
        let _window = super::super::install_test_window();
        let ui = MainWindow::new().unwrap();
        for bits in 0..64 {
            let flag = bits & 1 != 0;
            let ticket = bits & 2 != 0;
            let motion = bits & 4 != 0;
            let lighting = bits & 8 != 0;
            let gpu = bits & 16 != 0;
            let hardware = bits & 32 != 0;
            ui.set_living_color_flag(flag);
            ui.set_living_color_ticket(ticket);
            ui.set_animations(motion);
            ui.set_home_light_choice(lighting);
            ui.set_gpu_enabled(gpu);
            ui.set_hardware_window(hardware);
            let active = lighting && gpu && hardware;
            assert_eq!(ui.get_living_color(), motion && (flag || ticket && active));
            assert_eq!(ui.get_home_light(), active);
        }
    }

    #[test]
    fn random_color_survives_revisits_without_overriding_the_current_setting() {
        let _window = super::super::install_test_window();
        let ui = MainWindow::new().unwrap();
        ui.set_gpu_enabled(true);
        ui.set_hardware_window(true);
        ui.set_home_light_choice(true);
        ui.set_living_color_ticket(true);
        for generation in 1..=2 {
            bind(&ui, None, generation);
            ui.set_section(crate::ui::Section::About);
            assert!(ui.get_living_color());
            ui.set_section(crate::ui::Section::Settings);
            ui.set_home_light_choice(false);
            assert!(!ui.get_living_color());
            ui.set_home_light_choice(true);
            assert!(ui.get_living_color());
        }
    }

    #[test]
    fn late_profile_is_applied_before_the_next_visit_not_over_visible_artwork() {
        let _window = super::super::install_test_window();
        let ui = MainWindow::new().unwrap();
        ui.set_section(crate::ui::Section::About);
        assert!(!ui.get_requested_versus());
        ui.set_about_sky(Image::from_rgb8(SharedPixelBuffer::new(1, 1)));
        ui.set_prefer_versus(true);
        assert!(!ui.get_requested_versus());
        ui.set_section(crate::ui::Section::Game);
        assert!(ui.get_requested_versus());
        ui.set_about_versus(true);
        ui.set_section(crate::ui::Section::About);
        assert!(ui.get_requested_versus());
        ui.set_prefer_versus(false);
        assert!(!ui.get_requested_versus());
    }

    #[test]
    fn only_visible_easter_eggs_override_scene_branding() {
        for (scene, normal) in [
            (Scene::Moon, HubStyle::Moon),
            (Scene::Mask, HubStyle::Mask),
            (Scene::MaskFloor, HubStyle::Mask),
            (Scene::MaskFloorGoro, HubStyle::Secret),
            (Scene::Hat, HubStyle::Moon),
            (Scene::Panorama, HubStyle::Panorama),
            (Scene::Crossroads, HubStyle::Crossroads),
            (Scene::Versus, HubStyle::Panorama),
            (Scene::Smoke, HubStyle::Crossroads),
        ] {
            for bits in 0..32 {
                let pick = about::Choice {
                    scene,
                    close: bits & 1 != 0,
                    sleigh: bits & 2 != 0,
                    rocker: bits & 4 != 0,
                    bloody: bits & 16 != 0,
                    color: bits & 8 != 0,
                };
                let secret = (pick.sleigh && matches!(scene, Scene::Moon | Scene::Panorama))
                    || (pick.rocker && scene == Scene::Crossroads)
                    || scene == Scene::MaskFloorGoro
                    || (pick.bloody && scene == Scene::MaskFloor)
                    || (pick.color && scene != Scene::Panorama);
                assert_eq!(
                    identity(pick),
                    if secret { HubStyle::Secret } else { normal }
                );
            }
        }
    }
}
