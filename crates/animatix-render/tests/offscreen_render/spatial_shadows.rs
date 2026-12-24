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
stage: Space3D, at:(80,62), view:ortho(azimuth_deg:35,pitch_deg:32), light_dir:(0.35,0.2,1.0) {
  floor: Box3D, size:(110,110,6), xyz:(0,0,-14), color:hex_color("d8dde6")
  ball: Sphere, radius:14, xyz:(8,4,14), color:hex_color("d26656")
}
"#,
    );
    let without_shadows = build_checked(
        r#"
config { canvas_size:(160,120) }
#0s
stage: Space3D, at:(80,62), view:ortho(azimuth_deg:35,pitch_deg:32), light_dir:(0.35,0.2,1.0), shadows:false {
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
stage: Space3D, at:(80,62), view:ortho(azimuth_deg:32,pitch_deg:30), light_dir:(0.4,0.15,1.0) {
  floor: Box3D, size:(110,110,6), xyz:(0,0,-16), color:hex_color("d8dde6")
  post: Cylinder, radius:10, height:36, xyz:(10,4,4), color:hex_color("45c5bb")
}
"#,
    );
    let without_shadows = build_checked(
        r#"
config { canvas_size:(160,120) }
#0s
stage: Space3D, at:(80,62), view:ortho(azimuth_deg:32,pitch_deg:30), light_dir:(0.4,0.15,1.0), shadows:false {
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
