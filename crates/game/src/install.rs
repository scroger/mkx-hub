//! Finding and checking the game folder (platform-independent part).
//!
//! Steam lists its libraries in `steamapps\libraryfolders.vdf`; the library that
//! has the game holds `steamapps\appmanifest_307780.acf` whose `installdir` is the
//! folder under `steamapps\common`.

use crate::version::{self, Build};
use std::fmt;
use std::path::{Path, PathBuf};

/// Steam app id of Mortal Kombat X.
pub const APP_ID: u32 = 307_780;

/// Quoted values of `key` in a Valve KeyValues text (`"key"  "value"`), unescaped.
fn kv_values<'a>(text: &'a str, key: &'a str) -> impl Iterator<Item = String> + 'a {
    text.lines().filter_map(move |line| {
        let line = line
            .trim_start_matches('\u{feff}')
            .trim_start()
            .strip_prefix('"')?;
        let (field, rest) = line.split_once('"')?;
        if !field.eq_ignore_ascii_case(key) {
            return None;
        }
        let (value, _) = rest.trim_start().strip_prefix('"')?.split_once('"')?;
        Some(value.replace(r"\\", r"\"))
    })
}

/// Library folders listed in `libraryfolders.vdf`.
pub fn library_paths(vdf: &str) -> Vec<PathBuf> {
    kv_values(vdf, "path").map(PathBuf::from).collect()
}

/// Only accept a single folder name below steamapps/common.
pub fn install_dir(acf: &str) -> Option<String> {
    if kv_values(acf, "appid").next()?.parse::<u32>().ok()? != APP_ID {
        return None;
    }
    let name = kv_values(acf, "installdir").next()?;
    if name.trim().is_empty() || name.contains(['/', '\\', ':', '\0']) || name.ends_with(['.', ' '])
    {
        return None;
    }
    Some(name)
}

/// Skip stale manifests and disconnected libraries.
pub fn find_in_steam(steam: &Path) -> Option<GameFolder> {
    if !steam.is_absolute() {
        return None;
    }
    let vdf = std::fs::read_to_string(steam.join("steamapps").join("libraryfolders.vdf")).ok();
    let mut libs = vdf.as_deref().map(library_paths).unwrap_or_default();
    if !libs.iter().any(|l| l == steam) {
        libs.insert(0, steam.to_path_buf());
    }
    libs.into_iter()
        .filter(|lib| lib.is_absolute())
        .find_map(|lib| {
            let apps = lib.join("steamapps");
            let acf =
                std::fs::read_to_string(apps.join(format!("appmanifest_{APP_ID}.acf"))).ok()?;
            check_folder(&apps.join("common").join(install_dir(&acf)?)).ok()
        })
}

/// Recheck the selected installation on every launch. Resolve fallback paths
/// lazily so a working manual selection needs no registry or Steam reads.
pub fn discover(
    preferred: Option<&Path>,
    steam: impl IntoIterator<Item = PathBuf>,
    uninstall: impl IntoIterator<Item = PathBuf>,
) -> Option<GameFolder> {
    preferred
        .filter(|p| p.is_absolute())
        .and_then(|p| check_folder(p).ok())
        .or_else(|| steam.into_iter().find_map(|p| find_in_steam(&p)))
        .or_else(|| {
            uninstall
                .into_iter()
                .filter(|p| p.is_absolute())
                .find_map(|p| check_folder(&p).ok())
        })
}

/// A checked game folder.
#[derive(Debug, Clone)]
pub struct GameFolder {
    /// The game root (contains `Binaries\Retail`).
    pub root: PathBuf,
    /// `Binaries\Retail`, where the ASI loader lives.
    pub retail: PathBuf,
    /// The supported build, or `None` for an unknown `MK10.exe`.
    pub build: Option<&'static Build>,
}

/// Why a folder is not the game folder.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FolderError {
    NoExe(PathBuf),
    Unreadable(String),
}

impl fmt::Display for FolderError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NoExe(p) => write!(
                f,
                "{} not found — this is not the Mortal Kombat X folder",
                p.display()
            ),
            Self::Unreadable(e) => write!(f, "cannot read MK10.exe: {e}"),
        }
    }
}

impl std::error::Error for FolderError {}

