//! The player's category and the on-disk installation method are independent.
use crate::{Kind, Package, Snapshot, Status};

#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub enum Category {
    Mod,
    Skin,
    Arena,
    Effect,
    Interface,
    Sound,
    Music,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Method {
    Loader,
    Plugin,
    PluginWithCore,
    Shaders,
    Patch,
    Replace,
    Composite,
    Unrecognized,
}

impl Package {
    pub fn category(&self) -> Category {
        // A stage can also replace its selection screen. A costume can
        // include supporting scripts. Prefer the primary content over
        // these companions, regardless of archive order.
        if self.kind == Kind::Shader {
            return Category::Effect;
        }
        let mut content = None;
        let mut script = false;
        for path in &self.files {
            let prefix = |p: &str| {
                path.get(..p.len())
                    .is_some_and(|s| s.eq_ignore_ascii_case(p))
            };
            if prefix("Asset/BGND_") {
                return Category::Arena;
            }
            let category = if prefix("Asset/CHAR_") {
                Category::Skin
            } else if prefix("Binaries/Retail/ShaderFixes/") {
                Category::Effect
            } else if prefix("Asset/SND_MUS_") {
                Category::Music
            } else if prefix("Asset/SND_") {
                Category::Sound
            } else if prefix("Asset/UI_") {
                Category::Interface
            } else {
                script |= prefix("MKScript/");
                continue;
            };
            content = Some(content.map_or(category, |prev: Category| prev.min(category)));
        }
        content.unwrap_or(if self.kind == Kind::Skin && !script {
            Category::Skin
        } else {
            Category::Mod
        })
    }

    pub fn method(&self) -> Method {
        if crate::package::is_package(&self.id)
            && self.files.iter().any(|f| {
                f.starts_with("MKScript/")
                    || f.starts_with("Config/")
                    || f.starts_with("Localization/")
                    || f == "X64TOC.txt"
            })
        {
            return Method::Composite;
        }
        match self.kind {
            Kind::Loader => Method::Loader,
            Kind::Patch => Method::Patch,
            Kind::Shader => Method::Shaders,
            Kind::Skin => Method::Replace,
            _ if self
                .files
                .iter()
                .any(|f| f.to_ascii_lowercase().ends_with(".asi")) =>
            {
                if self
                    .files
                    .iter()
                    .any(|f| f.to_ascii_lowercase().ends_with(".dll"))
                {
                    Method::PluginWithCore
                } else {
                    Method::Plugin
                }
            }
            _ => Method::Unrecognized,
        }
    }

    /// Missing originals differ from conflicts with another version. Only a
    /// verified personal copy can be detached after an original is supplied.
    pub fn needs_original(&self) -> bool {
        self.status == Status::Installed
            && !self.conflicts.is_empty()
            && (crate::package::is_package(&self.id)
                || self.method() == Method::Replace
                    && crate::custom::is_custom(&self.id)
                    && self.conflicts.first() == self.files.first())
    }
}

impl Snapshot {
    /// Resolve owners from verified inventory, never from display strings.
    pub fn owners<'a>(&'a self, package: &Package) -> Vec<&'a Package> {
        let mut owners = Vec::new();
        for other in self
            .library
            .iter()
            .filter(|p| p.status == Status::Active)
            .chain(&self.installed)
        {
            if other.kind == Kind::Loader || (!package.id.is_empty() && other.id == package.id) {
                continue;
            }
            if package
                .conflicts
                .iter()
                .any(|p| other.files.iter().any(|f| p.eq_ignore_ascii_case(f)))
            {
                owners.push(other);
            }
        }
        owners
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::catalog;

    #[test]
    fn primary_content_wins_over_companions_in_any_file_order() {
        let mut p = catalog::find("bright-training")
            .unwrap()
            .package(Status::Ready);
        assert_eq!(p.category(), Category::Arena);
        p.files.reverse();
        assert_eq!(p.category(), Category::Arena);
        for id in ["raiden-red", "raiden-gold"] {
            assert_eq!(
                catalog::find(id)
                    .unwrap()
                    .package(Status::Active)
                    .category(),
                Category::Effect
            );
        }
        p.kind = Kind::Skin;
        for (path, category) in [
            ("asset/bgnd_Custom_MapAssets.xxx", Category::Arena),
            ("Asset/UI_ps_ArenaSelect.xxx", Category::Interface),
            ("Asset/SND_MUS_Cove.xxx", Category::Music),
            ("Asset/SND_Cove.xxx", Category::Sound),
            ("Asset/Char_Triborg_A.xxx", Category::Skin),
            ("Binaries/Retail/ShaderFixes/glow.hlsl", Category::Effect),
            ("MKScript/TRAIT_Fighter.mko", Category::Mod),
        ] {
            p.files = vec![path.into()];
            assert_eq!(p.category(), category);
        }
        p.files = vec![
            "Asset/UI_Preview.xxx".into(),
            "Asset/BGND_Custom.xxx".into(),
        ];
        assert_eq!(p.category(), Category::Arena);
        p.files.reverse();
        assert_eq!(p.category(), Category::Arena);
    }
}
