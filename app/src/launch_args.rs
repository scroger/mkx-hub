//! Public switches are separate from the launcher's internal update protocol.
use mkx_archive::art::about::Preview;
use mkx_locale::tr;
use std::ffi::OsString;

#[derive(Default, Debug)]
pub(crate) struct Options {
    pub(crate) living_color: bool,
    pub(crate) scene: Option<Preview>,
    pub(crate) replay: Option<OsString>,
}

#[derive(Debug, PartialEq)]
pub(crate) enum Issue {
    Help,
    Scene,
    Replay,
}

pub(crate) fn parse(args: impl IntoIterator<Item = OsString>) -> Result<Options, Issue> {
    let mut args = args.into_iter();
    let mut options = Options::default();
    while let Some(arg) = args.next() {
        if arg == "--living-color" {
            options.living_color = true;
            continue;
        }
        let scene = if arg == "--about-scene" {
            Some(args.next().ok_or(Issue::Help)?)
        } else {
            arg.to_str()
                .and_then(|s| s.strip_prefix("--about-scene="))
                .map(OsString::from)
        };
        if let Some(value) = scene {
            if options.scene.is_some() {
                return Err(Issue::Scene);
            }
            let name = value.to_str().ok_or(Issue::Scene)?;
            if name == "list" || name == "help" {
                return Err(Issue::Help);
            }
            options.scene = Some(Preview::parse(name).ok_or(Issue::Scene)?);
        } else if options.replay.replace(arg).is_some() {
            return Err(Issue::Replay);
        }
    }
    Ok(options)
}

// Only forward a fully validated, display-only invocation to the updated
// app. Never pass along a recording, an internal protocol verb or help.
pub(crate) fn display_switches(args: Vec<OsString>) -> Vec<OsString> {
    if parse(args.iter().cloned()).is_ok_and(|o| o.replay.is_none()) {
        args
    } else {
        Vec::new()
    }
}

pub(crate) fn explain(issue: Issue) -> String {
    if issue == Issue::Replay {
        return tr!("Откройте одну запись за раз.", "Open one replay at a time.").to_owned();
    }
    let intro = if issue == Issue::Scene {
        tr!(
            "Не удалось выбрать сцену. Укажите один вариант из списка.",
            "Unknown or duplicate scene. Choose one entry from the list."
        )
    } else {
        tr!(
            "Сцены для вкладки «О программе»",
            "Scenes for the About tab"
        )
    };
    let names = Preview::names()
        .collect::<Vec<_>>()
        .chunks(2)
        .map(|pair| pair.join("    "))
        .collect::<Vec<_>>()
        .join("\n");
    let hint = tr!(
        "Добавьте +color для постоянного цвета или --living-color для цвета при наведении с включёнными анимациями. +x показывает эмблему, кроме панорамы и avp. Перед запуском выйдите из хаба через значок рядом с часами.",
        "Use +color for permanent color or --living-color for color on hover with animations enabled. +x adds the emblem except on panoramas and avp. Exit the hub from the system tray before starting it."
    );
    format!("{intro}\n\nMKX-Hub.exe --about-scene=raiden-right+color\n\n{names}\n\n{hint}")
}

#[cfg(test)]
mod tests {
    use super::*;
    fn read(args: &[&str]) -> Result<Options, Issue> {
        parse(args.iter().map(OsString::from))
    }
    #[test]
    fn only_display_options_survive_an_interactive_update() {
        let options = ["--living-color", "--about-scene", "raiden-right+color"].map(OsString::from);
        assert_eq!(display_switches(options.to_vec()), options);
        for other in [
            "x.mkxr",
            "--after-update",
            "--restore-mods",
            "--about-scene=list",
            "--about-scene=bad",
        ] {
            assert!(display_switches(vec![other.into()]).is_empty());
        }
    }

    #[test]
    fn explicit_scene_and_living_color_coexist_with_one_recording() {
        for args in [
            vec!["--living-color", "--about-scene=raiden-left", "a b.mkxr"],
            vec!["--about-scene", "raiden-left", "--living-color", "a b.mkxr"],
            vec!["a b.mkxr", "--about-scene=raiden-left", "--living-color"],
        ] {
            let options = read(&args).unwrap();
            assert!(options.living_color);
            assert_eq!(options.scene, Preview::parse("raiden-left"));
            assert_eq!(options.replay, Some(OsString::from("a b.mkxr")));
        }
        assert!(!read(&[]).unwrap().living_color);
        assert!(read(&["--living-color"]).unwrap().scene.is_none());
        assert_eq!(read(&["--about-scene=list"]).unwrap_err(), Issue::Help);
        assert_eq!(read(&["--about-scene"]).unwrap_err(), Issue::Help);
        assert_eq!(read(&["--about-scene=bad"]).unwrap_err(), Issue::Scene);
        assert_eq!(
            read(&["--about-scene=moon", "--about-scene=smoke"]).unwrap_err(),
            Issue::Scene
        );
        assert_eq!(read(&["a.mkxr", "b.mkxr"]).unwrap_err(), Issue::Replay);
    }
}
