use super::helpers::*;
use crate::timeline::SceneDimensions;

fn build_errors(body: &str) -> Vec<String> {
    let (ast, errors) = animatix_syntax::parser::parse_source(body);
    assert!(errors.is_empty(), "parse errors: {errors:?}");
    let report = Timeline::build_with_diagnostics(&ast.unwrap(), &Default::default());
    report
        .diagnostics
        .into_iter()
        .filter(|d| d.is_error())
        .map(|d| d.message)
        .collect()
}

fn sample_sized(tl: &Timeline, t: f64, width: u32, height: u32) -> Scene {
    tl.evaluate_with_debug(
        t,
        SceneDimensions { width, height },
        DebugRenderOptions {
            compute_hit_regions: true,
            ..Default::default()
        },
        &mut None,
    )
}

#[test]
fn derived_space_shares_world_with_independent_camera() {
    let tl = timeline(
        r#"#0s
        world: Space3D, at:(32, 32), size:(64, 64), view:"top" {
            block: Box3D, size:(36, 36, 16), xyz:(0, 0, -10), color:hex_color("ef1100"), shade:"flat"
            ball: Sphere, radius:14, xyz:(0, 0, 14), color:hex_color("1122ff"), shade:"flat"
        }
        cam_bottom: Space3D, source: world, at:(96, 32), size:(64, 64), view:"bottom"
        "#,
    );
    let scene = sample_sized(&tl, 0.0, 128, 64);
    // Top view on the left sees the blue sphere (+Z) in front of the red box (-Z).
    let left = color(&scene, 32, 32);
    assert!(left[2] > 180 && left[0] < 60, "expected blue on left viewport, got {left:?}");
    // Bottom view on the right sees the red box (-Z) in front of the blue sphere (+Z).
    let right = color(&scene, 96, 32);
    assert!(right[0] > 180 && right[2] < 60, "expected red on right viewport, got {right:?}");
}

#[test]
fn derived_space_supports_subtree_source_and_hide() {
    let tl = timeline(
        r#"#0s
        world: Space3D, at:(32, 32), size:(64, 64), view:"top" {
            rig: Group3D {
                occluder: Box3D, size:(44, 44, 8), xyz:(0, 0, 26), color:hex_color("00cc22"), shade:"flat"
            }
            subject: Group3D {
                block: Box3D, size:(36, 36, 12), xyz:(0, 0, -4), color:hex_color("ef1100"), shade:"flat"
                hidden_ball: Sphere, radius:14, xyz:(0, 0, 14), color:hex_color("1122ff"), shade:"flat"
            }
        }
        cam: Space3D, source: world.subject, hide: {world.subject.hidden_ball}, at:(96, 32), size:(64, 64), view:"top"
        "#,
    );
    let scene = sample_sized(&tl, 0.0, 128, 64);
    // Original world sees the green rig occluder on top.
    let left = color(&scene, 32, 32);
    assert!(left[1] > 150 && left[0] < 60, "expected green occluder on left, got {left:?}");
    // Derived viewport scopes to `world.subject` (skipping `rig`) and hides `hidden_ball`, leaving the red block.
    let right = color(&scene, 96, 32);
    assert!(right[0] > 180 && right[2] < 60, "expected red block on right, got {right:?}");
}

#[test]
fn headless_source_space_with_visible_false_still_drives_derived_camera() {
    let tl = timeline(
        r#"#0s
        world: Space3D, visible: false, at:(32, 32), size:(64, 64), view:"top" {
            block: Box3D, size:(36, 36, 16), color:hex_color("ef1100"), shade:"flat"
        }
        cam: Space3D, source: world, at:(96, 32), size:(64, 64), view:"top"
        "#,
    );
    let scene = sample_sized(&tl, 0.0, 128, 64);
    // Hidden source Space3D must neither paint nor register hit regions.
    let left = color(&scene, 32, 32);
    assert_eq!(left[3], 0, "expected transparent pixel for visible:false space, got {left:?}");
    assert_eq!(hit(&tl, 32, 32), None, "visible:false space must not hit-test");
    // Derived Space3D still renders the shared world cleanly.
    let right = color(&scene, 96, 32);
    assert!(
        right[0] > 180 && right[3] == 255,
        "expected red block on derived cam, got {right:?}"
    );
}

