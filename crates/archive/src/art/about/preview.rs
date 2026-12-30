//! Optional, process-local preview. Never persisted or sent to the game.
use super::{Choice, OnceLock, Scene};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Preview {
    pub(super) choice: Choice,
    pub(super) hat: Option<u64>,
    pub(super) emblem: bool,
}

pub(super) static SELECTED: OnceLock<Preview> = OnceLock::new();

// List only supported combinations. The last six spell out the two hats at each angle.
const NAMES: &[(&str, Scene)] = &[
    ("moon", Scene::Moon),
    ("moon-santa", Scene::Moon),
    ("panorama", Scene::Panorama),
    ("panorama-santa", Scene::Panorama),
    ("mask", Scene::Mask),
    ("mask-floor", Scene::MaskFloor),
    ("mask-floor-blood", Scene::MaskFloor),
    ("mask-floor-goro", Scene::MaskFloorGoro),
    ("mask-floor-goro-blood", Scene::MaskFloorGoro),
    ("crossroads", Scene::Crossroads),
    ("crossroads-rocker", Scene::Crossroads),
    ("crossroads-close", Scene::Crossroads),
    ("crossroads-close-rocker", Scene::Crossroads),
    ("smoke", Scene::Smoke),
    ("avp", Scene::Versus),
    ("raiden", Scene::Hat),
    ("raiden-tournament", Scene::Hat),
    ("raiden-left", Scene::Hat),
    ("raiden-tournament-left", Scene::Hat),
    ("raiden-right", Scene::Hat),
    ("raiden-tournament-right", Scene::Hat),
];

impl Preview {
    pub fn names() -> impl Iterator<Item = &'static str> {
        NAMES.iter().map(|&(name, _)| name)
    }

    pub fn parse(arg: &str) -> Option<Self> {
        if arg.len() > 64 || !arg.is_ascii() {
            return None;
        }
        let arg = arg.to_ascii_lowercase();
        let mut parts = arg.split('+');
        let name = parts.next()?;
        let &(_, scene) = NAMES.iter().find(|(n, _)| *n == name)?;
        let mut color = false;
        let mut emblem = false;
        for part in parts {
            match part {
                "color" if !color => color = true,
                "x" if !emblem && !matches!(scene, Scene::Versus | Scene::Panorama) => {
                    emblem = true
                }
                _ => return None,
            }
        }
        let hat = (scene == Scene::Hat).then(|| {
            let pose = if name.ends_with("-left") {
                2
            } else if name.ends_with("-right") {
                4
            } else {
                0
            };
            pose + u64::from(name.contains("-tournament"))
        });
        Some(Self {
            choice: Choice {
                scene,
                sleigh: name.ends_with("-santa"),
                close: name.contains("-close"),
                rocker: name.ends_with("-rocker"),
                bloody: name.ends_with("-blood"),
                color,
            },
            hat,
            emblem,
        })
    }

    /// Set once before the splash, profile or artwork worker can request a draw.
    pub fn select(self) -> bool {
        SELECTED.set(self).is_ok()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn presets_cover_every_scene_and_hat_and_never_reroll_modifiers() {
        let mut hats = Vec::new();
        let mut seen = Vec::new();
        for name in Preview::names() {
            let p = Preview::parse(name).unwrap();
            assert!(!p.choice.color && !p.emblem);
            let colored = Preview::parse(&format!("{name}+color")).unwrap();
            assert!(colored.choice.color);
            assert_eq!(colored.choice.scene, p.choice.scene);
            assert_eq!(colored.hat, p.hat);
            if let Some(hat) = p.hat {
                hats.push(hat);
            }
            seen.push(p.choice.scene);
        }
        assert_eq!(hats, [0, 1, 2, 3, 4, 5]);
        for s in super::super::SCENES.into_iter().chain([
            Scene::MaskFloor,
            Scene::MaskFloorGoro,
            Scene::Versus,
        ]) {
            assert!(seen.contains(&s));
        }
        let p = Preview::parse("CROSSROADS-close-rocker+x+color").unwrap();
        assert!(p.choice.close && p.choice.rocker && p.choice.color && p.emblem);
        assert!(Preview::parse("mask-floor-blood").unwrap().choice.bloody);
        let goro = Preview::parse("mask-floor-goro+x").unwrap();
        assert_eq!(goro.choice.scene, Scene::MaskFloorGoro);
        assert!(goro.emblem && !goro.choice.bloody);
        let combined = Preview::parse("mask-floor-goro-blood+color+x").unwrap();
        assert_eq!(combined.choice.scene, Scene::MaskFloorGoro);
        assert!(combined.emblem && combined.choice.bloody && combined.choice.color);
        assert!(Preview::parse("moon-santa").unwrap().choice.sleigh);
        assert!(Preview::parse("panorama-santa").unwrap().choice.sleigh);
        for invalid in [
            "",
            "sky",
            "moon+",
            "moon+color+color",
            "moon+x+x",
            "avp+x",
            "panorama+x",
            "mask-santa",
            "mask-goro",
            "mask-blood",
            "raiden-blood",
            "../mask",
        ] {
            assert!(Preview::parse(invalid).is_none());
        }
    }
}
