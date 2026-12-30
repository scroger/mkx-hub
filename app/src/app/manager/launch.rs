//! Collect a fresh, read-only view just before launch. The screen does not
//! enable, suspend or otherwise modify installed mods as a side effect.
use super::*;

#[derive(Clone, Debug, Eq, PartialEq)]
pub(super) struct Plan {
    pub review: mods::Review,
    pub integrated: bool,
    pub names: Vec<String>,
    pub extra_shader_settings: bool,
    pub unknown_code: bool,
}

impl Plan {
    pub(super) fn from_snapshot(
        g: &GameFolder,
        inventory: &Inventory,
        paused: bool,
    ) -> io::Result<Self> {
        let app = settings::exe_dir();
        let review = mods::scan(&g.retail, &app).map_err(io::Error::other)?;
        let integrated =
            !paused && connection::connected(&g.retail, &connection::active_plugin(&app));
        if integrated && matches!(inventory.loader, loader::State::Legacy) {
            return Err(io::Error::new(ErrorKind::Unsupported, "legacy"));
        }
        if inventory.data.pending {
            return Err(ErrorKind::WouldBlock.into());
        }
        if !review.files.is_empty() && review.needs_loader {
            return Err(io::Error::new(ErrorKind::NotFound, "loader"));
        }
        let (names, unknown_code, has_shaders) = listed(&inventory.data, &review);
        Ok(Self {
            review,
            integrated,
            names,
            extra_shader_settings: has_shaders && inventory.extra,
            unknown_code,
        })
    }

    pub(super) fn description(&self) -> String {
        let mut lines = Vec::new();
        let note = if self.integrated {
            tr!(
                "Хаб подключится к игре. Если игра вылетает, отключайте моды по одному.",
                "Hub integration is on. If the game crashes, disable one mod at a time."
            )
        } else {
            tr!(
                "Игра запустится без записи матчей и оверлея хаба.",
                "Recording and the hub overlay are off for this launch."
            )
        };
        lines.push(note.to_owned());
        if !self.names.is_empty() {
            lines.push(tr!("Совместимость не гарантируется. Перед сетевой игрой отключите сторонние моды.","Compatibility is not guaranteed. Disable third-party mods before playing online.").into());
        }
        if self.unknown_code {
            lines.push(tr!("В наборе есть непроверенный код. Продолжайте, только если доверяете источнику.", "This selection contains unverified code. Continue only if you trust its source.").into());
        }
        if self.extra_shader_settings {
            lines.push(shader_warning().to_owned());
        }
        lines.push(self.names.join("\n\n"));
        lines.join("\n\n")
    }
}

fn listed(data: &Snapshot, review: &mods::Review) -> (Vec<String>, bool, bool) {
    let mut names = Vec::new();
    let mut covered = std::collections::BTreeSet::new();
    let mut unknown = false;
    let mut shaders = false;
    for p in data
        .library
        .iter()
        .filter(|p| p.status == Status::Active)
        .chain(data.installed.iter())
    {
        if p.kind == Kind::Loader
            || p.status == Status::Changed
                && p.kind == Kind::Unknown
                && !p
                    .files
                    .iter()
                    .any(|f| f.to_ascii_lowercase().ends_with(".asi"))
        {
            continue;
        }
        shaders |= p.kind == Kind::Shader;
        let mut code = Vec::new();
        for path in &p.files {
            if path.to_ascii_lowercase().ends_with(".asi") {
                let name = path
                    .strip_prefix("Binaries/Retail/")
                    .unwrap_or(path)
                    .replace('/', "\\");
                covered.insert(name.to_ascii_lowercase());
                code.push(name);
            }
        }
        unknown |= p.kind == Kind::Unknown && !code.is_empty();
        let caption = if code.is_empty() || code.len() == 1 && code[0] == display_name(p) {
            display_name(p).to_owned()
        } else {
            format!("{}  ·  {}", display_name(p), code.join(", "))
        };
        let mut line = format!("{caption}\n{}", prompts::online(p.online));
        if let Some(note) = prompts::note(p) {
            line.push('\n');
            line.push_str(&note);
        }
        names.push(line);
    }
    for item in &review.files {
        let path = item.path.to_string_lossy();
        // A named package can contain an unrecognized ASI alongside its
        // effects or assets. Deduplication is only for the visible names.
        unknown |= engine::binary_label(&item.hash).is_none();
        if !covered.contains(&path.to_ascii_lowercase()) {
            names.push(label(item).to_string());
        }
    }
    (names, unknown, shaders)
}