#[test]
fn derived_space_rejects_invalid_configurations() {
    // 1. Self-reference
    let errs = build_errors(
        r#"#0s
        a: Space3D, source: a, at:(32, 32), size:(64, 64)
        "#,
    );
    assert!(
        errs.iter().any(|m| m.contains("cannot reference itself")),
        "expected self-ref error, got {errs:?}"
    );

    // 2. Chained derived Space3D
    let errs = build_errors(
        r#"#0s
        a: Space3D, at:(32, 32), size:(64, 64) {
            b: Box3D, size:(10, 10, 10)
        }
        cam1: Space3D, source: a, at:(32, 32), size:(64, 64)
        cam2: Space3D, source: cam1, at:(32, 32), size:(64, 64)
        "#,
    );
    assert!(
        errs.iter().any(|m| m.contains("cannot chain")),
        "expected chaining error, got {errs:?}"
    );

    // 3. Children inside derived Space3D
    let errs = build_errors(
        r#"#0s
        a: Space3D, at:(32, 32), size:(64, 64) {
            b: Box3D, size:(10, 10, 10)
        }
        cam: Space3D, source: a, at:(32, 32), size:(64, 64) {
            extra: Box3D, size:(5, 5, 5)
        }
        "#,
    );
    assert!(
        errs.iter().any(|m| m.contains("cannot declare 3D child")),
        "expected children error, got {errs:?}"
    );

    // 4. `hide` without `source`
    let errs = build_errors(
        r#"#0s
        a: Space3D, at:(32, 32), size:(64, 64) {
            b: Box3D, size:(10, 10, 10)
        }
        cam: Space3D, hide: {a.b}, at:(32, 32), size:(64, 64)
        "#,
    );
    assert!(
        errs.iter().any(|m| m.contains("requires source")),
        "expected hide-without-source error, got {errs:?}"
    );

    // 5. `hide` target outside `source` subtree
    let errs = build_errors(
        r#"#0s
        a: Space3D, at:(32, 32), size:(64, 64) {
            g1: Group3D { b1: Box3D, size:(10, 10, 10) }
            g2: Group3D { b2: Box3D, size:(10, 10, 10) }
        }
        cam: Space3D, source: a.g1, hide: {a.g2.b2}, at:(32, 32), size:(64, 64)
        "#,
    );
    assert!(
        errs.iter().any(|m| m.contains("must be a descendant")),
        "expected hide-outside-source error, got {errs:?}"
    );

    // 6. `source` pointing to 2D actor or PointLight
    let errs = build_errors(
        r#"#0s
        r: Rect, size:(20, 20)
        cam: Space3D, source: r, at:(32, 32), size:(64, 64)
        "#,
    );
    assert!(
        errs.iter().any(|m| m.contains("must be a Space3D or 3D actor")),
        "expected non-3D source error, got {errs:?}"
    );

    // 7. Reassigning `source` or `hide` after declaration
    let errs = build_errors(
        r#"#0s
        a: Space3D, at:(32, 32), size:(64, 64) {
            b: Box3D, size:(10, 10, 10)
        }
        cam: Space3D, source: a, at:(32, 32), size:(64, 64)
        #1s
        cam.source = a
        "#,
    );
    assert!(
        errs.iter()
            .any(|m| m.contains("fixed at declaration") || m.contains("BuildTimeOnly")),
        "expected fixed-at-declaration error, got {errs:?}"
    );
}

#[test]
fn derived_space_does_not_overwrite_owner_child_precise_bounds() {
    let tl = timeline(
        r#"#0s
        world: Space3D, at:(32, 32), size:(64, 64), view:"top" {
            card: Plane, size:(24, 24), xyz:(0, 0, 0) {
                r: Rect, size:(24, 24), fill:hex_color("ff2200")
            }
        }
        cam: Space3D, source: world, at:(96, 32), size:(64, 64), view:"top"
        "#,
    );
    let _scene = sample_sized(&tl, 0.0, 128, 64);
    let world_bounds = tl.precise_bounds_for("world").expect("world precise_bounds");
    let cam_bounds = tl.precise_bounds_for("cam").expect("cam precise_bounds");
    let card_bounds = tl.precise_bounds_for("card").expect("owner child precise_bounds");

    assert!(
        world_bounds.center().x < 64.0,
        "expected world bounds on left half, got {world_bounds:?}"
    );
    assert!(
        cam_bounds.center().x > 64.0,
        "expected derived cam bounds on right half, got {cam_bounds:?}"
    );
    assert!(
        card_bounds.center().x < 64.0,
        "derived cam must not overwrite owner child precise_bounds: got {card_bounds:?}"
    );
}

#[test]
fn derived_space_inherits_host_point_lights_and_respects_hide() {
    use crate::scene::Draw;
    let tl = timeline(
        r#"#0s
        world: Space3D, at:(32, 32), size:(64, 64), view:"top", lighting: none {
            lamp: PointLight, xyz:(0, 0, 28), color:hex_color("ff2200"), radius:80, intensity:4.0
            subject: Group3D {
                block: Box3D, size:(36, 36, 12), xyz:(0, 0, 0), color:hex_color("ffffff")
            }
        }
        cam_sub: Space3D, source: world.subject, at:(96, 32), size:(64, 64), view:"top", lighting: none
        cam_dark: Space3D, source: world, hide: {world.lamp}, at:(160, 32), size:(64, 64), view:"top", lighting: none
        "#,
    );
    let scene = tl.evaluate_with_debug(
        0.0,
        SceneDimensions {
            width: 192,
            height: 64,
        },
        DebugRenderOptions {
            spatial_depth: crate::timeline::SpatialDepthMode::Gpu,
            ..Default::default()
        },
        &mut None,
    );
    let spatial_layers: Vec<_> = scene
        .draws()
        .iter()
        .filter_map(|d| match d {
            Draw::Spatial { layer, .. } => Some(layer),
            _ => None,
        })
        .collect();
    assert_eq!(spatial_layers.len(), 3, "expected 3 SpatialLayer draws");

    let active_lights = |layer: &crate::scene::SpatialLayer| {
        layer
            .point_lights
            .iter()
            .filter(|l| l.intensity > 0.0 && l.radius > 0.0)
            .count()
    };
    assert_eq!(active_lights(spatial_layers[0]), 1, "host world should collect world.lamp");
    assert_eq!(
        active_lights(spatial_layers[1]),
        1,
        "derived subtree Space3D should inherit host-world PointLight by default"
    );
    assert_eq!(
        active_lights(spatial_layers[2]),
        0,
        "derived Space3D hiding world.lamp should suppress its illumination"
    );
}
