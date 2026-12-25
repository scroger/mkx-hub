//! Check the exact font files used by the desktop and their numeric columns.
use skrifa::{
    FontRef, MetadataProvider,
    instance::{LocationRef, Size},
};

#[test]
fn shipped_faces_cover_both_languages_and_tabular_digits() {
    let theme = include_str!("../theme.slint");
    for (name, weight) in [("Regular", 400), ("SemiBold", 600), ("Bold", 700)] {
        let path = format!("fonts/IBMPlexSans-{name}.ttf");
        assert!(theme.contains(&format!("import \"{path}\";")));
        let bytes =
            std::fs::read(std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join(path)).unwrap();
        let face = FontRef::new(&bytes).unwrap();
        assert_eq!(face.attributes().weight.value(), weight as f32);
        let map = face.charmap();
        let metrics = face.glyph_metrics(Size::unscaled(), LocationRef::default());
        for ch in ('А'..='я').chain(' '..='~').chain("Ёё№«»·•…—–×→".chars()) {
            assert!(map.map(ch).is_some(), "{name} lacks {ch}");
        }
        let width = |ch| metrics.advance_width(map.map(ch).unwrap()).unwrap();
        for digit in '1'..='9' {
            assert_eq!(width(digit), width('0'), "{name} digit {digit}");
        }
    }
}
