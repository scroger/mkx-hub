//! Local mod management. Catalog recipes and separately verified custom
//! bundles define their allowed destinations. SQLite is only an index.
#![forbid(unsafe_code)]

mod catalog;
mod classification;
pub use classification::{Category, Method};
pub mod custom;
pub use custom::package;
mod files;
pub mod guide;
mod install;
mod inventory;
mod lab_runtime;
mod library;
pub mod loader;
pub mod names;
pub mod originals;
mod purge;
pub mod reconcile;
pub mod reference;
mod source;
pub mod steam;
pub mod stock;
pub mod toc;

#[rustfmt::skip]
mod patch;

pub use install::{
    SavedInstall, adopt, adopted, disable, enable, enable_saved, recover, restore_adopted,
    restore_all, saved_installs, scan, switch_frame_lab,
};
pub use inventory::{CodeFile, active_code, extra_shader_files};
pub use library::{import_reviewed, import_zip, rebuild, remove};
pub use source::inspect_zip;

/// Only reveal an existing, ordinary library folder derived from a checked ID.
pub fn copy_folder(library: &std::path::Path, id: &str) -> std::io::Result<std::path::PathBuf> {
    let path = if package::is_package(id) {
        package::folder(library, "library", id)?
    } else if custom::is_custom(id) {
        custom::directory(library, "library", id)?
    } else {
        library::folder(library, catalog::find(id)?)
    };
    if !files::directory(&path, false)? {
        return Err(std::io::ErrorKind::NotFound.into());
    }
    Ok(path)
}

/// A friendly label for one file in a launch prompt. Complete package
/// recognition additionally checks all required binaries in inventory.
pub fn binary_label(sha256: &str) -> Option<&'static str> {
    catalog::all()
        .iter()
        .find(|r| {
            r.files
                .iter()
                .any(|f| f.0.ends_with(".asi") && f.2 == sha256)
        })
        .map(|r| match r.kind {
            Kind::FrameLab => "MKX Frame Lab",
            Kind::Shader => "3DMigoto",
            _ => r.name,
        })
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Kind {
    FrameLab,
    Hook,
    Hook60,
    Shader,
    Skin,
    Patch,
    Loader,
    Unknown,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Status {
    Ready,
    Active,
    Installed,
    /// An inactive catalog copy with verified metadata but missing payloads.
    Incomplete,
    /// A complete, verified older release that requires an explicit upgrade.
    Outdated,
    Changed,
    Unsupported,
}

/// The author's assessment. Never a permission to run code or join online play.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Deserialize, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub enum OnlineStatus {
    Tested,
    #[default]
    Untested,
    NotRecommended,
    Incompatible,
}

impl OnlineStatus {
    pub(crate) fn untested(&self) -> bool {
        *self == Self::Untested
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Package {
    pub online: OnlineStatus,
    pub compatibility_note: String,
    pub attribution: package::Attribution,
    pub requires: Vec<String>,
    pub runtimes: Vec<package::Runtime>,
    /// Full contents and installation rules without archive layout. Never
    /// used as a path or as proof of ownership of an installed package.
    pub import_key: String,
    pub id: String,
    pub name: String,
    /// Local display preference only. The package record and file names stay intact.
    pub naming: names::Naming,
    pub kind: Kind,
    pub status: Status,
    /// Relative game paths, not trusted as input to any file operation.
    pub files: Vec<String>,
    pub conflicts: Vec<String>,
    /// Unpacked byte count excluding any bundled loader or external tools.
    pub size: u64,
    /// SHA-256 of the primary component (including the distinction between Hook editions).
    pub sha256: String,
    /// SHA-256 of an optional, separately identified dinput8.dll.
    pub loader: Option<String>,
}

#[derive(Clone, Debug, Default)]
pub struct Snapshot {
    pub installed: Vec<Package>,
    pub library: Vec<Package>,
    /// Includes incomplete changes that require recovery.
    pub pending: bool,
}

/// Cheap startup gate. Never trust a marker as authorization to change files.
pub fn has_session(library: &std::path::Path) -> std::io::Result<bool> {
    if !files::directory(&library.join("sessions"), false)? {
        return Ok(false);
    }
    for r in catalog::all() {
        if install::in_use(library, r)? {
            return Ok(true);
        }
    }
    Ok(false)
}

#[cfg(test)]
mod tests;

/// A verified adoption stays recoverable even if the player removed the
/// library card. Return display metadata, not an installer or a free path.
pub fn returnable(
    game: &std::path::Path,
    library: &std::path::Path,
) -> std::io::Result<Vec<Package>> {
    adopted(game, library)?
        .iter()
        .map(|id| catalog::find(id).map(|p| p.package(Status::Ready)))
        .collect()
}
