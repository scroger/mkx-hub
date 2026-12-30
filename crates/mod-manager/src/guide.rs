//! Ship the same small author guide and templates in the client and ModKit.
//! No path or content comes from an imported package.
use crate::files;
use std::{
    fs, io,
    path::{Path, PathBuf},
};

macro_rules! templates {
    ($($name:literal),+ $(,)?) => {
        const KIT:&[(&str, &[u8])] = &[
            $(($name,include_bytes!(concat!("../../../mod-kit/",$name))),)+
        ];
    };
}
templates!(
    "README.md",
    "MOD-FORMAT.md",
    "MOD-FORMAT.ru.md",
    "examples/add/mkxmod.json",
    "examples/replace/mkxmod.json",
    "examples/patch/mkxmod.json",
    "examples/plugin/mkxmod.json",
    "examples/dependencies/mkxmod.json",
    "examples/composite/mkxmod.json",
    "examples/new-slot/mkxmod.json",
    "examples/effect/mkxmod.json"
);

pub fn save(parent: &Path, game: Option<&Path>, library: &Path) -> io::Result<PathBuf> {
    let dest = parent.join("MKX-Hub-ModKit");
    if !files::directory(parent, false)? {
        return Err(io::ErrorKind::NotFound.into());
    }
    if let Some(game) = game {
        files::separate(game, &dest)?;
    }
    if files::directory(library, false)? {
        files::separate(library, &dest)?;
    }
    fs::create_dir(&dest)?;
    for (relative, bytes) in KIT {
        let path = dest.join(relative);
        files::bytes_new(&path, bytes)?;
    }
    Ok(dest)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn author_kit_is_complete_and_never_overwrites_existing_documents() -> io::Result<()> {
        let dir = tempfile::tempdir()?;
        let root = dir.path();
        let lib = root.join("lib");
        let game = root.join("game");
        fs::create_dir(&game)?;
        fs::create_dir(&lib)?;
        assert!(save(&game, Some(&game), &lib).is_err());
        assert!(save(&lib, None, &lib).is_err());
        let target = save(root, Some(&game), &lib)?;
        assert_eq!(KIT.len(), 11);
        for (path, bytes) in KIT {
            assert_eq!(fs::read(target.join(path))?, *bytes);
            if path.ends_with(".json") {
                let v: serde_json::Value = serde_json::from_slice(bytes)?;
                assert_eq!(v["format"], 1);
                assert_eq!(v["online"], "untested");
            }
        }
        let doc = target.join("README.md");
        fs::write(&doc, b"my edits")?;
        assert_eq!(
            save(root, Some(&game), &lib).unwrap_err().kind(),
            io::ErrorKind::AlreadyExists
        );
        assert_eq!(fs::read(doc)?, b"my edits");
        Ok(())
    }
}
