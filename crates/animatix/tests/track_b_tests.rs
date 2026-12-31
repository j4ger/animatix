//! Contract tests for Track B (B1–B4) next-gen capabilities.

use std::collections::HashMap;
use std::sync::Arc;

use animatix::scene::Draw;
#[cfg(feature = "svg")]
use animatix::scene::Scene;
use animatix::timeline::assets::AssetCache;
#[cfg(feature = "svg")]
use animatix::timeline::parse_svg_node;
use animatix::timeline::{BuildOptions, SceneDimensions, Timeline};
use animatix_syntax::parser::parse_source;

fn build_with_cache(source: &str, cache: AssetCache) -> Timeline {
    let (ast, parse_errors) = parse_source(source);
    assert!(parse_errors.is_empty(), "parse errors: {parse_errors:?}");
    let ast = ast.expect("parsed AST");
    let report = Timeline::build_with_options(
        &ast,
        &HashMap::new(),
        BuildOptions::default().with_asset_cache(Arc::new(cache)),
    );
    let errors: Vec<_> = report.diagnostics.iter().filter(|d| d.is_error()).collect();
    assert!(errors.is_empty(), "build errors: {errors:?}");
    report.output
}

#[cfg(feature = "svg")]
fn first_fill_translation_x(scene: &Scene) -> f64 {
    scene
        .draws()
        .iter()
        .find_map(|d| match d {
            Draw::Fill { transform, .. } => Some(transform.as_coeffs()[4]),
            _ => None,
        })
        .expect("at least one Fill draw present")
}

#[cfg(feature = "svg")]
#[test]
fn svg_node_two_level_pivot_extraction_and_assembly() {
    let svg = r##"<svg xmlns="http://www.w3.org/2000/svg" width="200" height="100" viewBox="0 0 200 100">
  <rect id="left" x="10" y="20" width="40" height="60" fill="#ff0000"/>
  <rect id="right" x="150" y="20" width="40" height="60" fill="#0000ff"/>
</svg>"##;

    let parsed = parse_svg_node(svg, "right").expect("parse right SVG node");
    assert!(!parsed.paths.is_empty(), "node should extract at least one path");
    // Document center is (100, 50), right rect center is (170, 50) -> offset is (+70, 0).
    assert!(
        (parsed.part_offset[0] - 70.0).abs() < 1e-2,
        "expected part_offset.x ~ 70, got {}",
        parsed.part_offset[0]
    );
    assert!(
        parsed.part_offset[1].abs() < 1e-2,
        "expected part_offset.y ~ 0, got {}",
        parsed.part_offset[1]
    );

    // Ensure re-declaring an Svg `node:` actor at a later keyframe never double-offsets it.
    let mut cache = AssetCache::new();
    cache.insert_svg_source("assembly.svg", svg).expect("insert inline SVG");

    let source = r##"
config { canvas_size: (400, 300), duration: 2s }
#0s
arm: Svg, source: "assembly.svg", node: "right", at: (0, 0)
#1s
arm: Svg, source: "assembly.svg", node: "right"
"##;
    let tl = build_with_cache(source, cache);
    let dims = SceneDimensions {
        width: 400,
        height: 300,
    };
    let x0 = first_fill_translation_x(&tl.evaluate(0.0, dims));
    let x1 = first_fill_translation_x(&tl.evaluate(1.0, dims));
    assert!((x0 - 70.0).abs() < 1.0, "t=0 expected x ~ 70, got {x0}");
    assert!(
        (x1 - x0).abs() < 1e-2,
        "re-declaration must not double-offset: t=0 x={x0}, t=1 x={x1}"
    );
}

#[test]
fn space3d_npr_properties_and_audio_band_callable() {
    let mut cache = AssetCache::new();
    let spectrum_json = r#"{"fps":60,"frames":[[0.2,0.5,0.8],[0.6,0.3,0.4],[1.0,0.1,0.0]]}"#;
    cache
        .insert_audio_spectrum_json("beat.wav", spectrum_json)
        .expect("insert spectrum JSON");

    let source = r##"
config { canvas_size: (400, 300), duration: 1s }
track: Audio, source: "beat.wav"
#0s
stage: Space3D, at: (200, 150), view: ortho(35deg, 25deg), silhouette_stroke: #112233, silhouette_width: 2.5, crease: 42.0deg {
    box: Box3D((40, 40, 40)), xyz: (0, 0, 0), color: #38bdf8, opacity: audio_band(track, "bass")
}
"##;
    let tl = build_with_cache(source, cache);
    let dims = SceneDimensions {
        width: 400,
        height: 300,
    };
    tl.set_gpu_spatial(true);
    let scene = tl.evaluate(0.0, dims);
    let spatial = scene
        .draws()
        .iter()
        .find_map(|d| match d {
            Draw::Spatial { layer, .. } => Some(layer),
            _ => None,
        })
        .expect("Space3D spatial draw present");

    assert!((spatial.npr.width - 2.5).abs() < 1e-4, "width={}", spatial.npr.width);
    assert!(
        (spatial.npr.crease - 42.0_f32.to_radians()).abs() < 1e-4,
        "crease={}",
        spatial.npr.crease
    );
    let expected = [
        0x11 as f32 / 255.0,
        0x22 as f32 / 255.0,
        0x33 as f32 / 255.0,
        1.0,
    ];
    for (i, &exp) in expected.iter().enumerate() {
        assert!(
            (spatial.npr.stroke[i] - exp).abs() < 0.02,
            "stroke[{i}]: got {}, expected {exp}",
            spatial.npr.stroke[i],
        );
    }
    let alpha = spatial.patches.first().map(|p| p.color[3]).unwrap_or(-1.0);
    assert!((alpha - 0.2).abs() < 1e-2, "expected bass band at t=0 to be ~0.2, got {alpha}");
}
