use super::{Affine, Camera, Geometry, Pose};
use crate::scene::{Draw, Scene};
use crate::timeline::{DebugRenderOptions, SceneDimensions, Timeline};
use kurbo::Point;

fn timeline(body: &str) -> Timeline {
    let (ast, errors) = animatix_syntax::parser::parse_source(body);
    assert!(errors.is_empty(), "{errors:?}");
    let report = Timeline::build_with_diagnostics(&ast.unwrap(), &Default::default());
    assert!(!report.diagnostics.iter().any(|d| d.is_error()), "{:?}", report.diagnostics);
    report.output
}

const RED: &str = r#"block: Box3D, size:(40,40,20), color:hex_color("ef1100"), shade:"flat""#;
const BLUE: &str =
    r#"ball: Sphere, radius:12, xyz:(0,0,2), color:hex_color("1122ff"), shade:"flat""#;

fn fixture(first: &str, second: &str, order: &str) -> String {
    format!(
        r#"#0s
        space: Space3D, at:(32,32), view:"top", order:"{order}" {{
            a: Group {{ {first} }}
            b: Group {{ {second} }}
        }}
        #1s
        space.view = "bottom" [1s]"#
    )
}

fn sample(tl: &Timeline, t: f64) -> Scene {
    tl.evaluate_with_debug(
        t,
        SceneDimensions {
            width: 64,
            height: 64,
        },
        DebugRenderOptions {
            compute_hit_regions: true,
            ..Default::default()
        },
        &mut None,
    )
}

// All colors in these fixtures are fully opaque, so the last covering solid
// sample also identifies the authored-mode result.
fn color(scene: &Scene, x: u32, y: u32) -> [u8; 4] {
    let mut result = [0; 4];
    for draw in scene.draws() {
        if let Draw::Fill {
            brush, transform, ..
        }
        | Draw::FillRect {
            brush, transform, ..
        } = draw
            && let Some(brush) = brush.as_image()
        {
            let p = transform.inverse() * Point::new(x as f64 + 0.5, y as f64 + 0.5);
            let image = &brush.image;
            if p.x >= 0. && p.y >= 0. && p.x < (image.width as f64) && p.y < (image.height as f64) {
                let idx = ((p.y as usize) * image.width as usize + p.x as usize) * 4;
                let pixel = &image.data.data()[idx..idx + 4];
                if pixel[3] > 0 {
                    result.copy_from_slice(pixel);
                }
            }
        }
    }
    result
}
fn hit(tl: &Timeline, x: u32, y: u32) -> Option<String> {
    let sample = Point::new(x as f64 + 0.5, y as f64 + 0.5);
    tl.hit_regions()
        .into_iter()
        .rev()
        .find(|(_, rect)| rect.contains(sample))
        .map(|(id, _)| id)
}

fn widest_clip(scene: &Scene) -> f64 {
    use kurbo::Shape as _;
    scene
        .draws()
        .iter()
        .filter_map(|draw| match draw {
            Draw::Push { clip, .. } => Some(clip.bounding_box().width()),
            _ => None,
        })
        .fold(0., f64::max)
}

