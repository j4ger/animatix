use animatix::timeline::{DebugRenderOptions, SceneDimensions, Timeline};
use animatix_render::transition::PreviewHitRegions;

#[test]
fn studio_picks_match_2d_paint_and_keep_marquee_geometry() {
    let Some(mut renderer) = super::new_renderer() else {
        return;
    };
    let tmp = tempfile::tempdir().unwrap();
    let path = tmp.path().join("split.png");
    image::RgbaImage::from_fn(16, 16, |x, _| image::Rgba([255, 0, 0, if x < 8 { 0 } else { 255 }]))
        .save(&path)
        .unwrap();

    let source = format!(
        r#"
config {{ colorscheme: "editorial-dark", canvas_size: (200, 140) }}
#0s
underlay: Rect, at: (100, 70), size: (200, 140), color: hex_color("0010ee")
ring: Rect, size: (44, 44), at: (34, 34), color: red, fill_opacity: 0, stroke: red, stroke_width: 4
needle: Line, at: (104, 34), from: (-22, -22), to: (22, 22), stroke: red, stroke_width: 2
photo: Image, at: (166, 34), size: (44, 44), url: "{}"
horizontal: Line, at: (144, 102), from: (-22, 0), to: (22, 0), stroke: red, stroke_width: 4
vertical: Line, at: (184, 102), from: (0, -18), to: (0, 18), stroke: red, stroke_width: 4
zero_fill: Rect, size: (44, 44), at: (34, 102), color: red, fill_opacity: 0
"#,
        path.display()
    );
    let parsed = animatix_syntax::parser::parse_source_complete(&source);
    assert!(parsed.errors.is_empty(), "parse diagnostics: {:?}", parsed.errors);
    let report =
        Timeline::build_with_diagnostics(&parsed.ast.unwrap(), &std::collections::HashMap::new());
    assert!(report.diagnostics.is_empty(), "build diagnostics: {:?}", report.diagnostics);
    let timeline = report.output;
    let dims = SceneDimensions {
        width: 200,
        height: 140,
    };
    let frame = renderer
        .render_timeline_with_debug(
            &timeline,
            0.0,
            dims,
            DebugRenderOptions {
                compute_hit_regions: true,
                ..Default::default()
            },
        )
        .unwrap();
    let hits = PreviewHitRegions::from_regions(timeline.painted_hit_regions());
    let marquee = kurbo::Rect::new(10., 10., 57., 57.);
    assert!(hits.actors_in_marquee(marquee).any(|(_, label)| label == "ring"));
    let cases = [
        ("ring-hole", "ring", 34, 34, false),
        ("ring-edge", "ring", 12, 34, true),
        ("diagonal-off", "needle", 90, 46, false),
        ("diagonal-on", "needle", 104, 34, true),
        ("png-transparent", "photo", 152, 34, false),
        ("png-opaque", "photo", 180, 34, true),
        ("brush-alpha-zero", "zero_fill", 34, 102, false),
        ("background-control", "underlay", 99, 100, true),
        ("horizontal-on", "horizontal", 142, 102, true),
        ("horizontal-off", "horizontal", 142, 106, false),
        ("vertical-on", "vertical", 184, 99, true),
        ("vertical-off", "vertical", 188, 99, false),
    ];
    for (case, actor, x, y, painted) in cases {
        let p = kurbo::Point::new(f64::from(x) + 0.5, f64::from(y) + 0.5);
        let px = frame.rgba.as_chunks::<4>().0[(y * dims.width + x) as usize];
        let expected_pixel = if painted && actor != "underlay" {
            px[0] > 140 && px[2] < 70
        } else {
            px[0] < 30 && px[2] > 160
        };
        assert!(expected_pixel, "{case} rendered the wrong color: {px:?}");
        let expected = if painted { actor } else { "underlay" };
        assert_eq!(hits.actors_at(p).next().map(|(_, label)| label), Some(expected), "{case}");
    }
}
