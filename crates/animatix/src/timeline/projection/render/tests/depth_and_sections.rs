use super::helpers::*;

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
    use super::super::geometry::HitFace;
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
