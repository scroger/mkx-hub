//! Only the selected scene's model blocks and texture mip levels are read.
use super::{Asset, Icon, Path, Texture, decode_rows};
use crate::art::backdrop;

include!("ranges.rs");

pub(super) fn read(dir: &Path, name: &str) -> Option<Vec<u8>> {
    let (asset, width) = source(name)?;
    (width == 0).then(|| asset.load(dir))?
}

pub(super) fn texture(dir: &Path, name: &str) -> Option<Texture> {
    if name == "tower" {
        return Some(Texture {
            width: backdrop::WIDTH as usize,
            height: backdrop::HEIGHT as usize,
            pixels: backdrop::tower(dir)?,
        });
    }
    let (Asset(file, size, hash, blocks), width) = source(name)?;
    if !width.is_power_of_two() || width * width != size || width < 4 {
        return None;
    }
    let icon = Icon("", file, width, hash, blocks);
    Some(Texture {
        width,
        height: width,
        pixels: decode_rows(dir, &icon, width)?,
    })
}
