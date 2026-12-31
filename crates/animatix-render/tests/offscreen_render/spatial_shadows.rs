use animatix::timeline::SceneDimensions;

use super::{build_checked, new_renderer, render};

fn shadow_pixel_counts(shadowed: &[u8], unshadowed: &[u8]) -> (u32, u32) {
    let mut darkened = 0u32;
    let mut brightened = 0u32;
    for (a, b) in shadowed.as_chunks::<4>().0.iter().zip(unshadowed.as_chunks::<4>().0) {
        let la = 0.2126 * f64::from(a[0]) + 0.7152 * f64::from(a[1]) + 0.0722 * f64::from(a[2]);
        let lb = 0.2126 * f64::from(b[0]) + 0.7152 * f64::from(b[1]) + 0.0722 * f64::from(b[2]);
        if lb - la > 12.0 {
            darkened += 1;
        }
        if la - lb > 6.0 {
            brightened += 1;
        }
    }
    (darkened, brightened)
}

#[test]
fn default_on_shadows_darken_box_under_sphere_and_respect_shadows_false() {
    let Some(mut renderer) = new_renderer() else {
        return;
    };
    let dims = SceneDimensions {
        width: 160,
        height: 120,
    };
    let with_shadows = build_checked(
        r#"
config { canvas_size:(160,120) }
#0s
stage: Space3D, at:(80,62), view:ortho(azimuth: 35deg, pitch: 32deg), light_dir:(0.35,0.2,1.0) {
  floor: Box3D, size:(110,110,6), xyz:(0,0,-14), color:hex_color("d8dde6")
  ball: Sphere, radius:14, xyz:(8,4,14), color:hex_color("d26656")
}
"#,
    );
    let without_shadows = build_checked(
        r#"
config { canvas_size:(160,120) }
#0s
stage: Space3D, at:(80,62), view:ortho(azimuth: 35deg, pitch: 32deg), light_dir:(0.35,0.2,1.0), shadows:false {
  floor: Box3D, size:(110,110,6), xyz:(0,0,-14), color:hex_color("d8dde6")
  ball: Sphere, radius:14, xyz:(8,4,14), color:hex_color("d26656")
}
"#,
    );
    let lit = render(&mut renderer, &with_shadows, 0.0, dims);
    let unshadowed = render(&mut renderer, &without_shadows, 0.0, dims);

    let (darkened_pixels, brightened_pixels) = shadow_pixel_counts(&lit.rgba, &unshadowed.rgba);
    assert!(
        darkened_pixels >= 80,
        "expected visible shadow cast by Sphere onto Box3D floor, got only {darkened_pixels} darkened pixels"
    );
    assert_eq!(brightened_pixels, 0, "enabling shadows must not brighten any pixels");
}

#[test]
fn mesh_caster_darkens_floor_and_cylinder_receiver() {
    let Some(mut renderer) = new_renderer() else {
        return;
    };
    let dims = SceneDimensions {
        width: 160,
        height: 120,
    };
    let with_shadows = build_checked(
        r#"
config { canvas_size:(160,120) }
#0s
stage: Space3D, at:(80,62), view:ortho(azimuth: 32deg, pitch: 30deg), light_dir:(0.4,0.15,1.0) {
  floor: Box3D, size:(110,110,6), xyz:(0,0,-16), color:hex_color("d8dde6")
  post: Cylinder, radius:10, height:36, xyz:(10,4,4), color:hex_color("45c5bb")
}
"#,
    );
    let without_shadows = build_checked(
        r#"
config { canvas_size:(160,120) }
#0s
stage: Space3D, at:(80,62), view:ortho(azimuth: 32deg, pitch: 30deg), light_dir:(0.4,0.15,1.0), shadows:false {
  floor: Box3D, size:(110,110,6), xyz:(0,0,-16), color:hex_color("d8dde6")
  post: Cylinder, radius:10, height:36, xyz:(10,4,4), color:hex_color("45c5bb")
}
"#,
    );
    let shadowed = render(&mut renderer, &with_shadows, 0.0, dims);
    let unshadowed = render(&mut renderer, &without_shadows, 0.0, dims);

    let (darkened_pixels, brightened_pixels) =
        shadow_pixel_counts(&shadowed.rgba, &unshadowed.rgba);
    assert!(
        darkened_pixels >= 80,
        "expected Cylinder mesh to cast a visible shadow onto Box3D floor, got only {darkened_pixels} darkened pixels"
    );
    assert_eq!(brightened_pixels, 0, "enabling shadows must not brighten any pixels");
}

