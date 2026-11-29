use super::{Affine, Camera, Geometry, Pose};
use crate::scene::{Brush, Draw, Scene};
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
            brush: Brush::Image(brush),
            transform,
            ..
        } = draw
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
                Draw::Fill {
                    brush: Brush::Image(i),
                    ..
                } => Some((i.image.width, i.image.height)),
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
                Draw::Fill {
                    brush: Brush::Image(b),
                    ..
                } => Some(b.image.data.data().to_vec()),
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
            .filter(|draw| matches!(
                draw,
                Draw::Fill {
                    brush: Brush::Image(_),
                    ..
                }
            ))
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
    let pose = Pose::rigid([0., 0., 0.], [0., 0., 0.]);
    let (top, _) = Geometry::cylinder(pose, 10., 4., Camera::new([0., 90.]), Affine::IDENTITY);
    let (depth, normal) = top.intersect([6., 0., 0.], Point::ORIGIN).unwrap();
    assert_eq!((depth, normal), (4., [0., 0., 1.]));
    assert!(top.intersect([8., 8., 0.], Point::ORIGIN).is_none());

    let (side, bounds) = Geometry::cylinder(pose, 10., 4., Camera::new([0., 0.]), Affine::IDENTITY);
    assert_eq!(bounds, kurbo::Rect::new(-10., -4., 10., 4.));
    let (depth, normal) = side.intersect([6., 0., 3.], Point::ORIGIN).unwrap();
    assert_eq!((depth, normal), (8., [0.6, 0.8, 0.]));
    assert!(side.intersect([6., 0., 5.], Point::ORIGIN).is_none());

    let rotated = Pose::rigid([0., 0., 0.], [90., 0., 0.]);
    let (rotated_bottom, _) =
        Geometry::cylinder(rotated, 10., 4., Camera::new([0., 0.]), Affine::IDENTITY);
    let (depth, normal) = rotated_bottom.intersect([0.; 3], Point::ORIGIN).unwrap();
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
