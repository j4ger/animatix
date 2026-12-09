//! Backwards-compatibility regression tests for pre-PRD AMX syntax and
//! semantic equivalence against migrated showcase scenes.

use std::path::Path;

// These three items are only needed by the `image-decode`-gated test below.
#[cfg(feature = "image-decode")]
use animatix_syntax::diagnostics::DiagnosticSeverity;
#[cfg(feature = "image-decode")]
use animatix_syntax::module::{ModuleGraph, SourceAccess};

use super::support::{build_clean, text_at};
use super::*;
use crate::timeline::{Timeline, Value};

fn read_view_num(timeline: &Timeline, label: &str, field: &str, ms: u64) -> f64 {
    let id = timeline.world.get_id(label).unwrap_or_else(|| panic!("no actor '{label}'"));
    let proj = timeline.world.geometry(id).projection.as_ref().expect("Space3D projection");
    match proj.read(field, ms) {
        Some(Value::Num(v)) => v,
        other => panic!("expected Num for {label}.{field} at {ms}ms, got {other:?}"),
    }
}

fn color_at(timeline: &Timeline, label: &str, ms: u64) -> [f32; 4] {
    let id = timeline.world.get_id(label).unwrap_or_else(|| panic!("no actor '{label}'"));
    timeline.world.style(id).color.get(ms, [0.0; 4])
}

fn opacity_at(timeline: &Timeline, label: &str, ms: u64) -> f32 {
    let id = timeline.world.get_id(label).unwrap_or_else(|| panic!("no actor '{label}'"));
    timeline.world.style(id).opacity.get(ms, 1.0)
}

/// Only the `image-decode`-gated test below measures `size`.
#[cfg(feature = "image-decode")]
fn size_at(timeline: &Timeline, label: &str, ms: u64) -> [f32; 2] {
    let id = timeline.world.get_id(label).unwrap_or_else(|| panic!("no actor '{label}'"));
    timeline.world.geometry(id).size.get(ms, [0.0; 2])
}

fn repo_scene_source(rel_path: &str) -> String {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..").join(rel_path);
    std::fs::read_to_string(&path)
        .unwrap_or_else(|e| panic!("failed to read {}: {e}", path.display()))
}

