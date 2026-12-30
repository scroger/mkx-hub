use super::*;

#[test]
fn one_session_keeps_one_of_six_equally_likely_variants() {
    let rolls = (0..600).map(pick).collect::<Vec<_>>();
    for pose in [HatPose::Flat, HatPose::RaisedLeft, HatPose::RaisedRight] {
        for woven in [true, false] {
            let hat = Hat { pose, woven };
            assert_eq!(rolls.iter().filter(|&&roll| roll == hat).count(), 100);
        }
    }
    let initial = selected();
    assert!((0..32).all(|_| selected() == initial));
}

#[test]
fn indexed_layers_fit_their_checked_blocks() {
    fn check(size: usize, blocks: &[Block]) {
        let mut end = 0;
        let mut decoded = 0;
        for &(start, compressed, raw, lo, hi) in blocks {
            assert!(start >= end && compressed > 0 && raw <= 131072);
            assert!(lo < hi && hi <= raw);
            decoded += hi - lo;
            end = start + compressed as u64;
        }
        assert_eq!(decoded, size);
    }
    for Asset(_, size, _, blocks) in [
        CROWN,
        woven::CROWN,
        HALL,
        STEPS,
        LEFT_WAX,
        LEFT_FLAMES,
        RIGHT_WAX,
        RIGHT_FLAMES,
    ] {
        check(size, blocks);
    }
    for Map(height, Icon(_, _, width, _, blocks)) in [
        WOOD,
        CARVING,
        FINISH,
        woven::WOOD,
        woven::CARVING,
        woven::FINISH,
        STONE,
        CRACKS,
        WATER,
        RAIN,
        POOL,
        SPLAT,
        PEDESTAL,
        FLAME,
        GUARDIAN,
        WAX,
    ] {
        assert!(width.is_power_of_two() && height.is_power_of_two());
        assert!((4..=2048).contains(&width) && (4..=2048).contains(&height));
        check(width * height, blocks);
    }
    assert_eq!(HALL.1, 512 * 512);
    const { assert!(CROWN.1 >= 90487 + 2339 * 8) }
    const { assert!(woven::CROWN.1 >= 104909 + 2534 * 8) }
}

#[test]
fn missing_optional_maps_leave_small_drops_and_the_underlying_material() {
    let dir = tempfile::tempdir().unwrap();
    assert!(Runoff::load(dir.path()).is_none());
    let base = V(97., 86., 75.);
    let pixel = |pattern: Finish<'_>, x: i32, y: i32| {
        let p = V(0., x as f32 * 0.1, y as f32 * 0.1);
        pattern
            .apply(base, V::default(), p, V(0., 0., 1.), true)
            .rgb()
    };
    let mut marked = 0;
    for x in 0..100 {
        for y in 0..100 {
            assert_eq!(pixel(Finish::Stain(None), x, y), base.rgb());
            if pixel(Finish::Spray(None), x, y) != base.rgb() {
                marked += 1;
            }
        }
    }
    assert!((1..1000).contains(&marked), "unexpected coverage {marked}");
}

#[test]
#[ignore = "requires MKX_ASSET_DIR"]
fn classic_hat_retains_all_36_openings_between_the_slats() {
    let dir = std::env::var_os("MKX_ASSET_DIR").unwrap();
    let scene = View::new(Path::new(&dir), 1144, 639, Hat::default()).unwrap();
    assert!(!scene.variant.woven);
    // Look down the centre at a radius between the cap and the brim.
    // The lining can be visible through the gaps between the slats.
    let top = Camera {
        eye: V(0., 0., 500.),
        view: V(0., 0., 1.),
        right: V(1., 0., 0.),
        up: V(0., 1., 0.),
        scale: 3750.,
        x: 256.,
        y: 256.,
    };
    let frame = Frame::new(&top, &scene.faces, None, 512, 512);
    let mut slats = [false; 720];
    for (i, slat) in slats.iter_mut().enumerate() {
        let angle = (i as f32 * 0.5).to_radians();
        let x = (256. + 140. * angle.cos()) as usize;
        let y = (256. + 140. * angle.sin()) as usize;
        if let Some(hit) = frame.at(&scene.faces, x, y) {
            let V(px, py, pz) = hit.point;
            *slat = pz + 0.53 * px.hypot(py) > 16.2 && hit.normal.2 > 0.7;
        }
    }
    let gaps = slats
        .iter()
        .zip(slats.iter().cycle().skip(1))
        .filter(|(a, b)| **a && !**b)
        .count();
    assert_eq!(gaps, 36);
    // Approximately seven degrees of each ten-degree sector are solid.
    let solid = slats.iter().filter(|&&hit| hit).count();
    assert!((450..=570).contains(&solid), "{solid} solid samples");
}