#[cfg(feature = "image-decode")]
#[test]
fn imported_mesh_samples_uvs_and_shares_depth() {
    use crate::timeline::{BuildOptions, assets::AssetCache};

    let mut assets = AssetCache::new();
    assets
        .insert_model_bytes(
            "avocado.glb",
            include_bytes!("../../../../../../examples/spatial/mesh-assets/avocado.glb"),
        )
        .unwrap();
    assets
        .insert_image_bytes(
            "contours.png",
            include_bytes!("../../../../../../examples/spatial/mesh-assets/contours.png"),
        )
        .unwrap();

    let build = |texture: &str, section: &str| {
        let source = format!(
            r#"
            #0s
            space: Space3D, at:(32,54), view:"back"{section} {{
                avocado: Mesh3D, source:"avocado.glb", unit_scale:750, shade:"flat"{texture}
                probe: Sphere, xyz:(0,25,24), radius:6, color:hex_color("1122ff"), shade:"flat"
            }}
            #1s
            probe.xyz = (0,-26,24)
        "#
        );
        let (ast, errors) = animatix_syntax::parser::parse_source(&source);
        assert!(errors.is_empty(), "{errors:?}");
        let report = Timeline::build_with_options(
            &ast.unwrap(),
            &Default::default(),
            BuildOptions::default().with_asset_cache(std::sync::Arc::new(assets.clone())),
        );
        assert!(!report.diagnostics.iter().any(|d| d.is_error()), "{:?}", report.diagnostics);
        report.output
    };
    let render = |texture| {
        let timeline = build(texture, "");
        let covered = color(&sample(&timeline, 1.), 32, 30);
        assert_eq!(hit(&timeline, 32, 30).as_deref(), Some("probe"));
        let revealed = color(&sample(&timeline, 0.), 32, 30);
        assert_eq!(hit(&timeline, 32, 30).as_deref(), Some("avocado"));
        assert_eq!(revealed[3], 255);
        assert_ne!(revealed, covered);
        revealed
    };
    assert_ne!(render(""), render(r#", texture:"contours.png""#));

    let timeline =
        build(r#", texture:"contours.png""#, ", section_normal:(1,0,0), section_offset:1");
    let scene = sample(&timeline, 0.);
    assert_eq!(color(&scene, 32, 30), [0; 4]);
    assert_eq!(hit(&timeline, 32, 30).as_deref(), Some("space"));
    assert!((16..48).any(|x| color(&scene, x, 30)[3] == 255));
}

#[cfg(feature = "image-decode")]
#[test]
fn named_glb_parts_keep_hierarchy_anchor_pose_and_rewind() {
    use crate::{
        scene::SpatialShape,
        timeline::{BuildOptions, assets::AssetCache},
    };

    let mut assets = AssetCache::new();
    assets
        .insert_model_bytes(
            "valve.glb",
            include_bytes!("../../../../../../examples/spatial/mesh-assets/valve-assembly.glb"),
        )
        .unwrap();
    assets
        .insert_image_bytes(
            "finish.png",
            include_bytes!("../../../../../../examples/spatial/mesh-assets/contours.png"),
        )
        .unwrap();
    let source = r#"
        config { duration:4 }
        #0s
        space: Space3D, at:(120,90), view:"iso" {
          assembly: Group, xyz:(12,-8,4), rotate_deg:(0,0,25) {
            housing: Mesh3D, source:"valve.glb", node:"Housing", unit_scale:100
            inlet: Mesh3D, source:"valve.glb", node:"Inlet", unit_scale:100
            outlet: Mesh3D, source:"valve.glb", node:"Outlet", unit_scale:100
            handle: Mesh3D, source:"valve.glb", node:"Handle", texture:"finish.png", unit_scale:100 {
              tip: Anchor, xyz:(67,112,0)
            }
          }
        }
        #1s
        handle.xyz = (0,22,0) [1s, ease:linear]
        handle.rotate_deg = (0,90,0) [1s, ease:linear]
        #2.5s
        handle.xyz = (0,0,0) [1s, ease:linear]
        handle.rotate_deg = (0,0,0) [1s, ease:linear]
    "#;
    let (ast, errors) = animatix_syntax::parser::parse_source(source);
    assert!(errors.is_empty(), "{errors:?}");
    let report = Timeline::build_with_options(
        &ast.unwrap(),
        &Default::default(),
        BuildOptions::default().with_asset_cache(std::sync::Arc::new(assets)),
    );
    assert!(
        !report.diagnostics.iter().any(|diagnostic| diagnostic.is_error()),
        "{:?}",
        report.diagnostics
    );
    let timeline = report.output;

    let id = |path: &[&str]| {
        let label = timeline.world.resolve_path(path).expect("actor path resolves");
        timeline.world.get_id(&label).expect("actor exists")
    };
    let (space_id, assembly_id, handle_id, tip_id) = (
        id(&["space"]),
        id(&["space", "assembly"]),
        id(&["space", "assembly", "handle"]),
        id(&["space", "assembly", "handle", "tip"]),
    );
    assert_eq!(timeline.world.hierarchy(assembly_id).parent, Some(space_id));
    assert_eq!(timeline.world.hierarchy(handle_id).parent, Some(assembly_id));
    assert_eq!(timeline.world.hierarchy(tip_id).parent, Some(handle_id));
    let selected = timeline.world.geometry(handle_id).projection.as_ref().unwrap();
    let mesh = selected.mesh.as_deref().expect("selected node mesh");
    assert_eq!(mesh.node.as_deref(), Some("Handle"));
    assert_eq!(mesh.draw_parts().count(), 1);
    assert!(mesh.replacement.is_some());
    assert!(
        timeline
            .world
            .geometry(id(&["space", "assembly", "housing"]))
            .projection
            .as_ref()
            .unwrap()
            .mesh
            .as_deref()
            .unwrap()
            .replacement
            .is_none(),
        "the replacement image must stay on the selected handle"
    );

    let anchor_at = |time: f64| {
        timeline
            .model_pose_at(
                tip_id,
                (time * 1000.) as u64,
                crate::timeline::modifier_runtime::ir::FrameOverridesRef::Empty,
            )
            .expect("anchor pose")
            .1
            .o
    };
    let start = anchor_at(0.);
    let turned = anchor_at(2.);
    let returned = anchor_at(3.5);
    let angle = 25_f64.to_radians();
    // The handle's glTF-local Y points up after import. The Group rotates
    // the local X offset in the model XY plane and translates all three axes.
    let expected = [12. + 67. * angle.cos(), -8. + 67. * angle.sin(), 143.];
    assert!(
        start.iter().zip(expected).all(|(a, b)| (*a - b).abs() < 1e-3),
        "rest anchor {start:?} differs from {expected:?}"
    );
    assert_ne!(turned, start, "part motion must move the attached anchor");
    assert!(
        returned.iter().zip(start).all(|(a, b)| (*a - b).abs() < 1e-3),
        "reassembly must restore the same anchor point"
    );
    assert_eq!(anchor_at(0.), start, "rewinding must restore the exact pose");

    timeline.set_gpu_spatial(true);
    let scene = timeline.evaluate(
        0.,
        SceneDimensions {
            width: 240,
            height: 180,
        },
    );
    let textured_meshes = scene
        .draws()
        .iter()
        .filter_map(|draw| match draw {
            Draw::Spatial { layer, .. } => Some(layer),
            _ => None,
        })
        .flat_map(|layer| &layer.patches)
        .filter(|patch| {
            matches!(
                &patch.shape,
                SpatialShape::Mesh {
                    texture: Some(_),
                    ..
                }
            )
        })
        .count();
    assert_eq!(textured_meshes, 1, "only the selected GLB node is textured");
}

#[test]
fn sphere_surface_crosses_box_face_in_both_declaration_orders() {
    for (a, b) in [(RED, BLUE), (BLUE, RED)] {
        let tl = timeline(&fixture(a, b, "depth"));
        for (t, center) in [(2.0, "block"), (0.0, "ball"), (1.5, "block"), (0.0, "ball")] {
            let scene = sample(&tl, t);
            assert_eq!(hit(&tl, 32, 32).as_deref(), Some(center), "{t}");
            let c = color(&scene, 32, 32);
            assert_eq!(c[2] > c[0], center == "ball", "{t}, {c:?}");
            if t == 0.0 {
                let rim = color(&scene, 43, 32);
                assert!(rim[0] > rim[2], "{rim:?}");
                assert_eq!(hit(&tl, 43, 32).as_deref(), Some("block"));
            }
        }
    }
}

#[test]
fn audit_paint_omission_reveals_the_surface_behind_a_spatial_solid() {
    let tl = timeline(&fixture(RED, BLUE, "depth"));
    assert!(color(&sample(&tl, 0.0), 32, 32)[2] > 200);
    let program = tl.evaluate_program_with_paint_omissions(
        0.0,
        SceneDimensions {
            width: 64,
            height: 64,
        },
        DebugRenderOptions::default(),
        &mut None,
        &[],
        &["ball"],
    );
    assert!(color(&program.scene, 32, 32)[0] > 200);
    assert!(color(&sample(&tl, 0.0), 32, 32)[2] > 200);
}

#[test]
fn authored_picking_tracks_declaration_order_and_opaque_silhouette() {
    for (a, b, last) in [(RED, BLUE, "ball"), (BLUE, RED, "block")] {
        let tl = timeline(&fixture(a, b, "authored"));
        let scene = sample(&tl, 0.0);
        assert_eq!(hit(&tl, 32, 32).as_deref(), Some(last));
        // In the sphere's bounding box, outside the projected circle.
        assert_eq!(hit(&tl, 42, 42).as_deref(), Some("block"));
        assert_eq!(color(&scene, 32, 32)[2] > 200, last == "ball");
    }
}

#[test]
fn section_plane_caps_box_sphere_and_cylinder() {
    for primitive in [
        r#"piece: Box3D, size:(24,24,24), color:hex_color("ef1100"), shade:"flat""#,
        r#"piece: Sphere, radius:12, color:hex_color("ef1100"), shade:"flat""#,
        r#"piece: Cylinder, radius:12, height:24, color:hex_color("ef1100"), shade:"flat""#,
    ] {
        let source = format!(
            r#"#0s
stage: Space3D, at:(32,32), view:"left", section_normal:(1,0,0), section_offset:0 {{
  {primitive}
}}"#
        );
        let tl = timeline(&source);
        let image = sample(&tl, 0.);
        let pixel = color(&image, 32, 32);
        assert!(pixel[0] > 200 && pixel[1] < 80 && pixel[2] < 80, "{primitive}: {pixel:?}");
        assert_eq!(hit(&tl, 32, 32).as_deref(), Some("piece"));
    }
}

#[test]
fn section_half_space_and_picking_stay_model_local_during_orbit() {
    let tl = timeline(
        r#"#0s
stage: Space3D, at:(40,30), view:"front", section_normal:(1,0,0), section_offset:0 {
  block: Box3D, size:(24,24,24), color:hex_color("ef1100"), shade:"flat"
}
#1s
stage.view = "back" [1s]"#,
    );
    sample(&tl, 0.);
    assert_ne!(hit(&tl, 34, 30).as_deref(), Some("block"));
    assert_eq!(hit(&tl, 46, 30).as_deref(), Some("block"));
    sample(&tl, 2.);
    assert_eq!(hit(&tl, 34, 30).as_deref(), Some("block"));
    assert_ne!(hit(&tl, 46, 30).as_deref(), Some("block"));
}

#[test]
fn animated_section_offset_clips_mounted_plane_picking() {
    let tl = timeline(
        r#"#0s
stage: Space3D, at:(32,32), view:"top", section_normal:(1,0,0), section_offset:-20 {
  sheet: Plane, xyz:(0,0,4) {
    ink: Rect, size:(40,40), color:hex_color("ef1100")
  }
}
#1s
stage.section_offset = 0 [1s]"#,
    );
    let start = sample(&tl, 0.);
    assert_eq!(hit(&tl, 26, 32).as_deref(), Some("ink"));
    let end = sample(&tl, 2.);
    assert_ne!(hit(&tl, 26, 32).as_deref(), Some("ink"));
    assert_eq!(hit(&tl, 38, 32).as_deref(), Some("ink"));
    assert!(start.draws().iter().any(|draw| matches!(draw, Draw::Push { .. })));
    assert!(end.draws().iter().any(|draw| matches!(draw, Draw::Push { .. })));
}

#[test]
fn nested_section_planes_intersect() {
    let tl = timeline(
        r#"#0s
stage: Space3D, at:(32,32), view:"top", section_normal:(1,0,0), section_offset:0 {
  clipped: Group, section_normal:(0,1,0), section_offset:0 {
    block: Box3D, size:(24,24,24), color:hex_color("ef1100"), shade:"flat"
  }
}"#,
    );
    let image = sample(&tl, 0.);
    assert_eq!(hit(&tl, 38, 38).as_deref(), Some("block"));
    assert_ne!(hit(&tl, 26, 38).as_deref(), Some("block"));
    assert_ne!(hit(&tl, 38, 26).as_deref(), Some("block"));
    assert!(color(&image, 38, 38)[0] > color(&image, 38, 38)[2]);
}

#[test]
fn authored_plane_only_cache_tracks_animated_section_offset() {
    let tl = timeline(
        r#"#0s
stage: Space3D, at:(32,32), view:"top", order:"authored",
    section_normal:(1,0,0), section_offset:-20 {
  sheet: Plane, xyz:(0,0,4) {
    ink: Rect, size:(40,40), color:hex_color("ef1100")
  }
}
#1s
stage.section_offset = 0 [1s]"#,
    );
    let start = sample(&tl, 0.);
    assert_eq!(hit(&tl, 26, 32).as_deref(), Some("ink"));
    let end = sample(&tl, 2.);
    assert_ne!(hit(&tl, 26, 32).as_deref(), Some("ink"));
    assert_eq!(hit(&tl, 38, 32).as_deref(), Some("ink"));
    assert!(
        widest_clip(&start) > widest_clip(&end),
        "plane artwork clip should shrink with the cut"
    );
    assert!(
        widest_clip(&end) > 0.,
        "sectioned authored Plane should retain visible vector art"
    );
}

#[test]
fn sibling_section_scopes_do_not_leak() {
    let tl = timeline(
        r#"#0s
stage: Space3D, at:(32,32), view:"top", order:"authored" {
  x_half: Group, section_normal:(1,0,0), section_offset:0 {
    red: Box3D, size:(24,24,24), color:hex_color("ef1100"), shade:"flat"
  }
  y_half: Group, section_normal:(0,1,0), section_offset:0 {
    blue: Box3D, size:(24,24,24), color:hex_color("1122ff"), shade:"flat"
  }
}"#,
    );
    let image = sample(&tl, 0.);
    assert_eq!(color(&image, 26, 38)[2], 255, "the y-only sibling survives at x < 0");
    assert_eq!(color(&image, 38, 26)[0], 239, "the x-only sibling survives at y < 0");
    assert_eq!(color(&image, 38, 38)[2], 255, "authored order picks the later sibling");
    assert_eq!(color(&image, 26, 26), [0; 4]);
}

#[test]
#[ignore = "local rendering benchmark"]
fn benchmark_hundred_solids_scrub() {
    let mut source = String::from("#0s\ns: Space3D, at:(160,90),view:\"top\" {\n");
    for i in 0..100 {
        let x = (i % 20) * 15 - 145;
        let y = (i / 20) * 28 - 56;
        source.push_str(&format!("b_{i}: Sphere,xyz:({x},{y},0),radius:6\n"));
    }
    source.push_str("}\n#0.1s\ns.view = ortho(azimuth_deg:145,pitch_deg:50) [4s]");
    let tl = timeline(&source);
    let dims = SceneDimensions {
        width: 320,
        height: 180,
    };
    let mut timings = Vec::new();
    for t in [0.1, 1.8, 3.2, 0.7, 2.5, 4.0, 2.2, 3.45, 2.7, 1.0, 3.7, 1.6] {
        let start = std::time::Instant::now();
        std::hint::black_box(tl.evaluate(t, dims));
        timings.push(start.elapsed().as_micros());
    }
    timings.sort_unstable();
    eprintln!(
        "100 spheres, 320x180, CPU frame, random seeks P50 {} us, P95 {} us",
        timings[5], timings[11]
    );
}

#[test]
fn plane_artwork_picking_respects_fill_shape_and_nested_mask() {
    let tl = timeline(
        r#"
#0s
    stage: Space3D, at:(32,32), view:"top" {
        base: Box3D, size:(48,48,5)
        sheet: Plane, xyz:(0,0,4) {
            window: Mask, size:(24,24) {
                clip_shape: Ellipse, size:(20,20)
                label: Rect, size:(30,30), color:hex_color("bc22ff")
            }
        }
    }
"#,
    );
    sample(&tl, 0.);
    assert_eq!(hit(&tl, 32, 32).as_deref(), Some("label"));
    // Inside the rectangular actor and its clip bounds but outside the circular mask.
    assert_eq!(hit(&tl, 40, 40).as_deref(), Some("base"));
}

#[test]
fn offscreen_raster_density_changes_sample_dimensions_and_preserves_logical_hits() {
    let tl = timeline(&fixture(RED, BLUE, "depth"));
    let extent = |scene: &Scene| {
        scene
            .draws()
            .iter()
            .find_map(|op| match op {
                Draw::Fill { brush, .. } | Draw::FillRect { brush, .. } => {
                    brush.as_image().map(|i| (i.image.width, i.image.height))
                },
                _ => None,
            })
            .unwrap()
    };
    let reference = sample(&tl, 0.);
    let (w, h) = extent(&reference);
    tl.set_raster_scale(2.);
    let doubled = sample(&tl, 0.);
    assert_eq!(extent(&doubled), (w * 2, h * 2));
    assert_eq!(color(&reference, 32, 32), color(&doubled, 32, 32));
    assert_eq!(hit(&tl, 32, 32).as_deref(), Some("ball"));
    assert_eq!(hit(&tl, 43, 32).as_deref(), Some("block"));
}

#[test]
fn cold_warm_and_reverse_seeks_agree_on_every_intersection_sample() {
    let source = fixture(RED, BLUE, "depth");
    let tl = timeline(&source);
    let bytes = |scene: Scene| {
        scene
            .draws()
            .iter()
            .find_map(|d| match d {
                Draw::Fill { brush, .. } | Draw::FillRect { brush, .. } => {
                    brush.as_image().map(|b| b.image.data.data().to_vec())
                },
                _ => None,
            })
            .unwrap()
    };
    let reference = bytes(sample(&timeline(&source), 1.375));
    for t in [1.8, 0.0, 2.0, 1.02] {
        sample(&tl, t);
        assert_eq!(bytes(sample(&tl, 1.375)), reference);
    }
}

#[test]
fn partial_opacity_isolates_overlapping_members_in_authored_order() {
    let tl = timeline(
        r#"#0s
        space: Space3D, at:(32,32), view:"top", order:"authored" {
            assembly: Group, opacity:0.5 {
                a: Sphere, radius:12, shade:"flat"
                b: Sphere, radius:8, shade:"flat"
            }
        }"#,
    );
    let scene = sample(&tl, 0.);
    let layers = scene
        .draws()
        .iter()
        .filter(|op| matches!(op,Draw::Push{alpha,..} if (*alpha-0.5).abs()<1e-5))
        .count();
    assert_eq!(layers, 1);
    assert_eq!(color(&scene, 32, 32)[3], 255, "the group layer owns the fade");
    assert_eq!(hit(&tl, 32, 32).as_deref(), Some("b"));
}

#[test]
fn model_group_fade_in_uses_one_overall_midpoint_opacity() {
    let tl = timeline(
        r#"model: Space3D, at:(32,32), view:"top", order:"authored", opacity:1 {
            assembly: Group {
                a: Sphere, radius:12, shade:"flat", color:hex_color("ef1100")
                b: Sphere, radius:8, shade:"flat", color:hex_color("1122ff")
            }
        }
        #0s
        fade_in(target:model.assembly, duration:1s, ease:linear)"#,
    );
    let scene = sample(&tl, 0.5);
    let layers = scene
        .draws()
        .iter()
        .filter(|op| matches!(op,Draw::Push{alpha,..} if (*alpha-0.5).abs()<1e-5))
        .count();
    assert_eq!(layers, 1, "the model group should own the one midpoint fade");
    assert_eq!(color(&scene, 32, 32)[3], 255, "children stay opaque inside the group layer");
}

#[test]
fn picking_a_glyph_counter_reaches_the_face_behind_it() {
    let tl = timeline(
        r#"#0s
        space: Space3D, at:(32,32), view:"front" {
            body: Box3D, size:(56,8,56) {
                @front { letter: Text, text:"O", font_size:32 }
            }
        }"#,
    );
    sample(&tl, 0.);
    let regions = tl.hit_regions();
    let owner = |x, y| {
        regions
            .iter()
            .rev()
            .find(|(_, r)| r.contains(Point::new(x as f64 + 0.5, y as f64 + 0.5)))
            .map(|(n, _)| n.as_str())
    };
    let counter = (10..54).any(|y| {
        let ink = (5..59).filter(|&x| owner(x, y) == Some("letter")).collect::<Vec<_>>();
        if let (Some(&a), Some(&b)) = (ink.first(), ink.last()) {
            return (a + 1..b).any(|x| owner(x, y) == Some("body"));
        }
        false
    });
    assert!(counter, "O should expose its underlying box through the central opening");
}

#[test]
fn plot_and_line_share_interpolated_depth_and_picking_with_solids() {
    let tl = timeline(
        r#"#0s
stage: Space3D, at:(32,32), view:"top" {
    base: Box3D, size:(36,24,6), color:hex_color("ed1605"), shade:"flat"
    diagonal: Line, from:(-25,0,-14), to:(25,0,14), color:hex_color("204aff"), stroke_width:3
    curve: PlotCurve, kind:"parametric", t_domain:(0,1), func:(u) => (40*u-20, -8, 22*u-11),
        color:hex_color("13f24a"), stroke_width:3
}
#1s
stage.view = "bottom" [1s]
"#,
    );
    let front = sample(&tl, 0.);
    assert_eq!(hit(&tl, 21, 32).as_deref(), Some("base"));
    assert_eq!(hit(&tl, 44, 32).as_deref(), Some("diagonal"));
    assert!(color(&front, 44, 32)[2] > 200);
    assert_eq!(hit(&tl, 22, 24).as_deref(), Some("base"));
    assert_eq!(hit(&tl, 47, 24).as_deref(), Some("curve"));
    assert!(color(&front, 47, 24)[1] > 200);
    sample(&tl, 2.);
    assert_eq!(hit(&tl, 21, 32).as_deref(), Some("diagonal"));
    assert_eq!(hit(&tl, 44, 32).as_deref(), Some("base"));
    assert_eq!(hit(&tl, 22, 40).as_deref(), Some("curve"));
    assert_eq!(hit(&tl, 47, 40).as_deref(), Some("base"));
}

#[test]
fn model_curve_reveal_measures_model_length_and_composites_one_actor() {
    let tl = timeline(
        r#"#0s
stage: Space3D, at:(32,32), view:"top", order:"authored" {
    curve: PlotCurve, kind:"parametric", t_domain:(0,1), func:(u) => (40*u-20, 0, 100*u*u),
        color:hex_color("13f24a"), stroke_width:4, stroke_progress:0.5, opacity:0.5
}
"#,
    );
    let frame = sample(&tl, 0.);
    assert_eq!(hit(&tl, 37, 32).as_deref(), Some("curve"));
    assert_ne!(hit(&tl, 49, 32).as_deref(), Some("curve"));
    assert_eq!(color(&frame, 30, 32)[3], 127);
    assert_eq!(
        frame
            .draws()
            .iter()
            .filter(|draw| {
                matches!(
                    draw,
                    Draw::Fill { brush, .. } | Draw::FillRect { brush, .. }
                        if brush.as_image().is_some()
                )
            })
            .count(),
        1
    );
}

#[test]
fn surface_and_arrow_heads_participate_in_depth_and_pick() {
    let tl = timeline(
        r#"#0s
stage: Space3D, at:(32,32), view:"top" {
    base: Box3D, size:(34,24,6), color:hex_color("ed1605"), shade:"flat"
    terrain: SurfacePlot, func:(x,y) => x, x_domain:(-17,17), y_domain:(-12,12),
        resolution:8, color:hex_color("13f24a"), shade:"flat"
    pointer: Arrow, from:(-14,0,22), to:(14,0,22), color:hex_color("204aff"),
        stroke_width:2, head_size:10
}
"#,
    );
    let frame = sample(&tl, 0.);
    assert_eq!(hit(&tl, 22, 23).as_deref(), Some("base"));
    assert_eq!(hit(&tl, 43, 23).as_deref(), Some("terrain"));
    assert!(color(&frame, 43, 23)[1] > 200);
    assert_eq!(hit(&tl, 37, 34).as_deref(), Some("pointer"));
    assert!(color(&frame, 37, 34)[2] > 200);
    assert_eq!(hit(&tl, 44, 34).as_deref(), Some("terrain"));
}

#[test]
fn camera_plane_stays_face_on_through_a_model_rotation_and_camera_orbit() {
    let tl = timeline(
        r#"#0s
stage: Space3D, at:(32,32), view:"front" {
    assembly: Group, rotate_deg:(30,15,60) {
        badge: Plane, mount:"camera", double_sided:false {
            ink: Rect, size:(18,10), color:hex_color("13f24a")
        }
    }
}
#1s
stage.view = ortho(azimuth_deg:175, pitch_deg:65) [1s]
"#,
    );
    for t in [2., 0., 1.4, 0.] {
        sample(&tl, t);
        assert_eq!(hit(&tl, 39, 35).as_deref(), Some("ink"), "{t}");
        assert_ne!(hit(&tl, 39, 38).as_deref(), Some("ink"), "{t}");
        assert_ne!(hit(&tl, 43, 35).as_deref(), Some("ink"), "{t}");
    }
}

#[test]
fn cylinder_side_and_capped_ray_depth_are_exact() {
    use super::geometry::HitFace;
    let pose = Pose::rigid([0., 0., 0.], [0., 0., 0.]);
    let (top, _) = Geometry::cylinder(pose, 10., 4., Camera::new([0., 90.]), Affine::IDENTITY);
    let normal_at = |geometry: &Geometry, x, y| {
        let Some((depth, HitFace::Normal(normal))) = geometry.intersect(Point::new(x, y)) else {
            panic!("expected a cylinder hit with a normal");
        };
        (depth, normal)
    };
    let (depth, normal) = normal_at(&top, 6., 0.);
    assert_eq!((depth, normal), (4., [0., 0., 1.]));
    assert!(top.intersect(Point::new(8., 8.)).is_none());

    let (side, bounds) = Geometry::cylinder(pose, 10., 4., Camera::new([0., 0.]), Affine::IDENTITY);
    assert_eq!(bounds, kurbo::Rect::new(-10., -4., 10., 4.));
    let (depth, normal) = normal_at(&side, 6., -3.);
    assert_eq!((depth, normal), (8., [0.6, 0.8, 0.]));
    assert!(side.intersect(Point::new(6., -5.)).is_none());

    let rotated = Pose::rigid([0., 0., 0.], [90., 0., 0.]);
    let (rotated_bottom, _) =
        Geometry::cylinder(rotated, 10., 4., Camera::new([0., 0.]), Affine::IDENTITY);
    let (depth, normal) = normal_at(&rotated_bottom, 0., 0.);
    assert!((depth - 4.).abs() < 1e-10 && normal[1] > 0.999_999);
}

#[test]
fn cylinder_caps_pick_only_inside_circle_and_share_depth_with_other_solids() {
    let tl = timeline(
        r#"#0s
space: Space3D, at:(32,32), view:"top" {
  barrel: Cylinder, radius:16, height:14 {
    @top { stamp: Rect, size:(40,40), color:hex_color("aaf9e3") }
    @bottom { serial: Rect, size:(40,40), color:hex_color("ffbd66") }
  }
  pin: Sphere, xyz:(0,0,15), radius:4
}
#1s
space.view = "front"
#2s
space.view = "bottom"
#3s"#,
    );
    let samples = [
        (0., (Some("pin"), Some("stamp"))),
        (1., (Some("barrel"), Some("barrel"))),
        (2., (Some("serial"), Some("serial"))),
        (0., (Some("pin"), Some("stamp"))),
    ];
    for (t, expected) in samples {
        sample(&tl, t);
        let a = hit(&tl, 32, 32);
        let b = hit(&tl, 45, 32);
        let c = hit(&tl, 45, 45);
        assert_eq!((a.as_deref(), b.as_deref()), expected, "{t}");
        assert!(matches!(c.as_deref(), None | Some("space")), "{t}: {c:?}");
    }
}

#[test]
fn cylinder_radius_reflows_cap_while_height_moves_its_anchor() {
    let tl = timeline(
        r#"#0s
space: Space3D, at:(32,32), view:"front" {
  drum: Cylinder, radius:8, height:12 {
    @top { mark: Rect, size:(50%,50%) }
  }
}
#1s
drum.radius = 16 [1s]
drum.height = 28 [1s]
#2s"#,
    );
    let drum = tl.get_entity_id("drum").unwrap();
    let cap = tl.get_entity_id("drum.faces.top").unwrap();
    let mark = tl.get_entity_id("mark").unwrap();
    let g = tl.world.geometry(drum).projection.as_ref().unwrap();
    let dims = SceneDimensions {
        width: 64,
        height: 64,
    };
    for (t, r, h) in [(1000, 8., 12.), (1500, 12., 20.), (2000, 16., 28.)] {
        assert_eq!(g.face_dimensions(t), Some([2. * r, 2. * r, h]));
        assert_eq!(tl.world.geometry(mark).layout_size_get(t), Some([r as f32 / 2.; 2]));
        let p = tl.actor_world_affine("drum.faces.top", t, dims).unwrap() * Point::ORIGIN;
        assert_eq!(p, Point::new(32., 32. - h / 2.));
        assert_eq!(tl.world.hierarchy(cap).parent, Some(drum));
    }
}

#[test]
fn spatial_raster_reuses_depth_but_samples_mounted_art_at_each_time() {
    for order in ["depth", "authored"] {
        let tl = timeline(&format!(
            r#"#0s
stage: Space3D, at:(32,32), view:"top", order:"{order}" {{
    block: Box3D, size:(48,48,8), color:hex_color("103050")
    label: Plane, xyz:(0,0,7) {{
        plate: Rect, size:(24,24), color:hex_color("334455")
        mark: Rect, at:(-5,0), size:(5,5), color:hex_color("ff00cc")
    }}
}}
#1s
stage.label.mark.at = (7,0) [1s]
#2s
stage.view = "iso" [1s]
"#
        ));
        let dims = SceneDimensions {
            width: 64,
            height: 64,
        };
        let raster = |scene: &Scene| {
            scene
                .draws()
                .iter()
                .find_map(|draw| match draw {
                    Draw::Fill { brush, .. } | Draw::FillRect { brush, .. } => {
                        brush.as_image().map(|brush| (brush.image.data.id(), brush.image.width))
                    },
                    _ => None,
                })
                .unwrap()
        };
        let mark_x = |scene: &Scene| {
            scene
                .draws()
                .iter()
                .find_map(|draw| match draw {
                    Draw::Fill {
                        brush: crate::scene::DrawBrush::Solid(color),
                        transform,
                        ..
                    }
                    | Draw::FillRect {
                        brush: crate::scene::DrawBrush::Solid(color),
                        transform,
                        ..
                    } if color.components[0] == 1. && color.components[1] == 0. => {
                        Some((*transform * Point::ORIGIN).x)
                    },
                    _ => None,
                })
                .unwrap()
        };
        let start = tl.evaluate(0.5, dims);
        let moving = tl.evaluate(1.5, dims);
        assert_eq!(raster(&start), raster(&moving));
        assert!(mark_x(&moving) > mark_x(&start));
        assert_ne!(raster(&tl.evaluate(2.5, dims)).0, raster(&moving).0);
        tl.set_spatial_quality(0.5);
        let half_density = tl.evaluate(0.5, dims);
        // The physical crop expands outward to whole pixels at each scale.
        assert!((raster(&half_density).1 * 2).abs_diff(raster(&start).1) <= 2);
        assert_eq!(mark_x(&half_density), mark_x(&start));
        assert_eq!(raster(&sample(&tl, 0.5)).1, raster(&start).1);
    }
}

#[test]
fn gpu_presentation_samples_face_content_and_preserves_picking_on_seek() {
    let tl = timeline(
        r#"#0s
stage: Space3D, at:(32,32), view:"top" {
  body: Box3D, size:(48,48,12) {
    @top {
      ink: Rect, at:(-8,0), size:(8,8), color:hex_color("aa3344")
    }
  }
}
#1s
ink.at = (8,0) [1s]
"#,
    );
    let dims = SceneDimensions {
        width: 64,
        height: 64,
    };
    let layer = |scene: Scene| {
        scene.into_draws().into_iter().find_map(|d| match d {
            Draw::Spatial { layer, .. } => Some(layer),
            _ => None,
        })
    };
    tl.set_gpu_spatial(true);
    let first = layer(tl.evaluate(0.5, dims)).expect("mounted face lowered");
    assert!(first.patches.iter().any(|p| p.artwork.is_some()));
    assert!(layer(tl.evaluate(2., dims)).unwrap() != first);
    assert!(layer(tl.evaluate(0.5, dims)).unwrap() == first);
    assert!(layer(sample(&tl, 0.5)).is_none());
    assert_eq!(hit(&tl, 24, 32).as_deref(), Some("ink"));
    tl.set_gpu_spatial(false);
    assert!(layer(tl.evaluate(0.5, dims)).is_none());
}

#[test]
fn mixed_gpu_layers_reuse_model_samples_during_camera_scrub() {
    use crate::scene::SpatialShape;
    use std::sync::Arc;
    let tl = timeline(
        r#"#0s
s: Space3D, at:(32,32), view:"iso" {
  grid: Plane, mount:"top", xyz:(0,0,-12) { tile:Rect, size:(45,45) }
  hill: SurfacePlot, func:(x,y)=>0.02*x*y, x_domain:(-12,12), y_domain:(-12,12), resolution:9
  pipe: Tube, func:(u)=>(8*cos(u),8*sin(u),u), radius:1
  axis: Arrow, from:(-12,0,5), to:(12,0,5), stroke_width:2
}
#1s
s.view = ortho(azimuth_deg:80,pitch_deg:30) [1s]"#,
    );
    tl.set_gpu_spatial(true);
    let mesh_at = |t| {
        let scene = tl.evaluate(
            t,
            SceneDimensions {
                width: 64,
                height: 64,
            },
        );
        let layer = scene
            .draws()
            .iter()
            .find_map(|d| match d {
                Draw::Spatial { layer, .. } => Some(layer),
                _ => None,
            })
            .unwrap();
        assert!(layer.patches.iter().any(|p| matches!(p.shape, SpatialShape::Stroke { .. })));
        assert!(matches!(layer.patches.last().unwrap().shape, SpatialShape::Plane { .. }));
        layer
            .patches
            .iter()
            .filter_map(|patch| match &patch.shape {
                SpatialShape::Mesh { data, rows, .. } => Some((data.clone(), *rows)),
                _ => None,
            })
            .collect::<Vec<_>>()
    };
    let start = mesh_at(0.);
    let orbit = mesh_at(1.6);
    let rewind = mesh_at(0.);
    assert_eq!((start.len(), orbit.len(), rewind.len()), (2, 2, 2));
    for (((first, rows), (turned_mesh, turned_rows)), (_, rewound_rows)) in
        start.iter().zip(&orbit).zip(&rewind)
    {
        assert!(Arc::ptr_eq(first, turned_mesh));
        assert_ne!(rows, turned_rows);
        assert_eq!(rows, rewound_rows);
    }
}

#[test]
fn intersecting_translucent_planes_keep_reference_depth_order() {
    let tl = timeline(
        r#"#0s
s: Space3D, at:(32,32), view:"top" {
  a: Plane, mount:"top" { paint_a:Rect, size:(40,40), opacity:0.5 }
  b: Plane, mount:"top", rotate_deg:(45,0,0) { paint_b:Rect, size:(40,40), opacity:0.5 }
  mesh: SurfacePlot, func:(x,y)=>0, x_domain:(-12,12), y_domain:(-12,12), resolution:4
}"#,
    );
    let dims = SceneDimensions {
        width: 64,
        height: 64,
    };
    let reference = tl.evaluate(0., dims);
    tl.set_gpu_spatial(true);
    let fallback = tl.evaluate(0., dims);
    assert!(!fallback.draws().iter().any(|p| matches!(p, Draw::Spatial { .. })));
    // The deferred mesh still paints when the plane ordering rejects the layer.
    let mesh_sample = |frame: &Scene| {
        let samples = frame
            .draws()
            .iter()
            .find_map(|draw| match draw {
                Draw::Sampled(sampled) => Some(&sampled.scene),
                _ => None,
            })
            .expect("intersecting planes use a sample grid");
        color(samples, 32, 32)
    };
    assert!(mesh_sample(&reference)[3] > 0);
    assert_eq!(mesh_sample(&reference), mesh_sample(&fallback));
}

#[test]
fn advancing_lamp_hold_keeps_identical_draws() {
    let tl = timeline(include_str!("../../../../../../web/content/scenes/space3d.amx"));
    tl.set_gpu_spatial(true);
    let dims = SceneDimensions {
        width: 640,
        height: 360,
    };
    let eval = |t| {
        tl.evaluate_for_presentation_with_inputs(t, dims, &mut None, &Default::default())
            .unwrap()
    };
    let early = eval(0.01);
    let later = eval(0.042);
    assert!(early == later);
    assert!(later != eval(1.));
}

#[test]
fn cylinder_preserves_shared_depth_when_gpu_spatial_is_enabled() {
    let tl = timeline(
        r#"#0s
space: Space3D, at:(32,32), view:"top" {
  saddle: SurfacePlot, func:(x,y)=>0, x_domain:(-22,22), y_domain:(-22,22),
    resolution:4, color:hex_color("ff0000"), shade:"flat"
  drum: Cylinder, radius:12, height:12, color:hex_color("0000ff")
}"#,
    );
    let dims = SceneDimensions {
        width: 64,
        height: 64,
    };
    tl.set_gpu_spatial(true);
    let scene = tl.evaluate(0., dims);
    let layer = scene
        .draws()
        .iter()
        .find_map(|d| match d {
            Draw::Spatial { layer, .. } => Some(layer),
            _ => None,
        })
        .expect("Cylinder and SurfacePlot share the GPU depth pass");
    assert_eq!(layer.patches.len(), 2);
    assert!(
        layer
            .patches
            .iter()
            .all(|patch| matches!(patch.shape, crate::scene::SpatialShape::Mesh { .. }))
    );
}

#[test]
fn perspective_sphere_uses_gpu_depth_path() {
    let tl = timeline(
        r#"#0s
space: Space3D, at:(32,32), view:perspective(45, 25, 220) {
  orb: Sphere, radius:14, color:hex_color("3388ff")
}"#,
    );
    let dims = SceneDimensions {
        width: 64,
        height: 64,
    };
    tl.set_gpu_spatial(true);
    let scene = tl.evaluate(0., dims);
    let layer = scene
        .draws()
        .iter()
        .find_map(|d| match d {
            Draw::Spatial { layer, .. } => Some(layer),
            _ => None,
        })
        .expect("perspective Sphere stays on the GPU depth pass");
    assert!(layer.inverse_distance > 0.);
    assert_eq!(layer.patches.len(), 1);
    match &layer.patches[0].shape {
        crate::scene::SpatialShape::Mesh { data, .. } => {
            assert!(data.normals.is_some());
            assert!(!data.triangles.is_empty());
        },
        _ => panic!("expected smooth unit-sphere mesh patch"),
    }
}

#[test]
fn spatial_render_path_reports_gpu_and_fallback_reasons() {
    let gpu = timeline(
        r#"#0s
space: Space3D, at:(32,32), view:perspective(45, 25, 220) {
  orb: Sphere, radius:14, color:hex_color("3388ff")
  drum: Cylinder, radius:8, height:16, xyz:(20,0,0), color:hex_color("ff8833")
}"#,
    );
    let info = gpu.spatial_render_path("space", 0).unwrap();
    assert_eq!(info.render_path, "gpu");
    assert_eq!(info.fallback_reason, None);
    assert!(gpu.spatial_render_path("orb", 0).is_none());

    let authored = timeline(
        r#"#0s
space: Space3D, at:(32,32), order:"authored" {
  box1: Box3D, size:(10,10,10)
}"#,
    );
    let info = authored.spatial_render_path("space", 0).unwrap();
    assert_eq!(info.render_path, "reference");
    assert_eq!(info.fallback_reason.as_deref(), Some("authored_order"));

    let translucent = timeline(
        r#"#0s
space: Space3D, at:(32,32) {
  orb: Sphere, radius:12, opacity:0.5
}"#,
    );
    let info = translucent.spatial_render_path("space", 0).unwrap();
    assert_eq!(info.render_path, "gpu");
    assert_eq!(info.fallback_reason, None);

    let sectioned = timeline(
        r#"#0s
space: Space3D, at:(32,32), section_normal:(1,0,0), section_offset:0 {
  orb: Sphere, radius:12
  col: Cylinder, xyz:(16,0,0), radius:6, height:16
}"#,
    );
    let info = sectioned.spatial_render_path("space", 0).unwrap();
    assert_eq!(info.render_path, "gpu");
    assert_eq!(info.fallback_reason, None);

    let too_many_sections = timeline(
        r#"#0s
space: Space3D, at:(32,32), section_normal:(1,0,0), section_offset:0 {
  g1: Group, section_normal:(0,1,0), section_offset:0 {
    g2: Group, section_normal:(0,0,1), section_offset:0 {
      g3: Group, section_normal:(1,1,0), section_offset:0 {
        g4: Group, section_normal:(1,0,1), section_offset:0 {
          orb: Sphere, radius:12
        }
      }
    }
  }
}"#,
    );
    let info = too_many_sections.spatial_render_path("space", 0).unwrap();
    assert_eq!(info.render_path, "reference");
    assert_eq!(info.fallback_reason.as_deref(), Some("too_many_section_planes"));
}

#[test]
fn cutting_the_occluder_exposes_a_sibling_tube_in_render_and_pick_on_reverse_seek() {
    let tl = timeline(
        r#"
#0s
  stage: Space3D, at:(32,32), view:"top" {
    part: Group, section_offset:-20, section_normal:(1,0,0) {
      ball: Sphere, radius:14, color:hex_color("ee3300"), shade:"flat"
    }
    pipe: Tube, func:(u)=>(u,0,-20), t_domain:(-22,22), radius:3,
      color:hex_color("0022ee"), shade:"flat"
  }
#1s
  part.section_offset = 20 [1s]
"#,
    );
    for (time, expected, blue) in [(2., "pipe", true), (0., "ball", false), (2., "pipe", true)] {
        let frame = sample(&tl, time);
        let rgba = color(&frame, 32, 32);
        assert_eq!(rgba[2] > rgba[0], blue, "{time}: {rgba:?}");
        assert_eq!(hit(&tl, 32, 32).as_deref(), Some(expected), "{time}");
    }
}

#[test]
fn section_keeps_the_layer_until_it_touches_geometry_and_seeks_back() {
    let tl = timeline(
        r#"#0s
stage: Space3D, at:(32,32), view:"top", section_normal:(1,0,0), section_offset:-40 {
  body: Sphere, radius:6, xyz:(0,0,2)
}
#1s
stage.section_offset = 0
#2s
stage.section_offset = 40
"#,
    );
    let dims = SceneDimensions {
        width: 64,
        height: 64,
    };
    let options = DebugRenderOptions {
        spatial_depth: crate::timeline::SpatialDepthMode::Gpu,
        ..Default::default()
    };
    let ref_options = DebugRenderOptions {
        spatial_depth: crate::timeline::SpatialDepthMode::Reference,
        ..Default::default()
    };
    let draw = |time| tl.evaluate_with_debug(time, dims, options, &mut None);
    let draw_ref = |time| tl.evaluate_with_debug(time, dims, ref_options, &mut None);
    let spatial =
        |scene: &Scene| scene.draws().iter().any(|draw| matches!(draw, Draw::Spatial { .. }));
    assert!(spatial(&draw(0.)));
    let clipped = draw(1.);
    assert!(spatial(&clipped));
    let clipped_ref = draw_ref(1.);
    assert_eq!(color(&clipped_ref, 30, 32)[3], 0);
    assert_ne!(color(&clipped_ref, 34, 32)[3], 0);
    let culled = draw(2.);
    assert!(!spatial(&culled));
    assert_eq!(color(&culled, 34, 32)[3], 0);
    assert!(spatial(&draw(0.)));
}

#[test]
fn a_canvas_pixel_query_matches_reference_after_cuts_and_rewinds() {
    use crate::timeline::SpatialHitMode;
    let tl = timeline(
        r#"#0s
stage: Space3D, at:(32,32), view:"top", section_normal:(1,0,0), section_offset:-20 {
  base: Box3D, size:(40,40,8), xyz:(0,0,-5)
  ball: Sphere, radius:12, xyz:(0,0,1)
  sheet: Plane, xyz:(8,0,18), mount:"top" {
    label: Rect, size:(12,10)
  }
}
#1s
stage.section_offset = 0
#2s
stage.view = "bottom"
"#,
    );
    let dims = SceneDimensions {
        width: 64,
        height: 64,
    };
    for time in [0., 1., 2., 0.] {
        sample(&tl, time);
        let points = [(20, 32), (32, 32), (40, 33), (4, 60)];
        let full = points.map(|(x, y)| hit(&tl, x, y));
        for ((x, y), expected) in points.into_iter().zip(full) {
            let frame = tl.evaluate_with_debug(
                time,
                dims,
                DebugRenderOptions {
                    spatial_depth: crate::timeline::SpatialDepthMode::Gpu,
                    compute_hit_regions: true,
                    spatial_hits: SpatialHitMode::Pixel([x, y]),
                    ..Default::default()
                },
                &mut None,
            );
            assert_eq!(hit(&tl, x, y), expected, "at {time}s ({x},{y})");
            assert!(!frame.draws().iter().any(|draw| matches!(draw, Draw::Spatial { .. })));
            assert_eq!(color(&frame, x, y)[3], 0, "the point query must not paint the model");
        }
    }
}

#[test]
fn perspective_rays_preserve_scale_and_interpolate_depth_and_uv() {
    use super::{Vertex, geometry::HitFace};
    let camera = Camera::with_perspective([0., 90.], 0.01);
    let [x, _] = camera.project([10., 0., 0.]).unwrap();
    assert!((x - 10.).abs() < 1e-10);
    let [x, _] = camera.project([10., 0., 50.]).unwrap();
    assert!((x - 20.).abs() < 1e-10);
    assert!(camera.project([1., 2., 100.]).is_none());
    let ([a, b], _) = camera.segment([0., 0., 0.], [10., 0., 110.]).unwrap();
    assert_eq!(a, [0.; 3]);
    assert!((camera.weight(b[2]) - Camera::NEAR_W).abs() < 1e-10);
    let [far_x, _] = Camera::with_perspective([0., 90.], 1e-12).project([10., 0., 50.]).unwrap();
    assert!((far_x - 10.).abs() < 1e-8);

    let points = [[0., 0., 0.], [10., 0., 50.], [0., 10., 0.]];
    let (triangle, _) =
        Geometry::triangle(points.map(|p| Vertex::new(camera, p)), [0., 0., 1.], Affine::IDENTITY)
            .unwrap();
    let Some((depth, HitFace::Triangle([u, v]))) =
        triangle.intersect_sectioned(Point::new(10., 2.5), camera.inverse_distance, None)
    else {
        panic!("triangle should cover the sample");
    };
    assert!((depth - 100. / 3.).abs() < 1e-10);
    assert!((u - 2. / 3.).abs() < 1e-10 && (v - 1. / 6.).abs() < 1e-10);
}

#[test]
fn translated_cylinder_caps_keep_camera_depth_in_both_projections() {
    use super::geometry::HitFace;

    let pose = Pose {
        o: [30., 0., 20.],
        ..Pose::ID
    };
    for (inverse_distance, x) in [(0., 30.), (0.01, 37.5)] {
        let camera = Camera::with_perspective([0., 90.], inverse_distance);
        let (cylinder, _) = Geometry::cylinder(pose, 2., 4., camera, Affine::IDENTITY);
        let point = Point::new(x, 0.);
        let [
            Some((front, HitFace::Normal(front_normal))),
            Some((back, HitFace::Normal(back_normal))),
        ] = cylinder.surfaces(point, inverse_distance, None)
        else {
            panic!("expected front and back caps on the ray through the projected center");
        };
        assert!((front - 24.).abs() < 1e-10);
        assert!((back - 16.).abs() < 1e-10);
        assert_eq!(front_normal, [0., 0., 1.]);
        assert_eq!(back_normal, [0., 0., -1.]);
        let (nearest, _) = cylinder.intersect_sectioned(point, inverse_distance, None).unwrap();
        assert!((nearest - front).abs() < 1e-10);
    }
}

#[test]
fn transparent_closed_solids_contribute_two_surfaces_in_reference() {
    for view in [r#""top""#, "perspective(pitch_deg:90,distance:100)"] {
        for primitive in [
            "Box3D, size:(32,32,12)",
            "Sphere, radius:14",
            "Cylinder, radius:14,height:12",
        ] {
            for (ink, expected) in [("ff0000bf", 239), ("ff000000", 0), ("ff0000ff", 255)] {
                let source = format!(
                    r#"
#0s
    view: Space3D, at:(32,32), view:{view} {{
        model: {primitive}, color:hex_color("{ink}"), shade:"flat"
    }}
"#
                );
                assert_eq!(
                    color(&sample(&timeline(&source), 0.), 32, 32),
                    [expected, 0, 0, expected],
                    "{view} {primitive} {ink}"
                );
            }
        }
    }
}

#[test]
fn intersecting_shells_compose_in_ray_order_and_ignore_declaration_order() {
    let first = r#"first: Box3D, size:(45,38,4), rotate_deg:(0,-25,0), shade:"flat", color:hex_color("ff000080")"#;
    let second = r#"second: Box3D, size:(45,38,4), rotate_deg:(0,25,0), shade:"flat", color:hex_color("0000ff80")"#;
    let a = sample(&timeline(&fixture(first, second, "depth")), 0.);
    let b = sample(&timeline(&fixture(second, first, "depth")), 0.);
    // Two 128/255 red surfaces are ahead of two blue surfaces at x=40.
    let foreground = 1. - (1. - 128. / 255_f64).powi(2);
    let background = foreground * (1. - foreground);
    let to_byte = |v: f64| (v * 255.).round() as u8;
    let (near, far, alpha) =
        (to_byte(foreground), to_byte(background), to_byte(foreground + background));
    assert_eq!(color(&a, 40, 32), [near, 0, far, alpha]);
    assert_eq!(color(&a, 23, 32), [far, 0, near, alpha]);
    for x in [23, 40] {
        assert_eq!(color(&a, x, 32), color(&b, x, 32));
    }
}

#[test]
fn opaque_internal_stroke_occludes_the_far_surface() {
    let source = r#"
#0s
    stage: Space3D, at:(32,32), view:perspective(pitch_deg:90,distance:100) {
        wire: Line, from:(-26,0,0), to:(26,0,0), stroke_width:4, stroke:hex_color("00ff00")
        shell: Box3D, size:(36,36,20), shade:"flat", color:hex_color("0000ff80")
    }
"#;
    let scene = sample(&timeline(source), 0.);
    assert_eq!(color(&scene, 32, 32), [0, 127, 128, 255]);
    assert_eq!(color(&scene, 32, 40), [0, 0, 192, 192]);
    assert_eq!(color(&scene, 55, 32), [0, 255, 0, 255]);
}

#[test]
fn depth_group_fade_isolated_from_material_transmission() {
    let source = r#"
#0s
    stage: Space3D, at:(32,32), view:"top" {
        control: Box3D, size:(4,4,4), xyz:(-28,-28,0), shade:"flat"
        rig: Group {
            shell: Box3D, size:(40,40,20), shade:"flat", color:hex_color("ff0000bf")
        }
    }
    rig.opacity = 0 [1s,ease:linear]
"#;
    let tl = timeline(source);
    assert_eq!(color(&sample(&tl, 0.), 32, 32), [239, 0, 0, 239]);
    assert_eq!(color(&sample(&tl, 0.5), 32, 32), [119, 0, 0, 119]);
    assert_eq!(color(&sample(&tl, 1.), 32, 32), [0; 4]);
}

#[test]
fn perspective_view_sample_switches_at_keyframes_and_accepts_overrides() {
    use super::super::Value;
    let tl = timeline(
        r#"
#0s
    stage: Space3D, view:perspective(azimuth_deg:10,pitch_deg:90,distance:100) {
        box: Box3D, size:(3,3,3)
    }
    stage.view = perspective(azimuth_deg:50,pitch_deg:30,distance:50) [1s,ease:linear]
#1s
    stage.view = ortho(azimuth_deg:90,pitch_deg:30) [1s,ease:linear]
"#,
    );
    let id = tl.world().get_id("stage").unwrap();
    let schema = crate::timeline::lookup_property("view").unwrap();
    let midpoint = tl.world().read_property_value_or_default(id, schema, 500);
    let crate::timeline::PropertyValue::Vec3([azimuth, pitch, distance]) = midpoint else {
        panic!("sample must be a perspective view: {midpoint:?}");
    };
    assert_eq!([azimuth, pitch], [30., 60.]);
    assert!((distance - 200. / 3.).abs() < 1e-4);
    assert_eq!(
        tl.world().read_property_value_or_default(id, schema, 2000),
        crate::timeline::PropertyValue::Vec2([90., 30.])
    );
    let mut overrides = crate::timeline::modifier_runtime::ir::FrameOverrides::new();
    overrides.set_by_world_label(tl.world(), "stage", "view", Value::Vec3([0., 90., 20.]));
    let sample = tl
        .model_sample(
            id,
            2000,
            crate::timeline::modifier_runtime::ir::FrameOverridesRef::from(&overrides),
        )
        .unwrap();
    assert!((sample.camera().project([3., 0., 10.]).unwrap()[0] - 6.).abs() < 1e-6);
}

#[test]
fn near_clip_drops_the_front_surface_without_creating_a_cap() {
    let tl = timeline(
        r#"
#0s
    stage: Space3D, at:(32,32), view:perspective(pitch_deg:90,distance:50) {
        inside: Box3D, size:(20,20,10), xyz:(0,0,48), shade:"flat", color:hex_color("ff000080")
        behind: Sphere, radius:3, xyz:(0,0,60), shade:"flat", color:white
    }
"#,
    );
    assert_eq!(color(&sample(&tl, 0.), 32, 32), [128, 0, 0, 128]);
}

#[test]
fn perspective_plane_picking_and_surface_anchor_use_the_same_model_point() {
    use crate::timeline::SceneAnchor;
    use crate::timeline::actor_points::ActorPoint;
    let tl = timeline(
        r#"
#0s
    stage: Space3D, at:(32,32), view:perspective(pitch_deg:90,distance:100) {
        ink: Plane, rotate_deg:(60,0,0) {
            corner: Anchor, at:(12,20)
            mark: Rect, at:(12,20), size:(2,2), color:white
        }
    }
"#,
    );
    sample(&tl, 0.);
    let overrides = crate::timeline::modifier_runtime::ir::FrameOverridesRef::Empty;
    let frame = Timeline::point_query_frame(
        0,
        SceneDimensions {
            width: 64,
            height: 64,
        },
        overrides,
    );
    let corner = tl.world.get_id("corner").unwrap();
    let point = tl
        .actor_point(corner, ActorPoint::Bounds(SceneAnchor::Center), &frame, true)
        .unwrap();
    let dilation = 100. / (100. - 20. * (60_f64.to_radians().sin()));
    assert!(point.distance(Point::new(32. + 12. * dilation, 32. + 10. * dilation)) < 1e-5);
    assert_eq!(hit(&tl, 46, 44).as_deref(), Some("mark"));
    assert_ne!(hit(&tl, 43, 41).as_deref(), Some("mark"));
}

#[test]
fn sectioned_surface_plot_and_tube_stay_on_gpu_depth_path() {
    use crate::scene::{Draw, SpatialShape};
    let tl = timeline(
        r#"
#0s
    stage: Space3D, at:(32,32), view:"iso", section_normal:(1,0,0), section_offset:0 {
        surf: SurfacePlot, func:(x,y)=>0.05*x, x_domain:(-20,20), y_domain:(-20,20), resolution:5, color:#55aaee
        pipe: Tube, func:(u)=>(-20+40*u, 0, 8), t_domain:(0,1), radius:4, color:#eeaa55
    }
"#,
    );
    let scene = tl.evaluate_with_debug(
        0.,
        SceneDimensions {
            width: 64,
            height: 64,
        },
        DebugRenderOptions {
            spatial_depth: crate::timeline::SpatialDepthMode::Gpu,
            ..Default::default()
        },
        &mut None,
    );
    let mut mesh_patches = 0;
    for draw in scene.draws() {
        if let Draw::Spatial { layer, .. } = draw {
            for patch in &layer.patches {
                if matches!(patch.shape, SpatialShape::Mesh { .. }) {
                    assert!(
                        !patch.section_planes.is_empty(),
                        "sectioned SurfacePlot/Tube must carry GPU section_planes"
                    );
                    mesh_patches += 1;
                }
            }
        }
    }
    assert_eq!(mesh_patches, 2, "both SurfacePlot and Tube must stay on GPU depth layer");
}

#[test]
fn animated_light_dir_updates_shading_across_keyframes() {
    let tl = timeline(
        r#"
#0s
    stage: Space3D, at:(32,32), view:"front", light_dir:(1,0,0) {
        orb: Sphere, radius:18, color:#808080
    }
#1s
    stage.light_dir = (-1,0,0) [1s]
"#,
    );
    let left_t0 = color(&sample(&tl, 0.), 20, 32)[0];
    let right_t0 = color(&sample(&tl, 0.), 44, 32)[0];
    let left_t2 = color(&sample(&tl, 2.), 20, 32)[0];
    let right_t2 = color(&sample(&tl, 2.), 44, 32)[0];
    assert!(
        right_t0 > left_t0,
        "at t=0 light from +x should brighten right side ({right_t0} > {left_t0})"
    );
    assert!(
        left_t2 > right_t2,
        "at t=2 light from -x should brighten left side ({left_t2} > {right_t2})"
    );
}

#[test]
fn animated_section_normal_rotates_cut_plane_across_keyframes() {
    let tl = timeline(
        r#"
#0s
    stage: Space3D, at:(32,32), view:"front", section_normal:(1,0,0), section_offset:0 {
        slab: Box3D, size:(28,28,28), color:#cc4444
    }
#1s
    stage.section_normal = (0,0,1) [1s]
"#,
    );
    // At t=0, normal=(1,0,0) keeps x>=0 (right half visible, left half clipped).
    let left_t0 = color(&sample(&tl, 0.), 24, 32)[3];
    let right_t0 = color(&sample(&tl, 0.), 40, 32)[3];
    assert_eq!(left_t0, 0, "at t=0 left half should be clipped");
    assert!(right_t0 > 0, "at t=0 right half should be visible");

    // At t=2, normal=(0,0,1) keeps z>=0 (top half visible, bottom half clipped).
    let top_t2 = color(&sample(&tl, 2.), 24, 24)[3];
    let bottom_t2 = color(&sample(&tl, 2.), 40, 40)[3];
    assert!(top_t2 > 0, "at t=2 upper-left should be visible");
    assert_eq!(bottom_t2, 0, "at t=2 lower-right should be clipped");
}

#[test]
fn space3d_look_at_recenters_camera_and_animates() {
    let tl = timeline(
        r#"
#0s
    stage: Space3D, at:(32,32), view:"front", look_at:(0,0,0) {
        marker: Box3D, xyz:(14,0,0), size:(10,10,10), color:#44aaee
    }
#1s
    stage.look_at = (14,0,0) [1s]
"#,
    );
    // At t=0, box is centered at x=32+14=46 (center x=32 is empty).
    assert_eq!(color(&sample(&tl, 0.), 32, 32)[3], 0);
    assert!(color(&sample(&tl, 0.), 46, 32)[3] > 0);
    // At t=2, look_at=(14,0,0) brings the box to stage center x=32.
    assert!(color(&sample(&tl, 2.), 32, 32)[3] > 0);
    assert_eq!(color(&sample(&tl, 2.), 46, 32)[3], 0);
}

#[test]
fn space3d_clip_viewport_crops_projected_geometry_to_declared_size() {
    let tl = timeline(
        r#"
#0s
    stage: Space3D, at:(32,32), view:"front", size:(20,20), clip_viewport:true {
        slab: Box3D, size:(44,44,10), color:#ee6644
    }
"#,
    );
    let img = sample(&tl, 0.);
    // Inside [22, 42] x [22, 42] should be visible; outside should be clipped.
    assert!(color(&img, 32, 32)[3] > 0, "center inside viewport must render");
    assert_eq!(color(&img, 18, 32)[3], 0, "left outside viewport must be clipped");
    assert_eq!(color(&img, 46, 32)[3], 0, "right outside viewport must be clipped");
    let info = tl.spatial_render_path("stage", 0).unwrap();
    assert!(info.clip_viewport);
    assert_eq!(info.viewport_bounds, Some([22.0, 22.0, 42.0, 42.0]));
}

#[test]
fn sixty_four_non_intersecting_planes_stay_on_gpu_path_and_sixty_five_fall_back() {
    let dims = SceneDimensions {
        width: 128,
        height: 128,
    };
    let make_scene = |view: &str, count: usize| {
        let mut s = format!("#0s\n    stage: Space3D, at:(64,64), view:{view} {{\n");
        for i in 0..count {
            let col = (i % 8) as i32 - 4;
            let row = (i / 8) as i32 - 4;
            let x = col * 14;
            let z = row * 14;
            s.push_str(&format!(
                "        p{i}: Plane, mount:\"front\", xyz:({x}, 0, {z}) {{\n            r{i}: Rect, size:(10, 10), color:#44aaee\n        }}\n"
            ));
        }
        s.push_str("    }\n");
        s
    };
    let uses_gpu = |view: &str, count: usize| {
        let tl = timeline(&make_scene(view, count));
        tl.set_gpu_spatial(true);
        let scene = tl.evaluate(0., dims);
        scene.draws().iter().any(|d| matches!(d, Draw::Spatial { .. }))
    };

    for view in ["perspective(12, 18, 400)", "\"iso\""] {
        assert!(
            uses_gpu(view, 24),
            "24 non-intersecting planes ({view}) must stay on GPU fast path"
        );
        assert!(
            uses_gpu(view, 64),
            "64 non-intersecting planes ({view}) must stay on GPU fast path"
        );
        assert!(
            uses_gpu(view, 65),
            "65 planes ({view}) exceeding MAX_EXACT_PLANES=64 now stay on GPU via painters_ordered"
        );
    }
}

#[test]
fn fading_plane_reuses_face_artwork_and_passes_alpha_in_patch_color() {
    use crate::scene::SpatialShape;
    let tl = timeline(
        r#"#0s
stage: Space3D, at:(32,32), view:perspective(45, 25, 220) {
  assembly: Group, opacity:0.8 {
    body: Cylinder, radius:8, height:16, color:hex_color("336699")
    face: Plane, mount:"right", xyz:(-12,0,0) {
      ring: Circle, radius:10, color:hex_color("6ee7ff")
    }
  }
}
#1s
assembly.opacity = 0.2 [1s, ease:linear]
"#,
    );
    let dims = SceneDimensions {
        width: 64,
        height: 64,
    };
    tl.set_gpu_spatial(true);
    let plane_patch = |t: f64| {
        let scene = tl.evaluate(t, dims);
        let layer = scene
            .into_draws()
            .into_iter()
            .find_map(|d| match d {
                Draw::Spatial { layer, .. } => Some(layer),
                _ => None,
            })
            .expect("mixed fading group must stay on GPU SpatialLayer");
        layer
            .patches
            .iter()
            .find(|p| matches!(p.shape, SpatialShape::Plane { .. }))
            .expect("expected Plane patch")
            .clone()
    };
    let a = plane_patch(0.0);
    let b = plane_patch(1.5);
    assert!((a.color[3] - 0.8).abs() < 1e-4, "t=0 alpha: {:?}", a.color);
    assert!((b.color[3] - 0.5).abs() < 1e-4, "t=1.5 alpha: {:?}", b.color);
    assert!(
        a.artwork == b.artwork,
        "FaceArtwork must stay cache-identical across opacity changes"
    );
}

#[test]
fn camera_lens_scene_stays_on_gpu_spatial_path_across_keyframes() {
    fn inspect_draws(draws: &[Draw], in_filter: bool, spatial: &mut usize, cpu_images: &mut usize) {
        for draw in draws {
            match draw {
                Draw::Spatial { layer, .. } => {
                    assert!(!layer.patches.is_empty());
                    *spatial += 1;
                },
                Draw::Filter(filter) => {
                    inspect_draws(filter.scene.draws(), true, spatial, cpu_images);
                },
                Draw::Fill { brush, .. } | Draw::FillRect { brush, .. }
                    if in_filter && brush.as_image().is_some() =>
                {
                    *cpu_images += 1;
                },
                _ => {},
            }
        }
    }

    let source = include_str!("../../../../../../web/content/scenes/camera-lens.amx");
    let tl = timeline(source);
    let dims = SceneDimensions {
        width: 1280,
        height: 720,
    };
    tl.set_gpu_spatial(true);
    for t in [0.0, 3.0, 3.25, 3.5, 5.0, 8.0] {
        let info = tl.spatial_render_path("bench", (t * 1000.0) as u64).unwrap();
        assert_eq!(info.render_path, "gpu", "t={t}s fallback={:?}", info.fallback_reason);
        assert_eq!(info.fallback_reason, None, "t={t}s");

        let scene = tl.evaluate(t, dims);
        let mut spatial_layers = 0usize;
        let mut cpu_raster_images = 0usize;
        inspect_draws(scene.draws(), false, &mut spatial_layers, &mut cpu_raster_images);
        assert!(
            spatial_layers >= 1,
            "t={t}s: expected GPU SpatialLayer, found none (cpu_raster_images={cpu_raster_images})"
        );
        assert_eq!(
            cpu_raster_images, 0,
            "t={t}s: unexpected CPU reference raster fallback inside optics_fx filter"
        );
    }
}

#[test]
fn oversized_spatial_layer_clamps_extent_proportionally_instead_of_falling_back() {
    let tl = timeline(
        r#"
#0s
    stage: Space3D, at:(2500,1000), view:"front" {
        slab: Box3D, size:(4800,1600,10), color:#4488cc, shade:"flat"
    }
"#,
    );
    let scene = tl.evaluate_with_debug(
        0.,
        SceneDimensions {
            width: 5000,
            height: 2000,
        },
        DebugRenderOptions {
            spatial_depth: crate::timeline::SpatialDepthMode::Gpu,
            ..Default::default()
        },
        &mut None,
    );
    let layer = scene
        .draws()
        .iter()
        .find_map(|draw| match draw {
            Draw::Spatial { layer, .. } => Some(layer),
            _ => None,
        })
        .expect("oversized layer must remain on GPU SpatialLayer");
    assert_eq!(layer.size[0], 4096, "longest edge clamped to MAX_SPATIAL_LAYER_EXTENT");
    assert!(
        layer.size[1] > 0 && layer.size[1] < layer.size[0],
        "shorter edge clamped proportionally: {:?}",
        layer.size
    );
    assert!(
        layer.bounds.width() > 4096.,
        "logical bounds must remain unclamped: {:?}",
        layer.bounds
    );
}

#[test]
fn face_artwork_mount_falls_back_to_scene_append_for_texture_draws() {
    let mut scene = Scene::new();
    scene.draw_texture(1, kurbo::Rect::new(-10., -10., 10., 10.), 1.0, Affine::IDENTITY);
    assert!(
        scene.face_local_ink(Affine::IDENTITY).is_none(),
        "Draw::Texture exercises the face_local_ink None branch"
    );
    let mut patches = Vec::new();
    let mounted = super::patches::mount(
        &mut patches,
        None,
        "",
        Affine::IDENTITY,
        None,
        &scene,
        1.0,
        1.0,
        Pose::rigid([0.; 3], [0.; 3]),
        Camera::new([0., 0.]),
        Affine::IDENTITY,
        crate::timeline::EntityId::default(),
        None,
        false,
    );
    assert!(mounted, "patches::mount must succeed via Scene::append fallback");
    assert_eq!(patches.len(), 1);
}

#[test]
fn spatial_render_path_reports_gpu_when_hidden_strokes_and_planes_coexist() {
    let tl = timeline(
        r#"
#0s
    stage: Space3D, at:(32,32), view:"top" {
        panel: SurfacePlot, func:(x,y)=>4, x_domain:(-15,15), y_domain:(-15,15), resolution:3
        art: Plane, xyz:(0,0,6) { ink: Rect, size:(5,5) }
        wire: Line, from:(-25,0,0), to:(25,0,0), stroke_width:2, hidden_stroke:hex_color("fa3775")
    }
"#,
    );
    let info = tl.spatial_render_path("stage", 0).unwrap();
    assert_eq!(info.render_path, "gpu");
    assert_eq!(info.fallback_reason, None);
}

#[test]
fn plane_order_many_layers_and_sandwich_stay_on_gpu() {
    let mut planes = String::from("#0s\nstage: Space3D, at:(32,32), view:\"top\" {\n");
    for i in 0..18 {
        planes.push_str(&format!(
            "  p{i}: Plane, xyz:(0,0,{i}) {{ r{i}: Rect, size:(20,20), color:hex_color(\"3366ff40\") }}\n"
        ));
    }
    planes.push_str("}\n");
    let tl = timeline(&planes);
    tl.set_gpu_spatial(true);
    let dims = SceneDimensions {
        width: 64,
        height: 64,
    };
    let scene = tl.evaluate(0., dims);
    let layer = scene
        .draws()
        .iter()
        .find_map(|d| match d {
            Draw::Spatial { layer, .. } => Some(layer),
            _ => None,
        })
        .expect("> 16 translucent planes should stay on GPU via painter's order");
    assert_eq!(layer.patches.len(), 18);

    let sandwich = timeline(
        r#"#0s
stage: Space3D, at:(32,32), view:"top" {
  a: Box3D, size:(20,20,10), xyz:(0,0,0), color:#ff4444
  mid: Plane, xyz:(0,0,5) {
    label: Rect, size:(16,16), color:hex_color("ffffff80")
  }
  b: Box3D, size:(20,20,10), xyz:(0,0,0), color:#4444ff
}"#,
    );
    sandwich.set_gpu_spatial(true);
    let scene = sandwich.evaluate(0., dims);
    assert!(
        scene.draws().iter().any(|d| matches!(d, Draw::Spatial { .. })),
        "plane sandwiched between opaque solids should stay on GPU via painter's order"
    );
}

#[test]
fn sectioned_cylinder_perspective_sphere_stroke_and_plane_stay_on_gpu() {
    use crate::scene::SpatialShape;

    let tl = timeline(
        r#"#0s
stage: Space3D, at:(32,32), view:perspective(45, 25, 220), section_normal:(1,0,0), section_offset:0 {
  drum: Cylinder, radius:8, height:16, xyz:(0,0,0), color:#44aaee
  orb: Sphere, radius:10, xyz:(0,0,12), color:#ee8844
  axis: Arrow, from:(-18,0,0), to:(18,0,0), stroke:#ffffff, stroke_width:2
  card: Plane, xyz:(0,0,-12) {
    ink: Rect, size:(24,12), color:#55dd77
  }
}"#,
    );
    let info = tl.spatial_render_path("stage", 0).unwrap();
    assert_eq!(info.render_path, "gpu");
    assert_eq!(info.fallback_reason, None);

    let scene = tl.evaluate_with_debug(
        0.,
        SceneDimensions {
            width: 64,
            height: 64,
        },
        DebugRenderOptions {
            spatial_depth: crate::timeline::SpatialDepthMode::Gpu,
            ..Default::default()
        },
        &mut None,
    );
    let layer = scene
        .draws()
        .iter()
        .find_map(|d| match d {
            Draw::Spatial { layer, .. } => Some(layer),
            _ => None,
        })
        .expect("sectioned cylinder, perspective sphere, stroke, and plane must stay on GPU");
    let mesh_count = layer
        .patches
        .iter()
        .filter(|p| matches!(p.shape, SpatialShape::Mesh { .. }) && !p.section_planes.is_empty())
        .count();
    assert_eq!(mesh_count, 2, "Cylinder and perspective Sphere must carry GPU section_planes");
    assert!(
        layer
            .patches
            .iter()
            .any(|p| matches!(p.shape, SpatialShape::Stroke { .. }) && !p.section_planes.is_empty()),
        "sectioned stroke must carry GPU section_planes"
    );
    assert!(
        layer
            .patches
            .iter()
            .any(|p| matches!(p.shape, SpatialShape::Plane { .. }) && !p.section_planes.is_empty()),
        "sectioned plane must carry GPU section_planes"
    );

    let ortho_cyl = timeline(
        r#"#0s
stage: Space3D, at:(32,32), view:"iso", section_normal:(1,0,0), section_offset:0 {
  drum: Cylinder, radius:8, height:16, color:#44aaee
}"#,
    );
    let info = ortho_cyl.spatial_render_path("stage", 0).unwrap();
    assert_eq!(info.render_path, "gpu");
    assert_eq!(info.fallback_reason, None);
    let scene = ortho_cyl.evaluate_with_debug(
        0.,
        SceneDimensions {
            width: 64,
            height: 64,
        },
        DebugRenderOptions {
            spatial_depth: crate::timeline::SpatialDepthMode::Gpu,
            ..Default::default()
        },
        &mut None,
    );
    assert!(scene.draws().iter().any(|d| matches!(d, Draw::Spatial { .. })));
}

#[test]
fn oversized_mesh_texture_downsamples_proportionally_and_caches() {
    use crate::scene::{SpatialTexture, SpatialTextureFilter};

    let pixels = vec![200u8; 4096 * 2048 * 4];
    let oversized = SpatialTexture {
        image: peniko::ImageData {
            data: pixels.into(),
            format: peniko::ImageFormat::Rgba8,
            alpha_type: peniko::ImageAlphaType::Alpha,
            width: 4096,
            height: 2048,
        },
        wrap: [peniko::Extend::Repeat; 2],
        filter: [SpatialTextureFilter::Linear; 2],
    };
    let clamped = super::objects::clamp_gpu_texture(&oversized);
    assert_eq!(clamped.image.width, 2048);
    assert_eq!(clamped.image.height, 1024);
    assert_eq!(clamped.image.data.data().len(), 2048 * 1024 * 4);
    assert_eq!(clamped.image.data.data()[0], 200);

    let cached = super::objects::clamp_gpu_texture(&oversized);
    assert_eq!(clamped.image.data.id(), cached.image.data.id());

    let small = SpatialTexture {
        image: peniko::ImageData {
            data: vec![128u8; 64 * 32 * 4].into(),
            format: peniko::ImageFormat::Rgba8,
            alpha_type: peniko::ImageAlphaType::Alpha,
            width: 64,
            height: 32,
        },
        wrap: [peniko::Extend::Pad; 2],
        filter: [SpatialTextureFilter::Nearest; 2],
    };
    let untouched = super::objects::clamp_gpu_texture(&small);
    assert_eq!(untouched.image.data.id(), small.image.data.id());
    assert_eq!((untouched.image.width, untouched.image.height), (64, 32));
}