#[test]
fn multiple_spaces_in_same_frame_keep_distinct_shadows() {
    let Some(mut renderer) = new_renderer() else {
        return;
    };
    let dims = SceneDimensions {
        width: 240,
        height: 120,
    };
    let both_shadowed = build_checked(
        r#"
config { canvas_size:(240,120) }
#0s
left: Space3D, at:(60,62), view:ortho(azimuth: 32deg, pitch: 30deg), light_dir:(0.5,0.2,1.0) {
  floor_l: Box3D, size:(76,76,6), xyz:(0,0,-14), color:hex_color("d8dde6")
  ball_l: Sphere, radius:12, xyz:(0,0,14), color:hex_color("d26656")
}
right: Space3D, at:(180,62), view:ortho(azimuth: 32deg, pitch: 30deg), light_dir:(-0.5,-0.2,1.0) {
  floor_r: Box3D, size:(76,76,6), xyz:(0,0,-14), color:hex_color("d8dde6")
  ball_r: Sphere, radius:12, xyz:(0,0,14), color:hex_color("45c5bb")
}
"#,
    );
    let both_unshadowed = build_checked(
        r#"
config { canvas_size:(240,120) }
#0s
left: Space3D, at:(60,62), view:ortho(azimuth: 32deg, pitch: 30deg), light_dir:(0.5,0.2,1.0), shadows:false {
  floor_l: Box3D, size:(76,76,6), xyz:(0,0,-14), color:hex_color("d8dde6")
  ball_l: Sphere, radius:12, xyz:(0,0,14), color:hex_color("d26656")
}
right: Space3D, at:(180,62), view:ortho(azimuth: 32deg, pitch: 30deg), light_dir:(-0.5,-0.2,1.0), shadows:false {
  floor_r: Box3D, size:(76,76,6), xyz:(0,0,-14), color:hex_color("d8dde6")
  ball_r: Sphere, radius:12, xyz:(0,0,14), color:hex_color("45c5bb")
}
"#,
    );
    let shadowed = render(&mut renderer, &both_shadowed, 0.0, dims);
    let unshadowed = render(&mut renderer, &both_unshadowed, 0.0, dims);

    let mut left_darkened = 0u32;
    let mut right_darkened = 0u32;
    for y in 0..dims.height {
        for x in 0..dims.width {
            let idx = ((y * dims.width + x) * 4) as usize;
            let a = &shadowed.rgba[idx..idx + 4];
            let b = &unshadowed.rgba[idx..idx + 4];
            let la = 0.2126 * f64::from(a[0]) + 0.7152 * f64::from(a[1]) + 0.0722 * f64::from(a[2]);
            let lb = 0.2126 * f64::from(b[0]) + 0.7152 * f64::from(b[1]) + 0.0722 * f64::from(b[2]);
            if lb - la > 12.0 {
                if x < dims.width / 2 {
                    left_darkened += 1;
                } else {
                    right_darkened += 1;
                }
            }
        }
    }
    assert!(
        left_darkened >= 40 && right_darkened >= 40,
        "expected both Space3D layers to keep independent shadows, got left={left_darkened}, right={right_darkened}"
    );
}