/// needs the `image-decode` feature: it writes real PNGs through the `image` crate
#[cfg(feature = "image-decode")]
#[test]
fn legacy_syntax_forms_and_shadowed_builtins_build_cleanly() {
    let temp = crate::test_support::temp_dir("prd-legacy-compat");
    let assets_dir = temp.path().join("assets");
    std::fs::create_dir_all(&assets_dir).unwrap();
    let png_a = assets_dir.join("a.png");
    let png_b = assets_dir.join("b.png");
    let svg_c = assets_dir.join("c.svg");
    let svg_d = assets_dir.join("d.svg");
    let rgba = ::image::RgbaImage::from_raw(4, 4, vec![255; 64]).unwrap();
    rgba.save(&png_a).unwrap();
    rgba.save(&png_b).unwrap();
    let svg_body = r#"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24"><rect x="0" y="0" width="24" height="24"/></svg>"#;
    std::fs::write(&svg_c, svg_body).unwrap();
    std::fs::write(&svg_d, svg_body).unwrap();

    let source = r#"
config { canvas_size: (800, 450), duration: 4 }

let w = scene_width
let h = scene_height
let center = (w / 2, h / 2)
let readout_val = 7.25

title: Text, at: center + (0, -90), text: "Legacy Title", color: hex_color("ffffff")

#0s
  scene.background_color = hex_color("152a31")
  orb_size: Ellipse, at: center, size: (80, 60), color: hex_color("f9b980")
  orb_extent: Ellipse, at: (160, 120), extent: (40, 20), color: hex_color("c4d2df")
  caption: Text, at: (400, 360), text: format("Value: {:.1}", readout_val)
  stage: Space3D, at: center, view: ortho(azimuth_deg: 0, pitch_deg: 0) {
    cube: Box3D, size: (30, 30, 30), color: hex_color("a1d8cb")
  }
  img_src: Image, src: "assets/a.png", at: (80, 80)
  img_url: Image, url: "assets/b.png", at: (80, 160)
  svg_src: Svg, src: "assets/c.svg", at: (720, 80)
  svg_url: Svg, url: "assets/d.svg", at: (720, 160)

#1s
  fade_in(target: title, duration: 1s, ease: ease_out)
  orb_size.at = center + (120, 0) [1s, ease: ease_in_out]
  orb_extent.opacity = 0.5 [500ms]
  img_src.opacity = 0.8 [200ms]
  img_url.opacity = 0.8 [200ms]
  svg_src.opacity = 0.8 [200ms]
  svg_url.opacity = 0.8 [200ms]

#1500ms
  caption.text = format("Next: {:.1}", readout_val + 1)

#+0.5s
  stage.view = ortho(azimuth_deg: 45, pitch_deg: 30) [1s, ease: ease_in_out]
"#;

    let mut graph = ModuleGraph::new().with_source_access(SourceAccess::SourcesOnly);
    let entry = temp.path().join("main.amx");
    let (_, resolved) = crate::resource_paths::load(&mut graph, &entry, Some(source), None)
        .expect("resource_paths::load");
    let expanded = resolved.expand_components().expect("expand");
    let report = Timeline::build_with_options(
        &expanded.statements,
        &resolved.namespaces,
        crate::timeline::BuildOptions::default()
            .with_function_context(&resolved.function_context)
            .with_expanded(&expanded),
    );
    assert!(
        report
            .diagnostics
            .iter()
            .all(|d| matches!(d.severity, DiagnosticSeverity::Hint)),
        "expected no errors or warnings for legacy syntax, got: {:?}",
        report.diagnostics
    );

    let tl = report.output;
    assert_eq!(tl.canvas_size, Some((800, 450)));
    assert!((tl.playback_duration_seconds() - 4.0).abs() < 1e-6);

    // Shadowed `center` equals (400, 225) at t=0 and tweens to (520, 225) at t=2s.
    let orb_t0 = tl.resolve_actor_world_position("orb_size", 0, [800.0, 450.0]).unwrap();
    let orb_t2 = tl.resolve_actor_world_position("orb_size", 2000, [800.0, 450.0]).unwrap();
    assert!((orb_t0[0] - 400.0).abs() < 1e-3 && (orb_t0[1] - 225.0).abs() < 1e-3);
    assert!((orb_t2[0] - 520.0).abs() < 1e-3 && (orb_t2[1] - 225.0).abs() < 1e-3);

    // Half-extents for Ellipse size vs extent alias.
    assert_eq!(size_at(&tl, "orb_size", 0), [40.0, 30.0]);
    assert_eq!(size_at(&tl, "orb_extent", 0), [20.0, 10.0]);

    // Pre-keyframe title starts hidden and reveals with fade_in(ease: ease_out).
    assert!((opacity_at(&tl, "title", 0) - 0.0).abs() < 1e-4);
    assert!((opacity_at(&tl, "title", 2000) - 1.0).abs() < 1e-4);

    // #1500ms formatting and #+0.5s relative-previous offset at 2000ms -> 3000ms.
    assert_eq!(text_at(&tl, "caption", 0), "Value: 7.2");
    assert_eq!(text_at(&tl, "caption", 1500), "Next: 8.2");
    assert!((read_view_num(&tl, "stage", "view.pitch_deg", 2000) - 0.0).abs() < 1e-3);
    assert!((read_view_num(&tl, "stage", "view.pitch_deg", 3000) - 30.0).abs() < 1e-3);

    // Both `src` and `url` load asset paths cleanly.
    assert_eq!(
        tl.asset_cache().assets_for("img_src").collect::<Vec<_>>(),
        vec![&png_a.display().to_string()]
    );
    assert_eq!(
        tl.asset_cache().assets_for("img_url").collect::<Vec<_>>(),
        vec![&png_b.display().to_string()]
    );
    assert_eq!(
        tl.asset_cache().assets_for("svg_src").collect::<Vec<_>>(),
        vec![&svg_c.display().to_string()]
    );
    assert_eq!(
        tl.asset_cache().assets_for("svg_url").collect::<Vec<_>>(),
        vec![&svg_d.display().to_string()]
    );
}

