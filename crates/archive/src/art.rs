//! Optional interface artwork from the local game installation.
use sha2::{Digest, Sha256};
use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::Path;

// Physical offset, compressed and decoded lengths, and the range of BC7
// texture data inside the decoded LZO block. All bounds come from our index.
type Block = (u64, usize, usize, usize, usize);
struct Icon(&'static str, &'static str, usize, u128, &'static [Block]);
include!("icons.rs");
include!("brand.rs");
include!("random_select.rs");
pub mod about;
pub mod backdrop;

/// Stable within the current model only. Zero denotes a missing image.
pub fn slot(key: &str) -> i32 {
    ICONS
        .binary_search_by_key(&key, |i| i.0)
        .map_or(0, |i| i as i32 + 1)
}

/// The sorted index groups each portrait with its three numbered traits.
/// The roster test checks this invariant so rendering a row needs no new key.
pub fn fighter_slots(script: &str, number: usize) -> (i32, i32) {
    let portrait = slot(script);
    let variation = if portrait > 0 && (1..=3).contains(&number) {
        portrait + number as i32
    } else {
        0
    };
    (portrait, variation)
}

/// The last slot holds the random select portrait, when available.
pub fn random_slot() -> i32 {
    ICONS.len() as i32 + 1
}

/// Load in a worker. Missing DLC or a modified block affects only its own slots.
pub fn load(folder: &Path) -> Vec<Option<(u32, Vec<u8>)>> {
    std::iter::once(None)
        .chain(ICONS.iter().map(|icon| decode(folder, icon)))
        .chain(std::iter::once_with(|| match unknown_avatar(folder) {
            UnknownAvatar::Random(rgba) => Some((128, rgba)),
            UnknownAvatar::Glyph(_) => None,
        }))
        .collect()
}

#[derive(Debug)]
pub struct Brand {
    pub dragon: Vec<u8>,
    pub title: Vec<u8>,
    /// Empty when the caller did not request the optional background mark.
    pub emblem: Vec<u8>,
}

impl Brand {
    pub const DRAGON: (u32, u32) = (336, 336);
    pub const TITLE: (u32, u32) = (1008, 104);
    pub const EMBLEM: (u32, u32) = (432, 376);
}

fn crop(data: &[u8], x: usize, y: usize, (w, h): (u32, u32)) -> Vec<u8> {
    let mut out = Vec::with_capacity((w * h * 4) as usize);
    for row in data
        .as_chunks::<{ 1024 * 4 }>()
        .0
        .iter()
        .skip(y)
        .take(h as usize)
    {
        out.extend_from_slice(&row[x * 4..(x + w as usize) * 4]);
    }
    out
}

/// The game stores the random selection cell on a separate atlas. Only read
/// the relevant strips, on demand, when no fighter portrait is available.
#[derive(Debug)]
pub enum UnknownAvatar {
    /// 128 x 128 RGBA, like a fighter portrait.
    Random(Vec<u8>),
    /// Render using the current UI font, without requiring any game assets.
    Glyph(char),
}

pub fn unknown_avatar(folder: &Path) -> UnknownAvatar {
    match decode_rows(folder, &RANDOM_SELECT[0], 132) {
        Some(rows) => UnknownAvatar::Random(crop(&rows, 0, 1, (128, 128))),
        None => UnknownAvatar::Glyph('?'),
    }
}

/// Both atlases must match. Only decode the BC7 rows containing the marks.
pub fn brand(folder: &Path) -> Option<Brand> {
    load_brand(folder, true)
}

/// The dragon and X share one atlas. Skip allocating the X on ordinary launches.
pub fn load_brand(folder: &Path, include_emblem: bool) -> Option<Brand> {
    let symbols = decode_rows(folder, &BRAND[0], 376)?;
    let lettering = decode_rows(folder, &BRAND[1], 104)?;
    let mut title = crop(&lettering, 6, 0, Brand::TITLE);
    // White lettering is baked onto a dark watermark. Isolate its coverage.
    for pixel in title.as_chunks_mut::<4>().0 {
        let alpha = (u16::from(pixel[0].saturating_sub(40)) * 255 / 215) as u8;
        pixel.copy_from_slice(&[255, 255, 255, alpha]);
    }
    Some(Brand {
        dragon: crop(&symbols, 32, 30, Brand::DRAGON),
        title,
        emblem: if include_emblem {
            crop(&symbols, 402, 0, Brand::EMBLEM)
        } else {
            Vec::new()
        },
    })
}

fn decode(folder: &Path, icon: &Icon) -> Option<(u32, Vec<u8>)> {
    let rgba = decode_rows(folder, icon, icon.2)?;
    if icon.2 == 64 {
        return trim_trait(rgba, icon.2);
    }
    Some((icon.2 as u32, rgba))
}

// Trait textures have uneven transparent margins. Fit the visible mark into
// a square once in the loader, before scaling it down to a portrait badge.
fn trim_trait(mut rgba: Vec<u8>, side: usize) -> Option<(u32, Vec<u8>)> {
    let (mut left, mut top, mut right, mut bottom) = (side, side, 0, 0);
    for (i, pixel) in rgba.as_chunks_mut::<4>().0.iter_mut().enumerate() {
        let alpha = pixel[3];
        if alpha == 0 {
            continue;
        }
        let (x, y) = (i % side, i / side);
        left = left.min(x);
        top = top.min(y);
        right = right.max(x);
        bottom = bottom.max(y);
        // Keep fine strokes visible after downsampling, preserving soft edges.
        let inverse = u16::from(255 - alpha);
        pixel[3] = 255 - (inverse * inverse / 255) as u8;
    }
    if left == side {
        return None;
    }
    let size = (right - left).max(bottom - top) + 1;
    let origin =
        |min: usize, max: usize| ((min + max + 1).saturating_sub(size) / 2).min(side - size);
    let x = origin(left, right);
    let y = origin(top, bottom);
    for row in 0..size {
        let start = ((row + y) * side + x) * 4;
        rgba.copy_within(start..start + size * 4, row * size * 4);
    }
    rgba.truncate(size * size * 4);
    Some((size as u32, rgba))
}

// Ranges are build-time constants, never dimensions or offsets supplied by a package.
fn read_blocks(
    folder: &Path,
    file: &str,
    checksum: u128,
    blocks: &[Block],
    expected: usize,
) -> Option<Vec<u8>> {
    let mut input = File::open(folder.join(file)).ok()?;
    let mut compressed = vec![0; blocks.iter().map(|b| b.1).sum()];
    let mut remaining = compressed.as_mut_slice();
    for &(pos, size, ..) in blocks {
        input.seek(SeekFrom::Start(pos)).ok()?;
        input.read_exact(&mut remaining[..size]).ok()?;
        remaining = &mut remaining[size..];
    }
    // Check the first 128 bits of SHA-256 before decoding any data.
    if Sha256::digest(&compressed)[..16] != checksum.to_be_bytes() {
        return None;
    }
    let mut texture = Vec::with_capacity(expected);
    let mut rest = compressed.as_slice();
    for &(_, size, len, lo, hi) in blocks {
        let mut block = vec![0; len];
        if lzokay::decompress::decompress(&rest[..size], &mut block).ok()? != len {
            return None;
        }
        texture.extend_from_slice(&block[lo..hi]);
        rest = &rest[size..];
    }
    (texture.len() == expected).then_some(texture)
}

fn decode_rows(
    folder: &Path,
    Icon(_, file, width, checksum, blocks): &Icon,
    height: usize,
) -> Option<Vec<u8>> {
    let texture = read_blocks(folder, file, *checksum, blocks, width * height)?;
    let mut rgba = vec![0; width * height * 4];
    let pitch = width * 4;
    for (row, pixels) in texture
        .chunks_exact(pitch)
        .zip(rgba.chunks_exact_mut(pitch * 4))
    {
        for (i, block) in row.as_chunks::<16>().0.iter().enumerate() {
            bcdec_rs::bc7(block, &mut pixels[i * 16..], pitch);
        }
    }
    Some(rgba)
}

#[cfg(test)]
mod tests {
    use super::*;
    use mkx_record::names::ROSTER;

    #[test]
    fn unknown_avatar_never_requires_game_assets() {
        let temp = tempfile::tempdir().unwrap();
        let fallback = || {
            assert!(matches!(
                unknown_avatar(temp.path()),
                UnknownAvatar::Glyph('?')
            ))
        };
        fallback();
        let icon = &RANDOM_SELECT[0];
        let f = File::create(temp.path().join(icon.1)).unwrap();
        fallback();
        let &(pos, len, ..) = icon.4.last().unwrap();
        f.set_len(pos + len as u64).unwrap();
        fallback();
    }

    #[test]
    #[ignore = "requires MKX_ASSET_DIR with the game"]
    fn installed_random_select() {
        let folder = std::env::var_os("MKX_ASSET_DIR").unwrap();
        let UnknownAvatar::Random(pixels) = unknown_avatar(Path::new(&folder)) else {
            panic!("missing random selection cell")
        };
        assert_eq!(pixels.len(), 128 * 128 * 4);
        let light = |x: usize, y: usize| pixels[(128 * y + x) * 4] > 190;
        assert!(light(64, 29) && light(60, 78));
        assert!(!light(5, 5) && !light(122, 122));
    }

    #[test]
    fn brand_rejects_missing_truncated_and_modified_atlases() {
        let tmp = tempfile::tempdir().unwrap();
        assert!(brand(tmp.path()).is_none());
        for (atlas, height) in BRAND.iter().zip([376, 104]) {
            assert_eq!(
                atlas.4.iter().map(|b| b.4 - b.3).sum::<usize>(),
                1024 * height
            );
            let file = File::create(tmp.path().join(atlas.1)).unwrap();
            assert!(decode_rows(tmp.path(), atlas, height).is_none());
            let &(pos, len, ..) = atlas.4.last().unwrap();
            file.set_len(pos + len as u64).unwrap();
            assert!(decode_rows(tmp.path(), atlas, height).is_none());
        }
        assert!(brand(tmp.path()).is_none());
    }

    #[test]
    #[ignore = "requires MKX_ASSET_DIR with the game"]
    fn installed_brand() {
        let folder = std::env::var_os("MKX_ASSET_DIR").unwrap();
        let marks = brand(Path::new(&folder)).unwrap();
        let plain = load_brand(Path::new(&folder), false).unwrap();
        assert_eq!(plain.dragon, marks.dragon);
        assert_eq!(plain.title, marks.title);
        assert!(plain.emblem.is_empty());
        for (pixels, (width, height)) in [
            (marks.dragon, Brand::DRAGON),
            (marks.title, Brand::TITLE),
            (marks.emblem, Brand::EMBLEM),
        ] {
            assert_eq!(pixels.len(), (width * height * 4) as usize);
            let alpha = pixels.as_chunks::<4>().0.iter().map(|p| p[3]);
            assert!(alpha.clone().any(|a| a == 0));
            assert!(alpha.clone().any(|a| a == 255));
        }
    }

    #[test]
    fn index_covers_every_search_key() {
        let mut keys = Vec::new();
        for f in ROSTER {
            assert_eq!(fighter_slots(f.script, 0), (slot(f.script), 0));
            keys.push((f.script.to_owned(), 128));
            for n in 1..=3 {
                let key = format!("{}{n}", f.script);
                assert_eq!(fighter_slots(f.script, n), (slot(f.script), slot(&key)));
                keys.push((key, 64));
            }
        }
        keys.sort();
        assert_eq!(keys.len(), ICONS.len());
        for ((key, side), icon) in keys.iter().zip(ICONS) {
            assert_eq!((key.as_str(), *side), (icon.0, icon.2));
            assert_eq!(icon.4.iter().map(|b| b.4 - b.3).sum::<usize>(), side * side);
            assert!(
                icon.4
                    .iter()
                    .all(|b| b.3 < b.4 && b.4 <= b.2 && b.2 <= 131072)
            );
        }
        assert_eq!(fighter_slots("unknown", 1), (0, 0));
    }

    #[test]
    fn trait_crop_preserves_aspect_and_edges() {
        assert!(trim_trait(vec![0; 100], 5).is_none());
        let mut data = vec![0; 100];
        for i in [3, 4, 13] {
            data[i * 4 + 3] = 128;
        }
        let (size, cropped) = trim_trait(data, 5).unwrap();
        assert_eq!(size, 3);
        assert_eq!(cropped.len(), 36);
        let alpha: Vec<_> = cropped.as_chunks::<4>().0.iter().map(|p| p[3]).collect();
        assert_eq!(alpha, [0, 192, 192, 0, 0, 0, 0, 192, 0]);
    }

    #[test]
    fn missing_truncated_and_modified_packages_are_optional() {
        let tmp = tempfile::tempdir().unwrap();
        let icon = &ICONS[0];
        let path = tmp.path().join(icon.1);
        assert!(load(tmp.path()).iter().all(Option::is_none));
        let file = File::create(path).unwrap();
        assert!(decode(tmp.path(), icon).is_none());
        for &(pos, len, ..) in icon.4 {
            file.set_len(pos + len as u64).unwrap();
        }
        assert!(decode(tmp.path(), icon).is_none());
    }

    #[test]
    #[ignore = "requires MKX_ASSET_DIR with the game and DLC"]
    fn installed_art() {
        let folder = std::env::var_os("MKX_ASSET_DIR").unwrap();
        let model = load(Path::new(&folder));
        for icon in ICONS {
            let (side, rgba) = model[slot(icon.0) as usize].as_ref().expect(icon.1);
            if icon.2 == 64 {
                assert!((1..=64).contains(side));
            } else {
                assert_eq!(*side as usize, icon.2);
            }
            assert_eq!(rgba.len(), (*side as usize).pow(2) * 4);
            assert!(
                rgba.as_chunks::<4>().0.iter().any(|p| p[3] > 0),
                "{}",
                icon.0
            );
        }
    }
}