#[test]
fn keyframed_shadows_false_stays_on_before_keyframe_and_turns_off_at_keyframe() {
    let Some(mut renderer) = new_renderer() else {
        return;
    };
    let dims = SceneDimensions {
        width: 160,
        height: 120,
    };
    let timeline = build_checked(
        r#"
config { canvas_size:(160,120) }
#0s
stage: Space3D, at:(80,62), view:ortho(azimuth: 35deg, pitch: 32deg), light_dir:(0.35,0.2,1.0) {
  floor: Box3D, size:(110,110,6), xyz:(0,0,-14), color:hex_color("d8dde6")
  ball: Sphere, radius:14, xyz:(8,4,14), color:hex_color("d26656")
}
#1s
stage.shadows = false [0s]
"#,
    );
    let at_half = render(&mut renderer, &timeline, 0.5, dims);
    let at_one = render(&mut renderer, &timeline, 1.0, dims);
    let (darkened, _) = shadow_pixel_counts(&at_half.rgba, &at_one.rgba);
    assert!(
        darkened >= 80,
        "expected shadows to remain ON at 0.5s and turn OFF at 1.0s, got {darkened} darkened pixels"
    );
}

#[test]
fn lighting_presets_produce_distinct_renders_from_default() {
    let Some(mut renderer) = new_renderer() else {
        return;
    };
    let dims = SceneDimensions {
        width: 160,
        height: 120,
    };
    let render_preset = |renderer: &mut _, preset: &str| {
        let tl = build_checked(&format!(
            r#"
config {{ canvas_size:(160,120) }}
#0s
stage: Space3D, at:(80,62), view:ortho(azimuth: 35deg, pitch: 32deg), light_dir:(0.35,0.2,1.0), lighting:{preset} {{
  floor: Box3D, size:(110,110,6), xyz:(0,0,-14), color:hex_color("d8dde6")
  ball: Sphere, radius:16, xyz:(6,2,12), color:hex_color("5a8ee8"), metallic:0.4, roughness:0.35, rim:0.6
}}
"#
        ));
        render(renderer, &tl, 0.0, dims)
    };
    let diff_pixels = |a: &[u8], b: &[u8]| -> usize {
        a.as_chunks::<4>()
            .0
            .iter()
            .zip(b.as_chunks::<4>().0)
            .filter(|(pa, pb)| {
                (i32::from(pa[0]) - i32::from(pb[0])).abs() > 2
                    || (i32::from(pa[1]) - i32::from(pb[1])).abs() > 2
                    || (i32::from(pa[2]) - i32::from(pb[2])).abs() > 2
            })
            .count()
    };

    let default_frame = render_preset(&mut renderer, "default");
    for preset in ["studio_pbr", "cyber_rim", "matte_draft"] {
        let frame = render_preset(&mut renderer, preset);
        let changed = diff_pixels(&default_frame.rgba, &frame.rgba);
        assert!(
            changed >= 50,
            "expected lighting preset '{preset}' to differ visibly from 'default', got {changed} changed pixels"
        );
    }
}

#[test]
fn sectioned_box3d_clips_its_cast_shadow() {
    let Some(mut renderer) = new_renderer() else {
        return;
    };
    let dims = SceneDimensions {
        width: 160,
        height: 120,
    };
    let full_box = build_checked(
        r#"
config { canvas_size:(160,120) }
#0s
stage: Space3D, at:(80,62), view:ortho(azimuth: 35deg, pitch: 32deg), light_dir:(0.35,0.2,1.0) {
  floor: Box3D, size:(110,110,6), xyz:(0,0,-14), color:hex_color("d8dde6")
  pillar: Box3D, size:(28,28,32), xyz:(0,0,6), color:hex_color("d26656")
}
"#,
    );
    let sectioned_box = build_checked(
        r#"
config { canvas_size:(160,120) }
#0s
stage: Space3D, at:(80,62), view:ortho(azimuth: 35deg, pitch: 32deg), light_dir:(0.35,0.2,1.0) {
  floor: Box3D, size:(110,110,6), xyz:(0,0,-14), color:hex_color("d8dde6")
  cut: Group, section_normal:(1,0,0), section_offset:0 {
    pillar: Box3D, size:(28,28,32), xyz:(0,0,6), color:hex_color("d26656")
  }
}
"#,
    );
    let full = render(&mut renderer, &full_box, 0.0, dims);
    let clipped = render(&mut renderer, &sectioned_box, 0.0, dims);
    let (_, brightened) = shadow_pixel_counts(&full.rgba, &clipped.rgba);
    assert!(
        brightened >= 20,
        "expected sectioned Box3D to clip its cast shadow and brighten floor pixels, got {brightened}"
    );
}
