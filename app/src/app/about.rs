//! One in-memory scene per installation, warmed after the first home frame.
use super::MainWindow;
use mkx_archive::art::about;
use slint::{ComponentHandle, Image, Rgb8Pixel, SharedPixelBuffer};
use std::path::PathBuf;

fn layout(scene: about::Scene) -> crate::ui::AboutLayout {
    use crate::ui::AboutLayout;
    match scene {
        about::Scene::Moon => AboutLayout::Moon,
        about::Scene::Panorama => AboutLayout::Panorama,
        about::Scene::Crossroads => AboutLayout::Crossroads,
        about::Scene::Mask => AboutLayout::Mask,
        about::Scene::Versus => AboutLayout::Versus,
        about::Scene::Smoke => AboutLayout::Smoke,
    }
}

// Only tickets applicable to the current scene can reveal the special mark.
// A color transition on hover does not change the original draw.
pub(super) fn identity(pick: about::Choice) -> crate::ui::HubStyle {
    use crate::ui::HubStyle;
    use about::Scene;
    match pick.scene {
        Scene::Moon | Scene::Panorama if pick.sleigh => HubStyle::Secret,
        Scene::Panorama => HubStyle::Panorama,
        Scene::Crossroads if pick.rocker => HubStyle::Secret,
        _ if pick.color => HubStyle::Secret,
        Scene::Moon => HubStyle::Moon,
        Scene::Mask => HubStyle::Mask,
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
        let reveal = ui.get_living_color() && ui.get_animations();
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
            (Scene::Panorama, HubStyle::Panorama),
            (Scene::Crossroads, HubStyle::Crossroads),
            (Scene::Versus, HubStyle::Panorama),
            (Scene::Smoke, HubStyle::Crossroads),
        ] {
            for bits in 0..16 {
                let pick = about::Choice {
                    scene,
                    close: bits & 1 != 0,
                    sleigh: bits & 2 != 0,
                    rocker: bits & 4 != 0,
                    color: bits & 8 != 0,
                };
                let secret = (pick.sleigh && matches!(scene, Scene::Moon | Scene::Panorama))
                    || (pick.rocker && scene == Scene::Crossroads)
                    || (pick.color && scene != Scene::Panorama);
                assert_eq!(
                    identity(pick),
                    if secret { HubStyle::Secret } else { normal }
                );
            }
        }
    }
}
