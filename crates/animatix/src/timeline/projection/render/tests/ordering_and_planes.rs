use super::helpers::*;

#[cfg(feature = "image-decode")]
#[test]
fn imported_mesh_samples_uvs_and_shares_depth() {
    use crate::timeline::{BuildOptions, assets::AssetCache};

    let mut assets = AssetCache::new();
    assets
        .insert_model_bytes(
            "avocado.glb",
            include_bytes!("../../../../../../../examples/spatial/mesh-assets/avocado.glb"),
        )
        .unwrap();
    assets
        .insert_image_bytes(
            "contours.png",
            include_bytes!("../../../../../../../examples/spatial/mesh-assets/contours.png"),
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
            include_bytes!("../../../../../../../examples/spatial/mesh-assets/valve-assembly.glb"),
        )
        .unwrap();
    assets
        .insert_image_bytes(
            "finish.png",
            include_bytes!("../../../../../../../examples/spatial/mesh-assets/contours.png"),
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