#[test]
fn first_move_legacy_and_migrated_have_equivalent_frames() {
    let legacy_source = r#"
// First lesson: declare a shape, then animate one property at a # time marker.
config { style: "compact", colorscheme: "editorial-dark", canvas_size: (1280, 720), duration: 3 }

let track_half = (280, 0)
let start = (scene_width / 2, scene_height / 2) - track_half
let end = (scene_width / 2, scene_height / 2) + track_half

#0s
  track: Line, from: start, to: end, stroke: text.muted, stroke_width: 2
  dot: Ellipse, at: start, size: (88, 88), color: accent.primary

#0.5s
  dot.at = end [1.5s, ease: ease_in_out]
"#;
    let migrated_source = repo_scene_source("web/content/scenes/first-move.amx");

    let legacy = build_clean(legacy_source);
    let migrated = build_clean(&migrated_source);

    assert_eq!(legacy.canvas_size, Some((1280, 720)));
    assert_eq!(migrated.canvas_size, legacy.canvas_size);
    assert!((legacy.playback_duration_seconds() - 3.0).abs() < 1e-6);
    assert!((migrated.playback_duration_seconds() - 3.0).abs() < 1e-6);

    let dims = [1280.0, 720.0];
    for ms in [0, 500, 1250, 2000, 3000] {
        let lp = legacy.resolve_actor_world_position("dot", ms, dims).expect("legacy dot pos");
        let mp = migrated
            .resolve_actor_world_position("dot", ms, dims)
            .expect("migrated dot pos");
        assert!(
            (lp[0] - mp[0]).abs() < 1e-3 && (lp[1] - mp[1]).abs() < 1e-3,
            "dot position mismatch at {ms}ms: legacy={lp:?} vs migrated={mp:?}"
        );

        let lc = color_at(&legacy, "dot", ms);
        let mc = color_at(&migrated, "dot", ms);
        for ch in 0..4 {
            assert!(
                (lc[ch] - mc[ch]).abs() < 1e-3,
                "dot color channel {ch} mismatch at {ms}ms: legacy={lc:?} vs migrated={mc:?}"
            );
        }
    }
}

#[test]
fn orbit_a_coil_legacy_and_migrated_have_equivalent_frames() {
    let legacy_source = r#"
config { canvas_size: (640, 360), duration: 5 }
let pitch = 90
let helix = (u) => (83*cos(u), 83*sin(u), 15*u - 70)

#0s
  scene.background_color = hex_color("202c39")
  coil: Space3D, anchor: scene.center, view: ortho(azimuth_deg: 0, pitch_deg: 0) {
    wire: Tube, func: helix, t_domain: (0, 3*tau/2), radius: 5, color: hex_color("f9b980")
  }
  angle: Text, at: (50%, 85%), text: format("View elevation  {}°", pitch), font_size: 22, color: hex_color("c4d2df"), opacity: 0
#0.7s
  coil.view = ortho(azimuth_deg: 0, pitch_deg: pitch * 0.36) [0.85s, ease: ease_in_out]
#2.15s
  coil.view = ortho(azimuth_deg: 0, pitch_deg: pitch) [0.95s, ease: ease_in_out]
#3.1s
  angle.opacity = 1 [0.3s, ease: ease_in_out]
"#;
    let migrated_source = repo_scene_source("web/content/scenes/orbit-a-coil.amx");

    let legacy = build_clean(legacy_source);
    let migrated = build_clean(&migrated_source);

    assert_eq!(legacy.canvas_size, Some((640, 360)));
    assert_eq!(migrated.canvas_size, legacy.canvas_size);
    assert!((legacy.playback_duration_seconds() - 5.0).abs() < 1e-6);
    assert!((migrated.playback_duration_seconds() - 5.0).abs() < 1e-6);

    let lbg = legacy.background_color.evaluate(0);
    let mbg = migrated.background_color.evaluate(0);
    for ch in 0..4 {
        assert!((lbg[ch] - mbg[ch]).abs() < 1e-3);
    }

    for ms in [0, 700, 1125, 2150, 3100, 3400, 5000] {
        let lp = read_view_num(&legacy, "coil", "view.pitch_deg", ms);
        let mp = read_view_num(&migrated, "coil", "view.pitch_deg", ms);
        assert!(
            (lp - mp).abs() < 1e-3,
            "coil pitch mismatch at {ms}ms: legacy={lp} vs migrated={mp}"
        );

        let la = read_view_num(&legacy, "coil", "view.azimuth_deg", ms);
        let ma = read_view_num(&migrated, "coil", "view.azimuth_deg", ms);
        assert!(
            (la - ma).abs() < 1e-3,
            "coil azimuth mismatch at {ms}ms: legacy={la} vs migrated={ma}"
        );

        let lo = opacity_at(&legacy, "angle", ms);
        let mo = opacity_at(&migrated, "angle", ms);
        assert!(
            (lo - mo).abs() < 1e-3,
            "angle opacity mismatch at {ms}ms: legacy={lo} vs migrated={mo}"
        );

        assert_eq!(
            text_at(&legacy, "angle", ms),
            text_at(&migrated, "angle", ms),
            "angle text mismatch at {ms}ms"
        );
    }
}