/// Checks a folder chosen by the user: the game root or its `Binaries\Retail`.
pub fn check_folder(dir: &Path) -> Result<GameFolder, FolderError> {
    let is_retail = dir
        .file_name()
        .is_some_and(|n| n.eq_ignore_ascii_case("Retail"))
        && dir
            .parent()
            .and_then(Path::file_name)
            .is_some_and(|n| n.eq_ignore_ascii_case("Binaries"));
    let root = if is_retail {
        dir.parent()
            .and_then(Path::parent)
            .unwrap_or(dir)
            .to_path_buf()
    } else {
        dir.to_path_buf()
    };
    let retail = root.join("Binaries").join("Retail");
    let exe = retail.join("MK10.exe");
    if !exe.is_file() {
        return Err(FolderError::NoExe(exe));
    }
    let build = version::verify(&exe).map_err(|e| FolderError::Unreadable(e.to_string()))?;
    Ok(GameFolder {
        root,
        retail,
        build,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const VDF: &str = r#""libraryfolders"
{
	"0"
	{
		"path"		"C:\\Program Files (x86)\\Steam"
		"apps"
		{
			"307780"		"46364037484"
		}
	}
	"1"
	{
		"path"		"E:\\SteamLibrary"
	}
}"#;

    #[test]
    fn parses_libraries_and_manifest() {
        assert_eq!(
            library_paths(VDF),
            [
                PathBuf::from(r"C:\Program Files (x86)\Steam"),
                PathBuf::from(r"E:\SteamLibrary")
            ]
        );
        let acf = "\"AppState\"\n{\n\t\"appid\"\t\t\"307780\"\n\t\"installdir\"\t\t\"MK10\"\n}";
        assert_eq!(install_dir(acf).as_deref(), Some("MK10"));
    }

    #[test]
    fn rejects_folder_without_exe() {
        let temp = tempfile::tempdir().unwrap();
        assert!(matches!(
            check_folder(temp.path()),
            Err(FolderError::NoExe(_))
        ));
    }

    fn manifest(library: &Path, name: &str) -> PathBuf {
        let apps = library.join("steamapps");
        std::fs::create_dir_all(&apps).unwrap();
        std::fs::write(
            apps.join("appmanifest_307780.acf"),
            format!(
                "\u{feff}\"AppState\"\n{{\n\"appid\"  \"307780\"\n\"installdir\" \"{name}\"\n}}"
            ),
        )
        .unwrap();
        apps.join("common").join(name)
    }

    fn fake_game(root: &Path) -> PathBuf {
        let retail = root.join("Binaries").join("Retail");
        std::fs::create_dir_all(&retail).unwrap();
        std::fs::write(retail.join("MK10.exe"), b"unknown build").unwrap();
        retail
    }

    #[test]
    fn rechecks_manual_selection_and_skips_stale_libraries() {
        let temp = tempfile::tempdir().unwrap();
        let steam = temp.path().join("Steam");
        let other = temp.path().join("Мои игры");
        let first = manifest(&steam, "MK10");
        let second = manifest(&other, "MK 10");
        let retail = fake_game(&first);
        fake_game(&second);
        let path = other.to_string_lossy().replace('\\', r"\\");
        std::fs::write(
            steam.join("steamapps/libraryfolders.vdf"),
            format!("// \"path\" \"ignored\"\n\"path\" \"{path}\""),
        )
        .unwrap();
        let search = |preferred: Option<&Path>| discover(preferred, [steam.clone()], []);
        assert_eq!(search(None).unwrap().root, first);
        assert_eq!(search(Some(&second)).unwrap().root, second);
        let manual = search(Some(&retail)).unwrap();
        assert_eq!(manual.root, first);
        assert_eq!(manual.retail, retail);
        assert!(manual.build.is_none());
        std::fs::rename(retail.join("MK10.exe"), retail.join("moved")).unwrap();
        assert_eq!(search(Some(&first)).unwrap().root, second);
    }

    #[test]
    fn falls_back_to_machine_install_then_uninstall_location() {
        let temp = tempfile::tempdir().unwrap();
        let missing = temp.path().join("old");
        let machine = temp.path().join("Steam");
        let game = manifest(&machine, "MK10");
        let fallback = temp.path().join("fallback");
        assert!(discover(None, [missing.clone()], [fallback.clone()]).is_none());
        fake_game(&fallback);
        let search = || {
            discover(
                None,
                [missing.clone(), machine.clone()],
                [missing.clone(), fallback.clone()],
            )
            .unwrap()
        };
        assert_eq!(search().root, fallback);
        fake_game(&game);
        assert_eq!(search().root, game);
    }

    #[test]
    fn rejects_wrong_app_and_paths_outside_common() {
        for value in [
            "",
            "..",
            r"..\MK10",
            "/other",
            r"D:\MK10",
            "MK10/../other",
            "MK10.",
        ] {
            assert_eq!(
                install_dir(&format!("\"appid\" \"307780\"\n\"installdir\" \"{value}\"")),
                None
            );
        }
        for acf in [
            "\"appid\" \"123\"\n\"installdir\" \"MK10\"",
            "\"installdir\" \"MK10\"",
            "\"appid\" \"307780\"\n\"installdir\" \"MK10",
        ] {
            assert_eq!(install_dir(acf), None);
        }
    }

    /// Real install: `MKX_GAME_DIR=<game root or Binaries\Retail> cargo test`.
    #[test]
    fn real_game_folder() {
        let Ok(dir) = std::env::var("MKX_GAME_DIR") else {
            return;
        };
        let g = check_folder(Path::new(&dir)).unwrap();
        assert!(g.build.is_some(), "{g:?}");
        let tmp = tempfile::tempdir().unwrap();
        let retail = tmp.path().join("Binaries/Retail");
        std::fs::create_dir_all(&retail).unwrap();
        let path = retail.join("MK10.exe");
        std::io::copy(
            &mut std::fs::File::open(g.retail.join("MK10.exe")).unwrap(),
            &mut std::fs::File::create_new(&path).unwrap(),
        )
        .unwrap();
        assert!(check_folder(&retail).unwrap().build.is_some());
        {
            use std::io::{Read, Seek, SeekFrom, Write};
            let mut f = std::fs::File::options()
                .read(true)
                .write(true)
                .open(&path)
                .unwrap();
            let mut byte = [0];
            f.seek(SeekFrom::End(-1)).unwrap();
            f.read_exact(&mut byte).unwrap();
            byte[0] ^= 1;
            f.seek(SeekFrom::End(-1)).unwrap();
            f.write_all(&byte).unwrap();
        }
        let changed = check_folder(tmp.path()).unwrap();
        assert_eq!(changed.retail, retail);
        assert!(changed.build.is_none());
    }
}