pub(super) fn shader_warning() -> &'static str {
    tr!(
        "3DMigoto также прочитает настройки из Binaries\\Retail\\Mods. Проверьте содержимое этой папки.",
        "3DMigoto also reads settings from Binaries\\Retail\\Mods. Check that folder before launching."
    )
}

/// Use the one approved set. Never let a failed retry retain an old grant.
pub(super) fn accept(ui: &MainWindow, s: &mut State, plan: Plan) -> bool {
    if !idle() || ui.get_game_running() || s.manager.recovery() || s.desktop.is_none() {
        return false;
    }
    if !plan.integrated {
        if let Some(desktop) = s.desktop.as_mut() {
            desktop.pause();
        }
        ui.set_can_record(false);
        return true;
    }
    let Some(game) = s.game.as_ref() else {
        return false;
    };
    if !connection::connected(
        &game.retail,
        &connection::active_plugin(&settings::exe_dir()),
    ) {
        return false;
    }
    let third_party = !plan.review.files.is_empty();
    s.approved_mods = plan.review.group;
    s.joint = plan.review.frame_lab;
    s.pending = Default::default();
    s.saw_game = false;
    ui.set_group_active(third_party && !s.joint || s.approved_mods.is_some());
    activate(ui, s);
    refresh_binding(ui, s.game.as_ref());
    ui.get_can_record() && ui.get_connected()
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn list_only_effective_mods_and_do_not_list_the_loader() {
        let item = |kind, status, name: &str| Package {
            id: name.into(),
            name: name.into(),
            kind,
            status,
            files: vec![format!("Binaries/Retail/{name}.asi")],
            conflicts: vec![],
            size: 0,
            sha256: String::new(),
            online: Default::default(),
            compatibility_note: String::new(),
            naming: Default::default(),
            attribution: Default::default(),
            requires: vec![],
            runtimes: vec![],
            import_key: String::new(),
            loader: None,
        };
        let data = Snapshot {
            installed: vec![
                item(Kind::Loader, Status::Installed, "loader"),
                item(Kind::FrameLab, Status::Installed, "frame"),
            ],
            library: vec![
                item(Kind::Unknown, Status::Active, "user"),
                item(Kind::Hook, Status::Ready, "disabled"),
            ],
            pending: false,
        };
        let (names, unknown, _) = listed(&data, &mods::Review::default());
        assert_eq!(names.len(), 2);
        assert!(names[0].starts_with("user  ·  user.asi\n"));
        assert!(names[1].starts_with("frame  ·  frame.asi\n"));
        assert!(
            names
                .iter()
                .all(|n| n.ends_with(prompts::online(engine::OnlineStatus::Untested)))
        );
        assert!(unknown);

        let shaders = Snapshot {
            library: vec![item(Kind::Shader, Status::Active, "effect")],
            ..Default::default()
        };
        let mut review = mods::Review::default();
        review.files.push(
            serde_json::from_value(serde_json::json!({
                "path": "effect.asi", "hash":"0".repeat(64), "volume":1, "id":1,
            }))
            .unwrap(),
        );
        let (names, unknown, effects) = listed(&shaders, &review);
        assert!(unknown && effects);
        assert_eq!(names.len(), 1);
    }
}