#[test]
#[ignore = "requires MKX_ASSET_DIR"]
fn tilted_shells_touch_the_stone_at_the_rim_and_crown() {
    let dir = std::env::var_os("MKX_ASSET_DIR").unwrap();
    for woven in [false, true] {
        for pose in [HatPose::RaisedLeft, HatPose::RaisedRight] {
            let faces = model(Path::new(&dir), Hat { woven, pose }).unwrap();
            assert_eq!(faces.len(), if woven { 3568 } else { 2104 });
            let mut support = Vec::<V>::new();
            for v in faces.iter().flat_map(|f| f.vertices) {
                assert!(v.point.2 >= -0.026);
                if v.point.2 < -0.024
                    && support.iter().all(|p| {
                        let d = *p - v.point;
                        d.dot(d) > 0.0001
                    })
                {
                    support.push(v.point);
                }
            }
            assert_eq!(support.len(), 3);
            let a = support[1] - support[0];
            let b = support[2] - support[0];
            let span = a.dot(a).max(b.dot(b)).sqrt();
            assert!((23.5..32.).contains(&span));
            assert!(a.cross(b).2.abs() > 25.);
        }
    }
}

#[test]
#[ignore = "requires MKX_ASSET_DIR"]
fn each_view_uses_its_own_model_without_clipping_the_brim() {
    let dir = std::env::var_os("MKX_ASSET_DIR").unwrap();
    let drops = mask_floor::MARKS.load(Path::new(&dir)).unwrap();
    let mut previous = Vec::new();
    for variant in (0..6).map(pick) {
        let scene = View::new(Path::new(&dir), 480, 270, variant).unwrap();
        assert_eq!(scene.variant, variant);
        let stain = Finish::Stain(Some(scene.runoff.as_ref().unwrap()));
        let spray = Finish::Spray(Some(&drops));
        let mut pixels = Vec::new();
        let mut changed = 0;
        for y in (0..scene.height).step_by(2) {
            for x in (0..scene.width).step_by(2) {
                let a = scene.paint(x, y, spray).rgb();
                let b = scene.paint(x, y, stain).rgb();
                pixels.push(b);
                if a != b {
                    changed += 1;
                    // The two finishes may only differ on the actual hat.
                    let (i, j) = (2 * (x - scene.origin.0), 2 * (y - scene.origin.1));
                    assert!(
                        [(0, 0), (1, 0), (0, 1), (1, 1)]
                            .into_iter()
                            .any(|(dx, dy)| scene.frame.at(&scene.faces, i + dx, j + dy).is_some())
                    );
                }
            }
        }
        assert!(changed > 50, "missing separate finishes for {variant:?}");
        for other in &previous {
            assert!(other != &pixels, "duplicate rendering of {variant:?}");
        }
        previous.push(pixels);
        let (left, top) = scene.origin;
        let (right, bottom) = scene.end;
        for v in scene.faces.iter().flat_map(|f| f.vertices) {
            let camera = &scene.camera;
            let offset = v.point - camera.eye;
            let scale = camera.scale / -offset.dot(camera.view);
            let x = camera.x + scale * offset.dot(camera.right);
            let y = camera.y - scale * offset.dot(camera.up);
            assert!((left as f32..right as f32).contains(&x), "{variant:?}: {x}");
            assert!((top as f32..bottom as f32).contains(&y), "{variant:?}: {y}");
        }
    }
}
