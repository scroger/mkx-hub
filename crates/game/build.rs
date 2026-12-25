#[cfg(feature = "in-game-overlay")]
#[path = "../ui/theme_build.rs"]
mod theme_build;

// The normal HUD uses only coverage masks.
#[cfg(feature = "replay-hud")]
fn main() {
    use ab_glyph::{Font, FontRef, ScaleFont, point};
    use std::{env, fs, path::PathBuf};

    #[cfg(feature = "in-game-overlay")]
    {
        println!("cargo:rerun-if-changed=../ui/theme_build.rs");
        theme_build::generate("../ui/theme.slint");
    }

    const FONT: &str = "../ui/fonts/IBMPlexSans-SemiBold.ttf";
    println!("cargo:rerun-if-changed={FONT}");
    let bytes = fs::read(FONT).expect("IBM Plex Sans");
    let font = FontRef::try_from_slice(&bytes).expect("TrueType font");
    let mut atlas = Vec::new();
    for scale in [48.0, 30.0] {
        let face = font.as_scaled(scale);
        for ch in "0123456789.×".chars() {
            let id = font.glyph_id(ch);
            let advance = face.h_advance(id).round() as usize;
            let glyph = id.with_scale_and_position(scale, point(0., 32.));
            let outline = font.outline_glyph(glyph).expect("outlined glyph");
            let origin = outline.px_bounds().min;
            let mut cell = [0u8; 32 * 40];
            assert!((1..=32).contains(&advance));
            outline.draw(|x, y, coverage| {
                let col = x as i32 + origin.x as i32;
                let row = y as i32 + origin.y as i32;
                if (0..advance as i32).contains(&col) && (0..40).contains(&row) {
                    cell[row as usize * 32 + col as usize] = (coverage * 255.).round() as u8;
                }
            });
            atlas.push(advance as u8);
            atlas.extend_from_slice(&cell);
        }
    }
    let out = PathBuf::from(env::var_os("OUT_DIR").expect("OUT_DIR"));
    fs::write(out.join("replay-glyphs.bin"), atlas).expect("write glyph masks");
}

#[cfg(not(feature = "replay-hud"))]
fn main() {}
