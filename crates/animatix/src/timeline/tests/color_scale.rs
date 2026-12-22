use super::support::build;
use super::*;
use crate::diagnostics::DiagnosticCode;
use crate::primitives::RenderCommand;
use crate::primitives::colorbar::compute_colorbar_ticks;
use crate::renderer::types::{GradientShape, GradientSpace};
use crate::scene::{Draw, DrawBrush};
use crate::timeline::plot::color_palettes::{
    ColorPalette, PaletteKind, lerp_oklab, oklab_to_srgb, srgb_to_oklab,
};
use crate::timeline::plot::{ColorDomainSpec, resolve_domain};

fn build_with_diagnostics(source: &str) -> (Timeline, Vec<crate::diagnostics::Diagnostic>) {
    let report = build(source);
    (report.output, report.diagnostics)
}

fn find_entity_id(tl: &Timeline, path: &str) -> Option<EntityId> {
    if let Some(id) = tl.world.get_id(path) {
        return Some(id);
    }
    let segments: Vec<&str> = path.split('.').collect();
    tl.world.resolve_path(&segments).and_then(|s| tl.world.get_id(&s))
}

fn item_commands_at(tl: &Timeline, label: &str, time_s: f64) -> Vec<RenderCommand> {
    let mut filter_backend = None;
    let program = tl.evaluate_program_with_debug(
        time_s,
        SceneDimensions {
            width: 640,
            height: 360,
        },
        DebugRenderOptions::default(),
        &mut filter_backend,
    );
    program
        .items
        .into_iter()
        .find(|i| i.label == label)
        .unwrap_or_else(|| panic!("no rendered SceneItem for '{label}' at {time_s}s"))
        .commands
}

fn item_paths_at(tl: &Timeline, label: &str, time_s: f64) -> Vec<VelloPath> {
    item_commands_at(tl, label, time_s)
        .into_iter()
        .flat_map(|cmd| match cmd {
            RenderCommand::Paths { paths } => paths,
            _ => Vec::new(),
        })
        .collect()
}

#[test]
fn oklab_roundtrip_and_interpolation_are_accurate() {
    let samples = [
        [0.0, 0.0, 0.0],
        [1.0, 1.0, 1.0],
        [0.267, 0.004, 0.329],
        [0.129, 0.569, 0.549],
        [0.993, 0.906, 0.144],
        [0.85, 0.2, 0.15],
    ];
    for rgb in samples {
        let lab = srgb_to_oklab(rgb);
        let back = oklab_to_srgb(lab);
        for c in 0..3 {
            assert!((rgb[c] - back[c]).abs() < 1e-4, "roundtrip mismatch on {rgb:?}: got {back:?}");
        }
    }
    let mid = lerp_oklab([0.0, 0.0, 1.0, 1.0], [1.0, 1.0, 0.0, 1.0], 0.5);
    assert!(mid[3] > 0.99);
    // OKLab midpoint between blue and yellow stays bright and does not collapse to mud.
    assert!(mid[0] > 0.3 && mid[1] > 0.3);
}

#[test]
fn builtin_sequential_and_diverging_palettes_and_reversals() {
    let sequential = [
        "viridis",
        "plasma",
        "magma",
        "inferno",
        "cividis",
        "turbo",
        "grayscale",
        "greyscale",
    ];
    for name in sequential {
        let pal = ColorPalette::from_name(name).unwrap_or_else(|| panic!("missing {name}"));
        assert_eq!(pal.kind, PaletteKind::Sequential);
        assert!(!pal.is_diverging());

        let rev_name = format!("{name}_r");
        let rev =
            ColorPalette::from_name(&rev_name).unwrap_or_else(|| panic!("missing {rev_name}"));
        assert_eq!(rev.kind, PaletteKind::Sequential);
        let a0 = pal.sample(0.0);
        let a1 = pal.sample(1.0);
        let r0 = rev.sample(0.0);
        let r1 = rev.sample(1.0);
        for c in 0..3 {
            assert!((a0[c] - r1[c]).abs() < 1e-4, "{name}_r start mismatch");
            assert!((a1[c] - r0[c]).abs() < 1e-4, "{name}_r end mismatch");
        }
    }

    let diverging = ["coolwarm", "rdbu", "piyg", "spectral"];
    for name in diverging {
        let pal = ColorPalette::from_name(name).unwrap_or_else(|| panic!("missing {name}"));
        assert_eq!(pal.kind, PaletteKind::Diverging);
        assert!(pal.is_diverging());

        let rev = ColorPalette::from_name(&format!("{name}_r")).expect("reversed diverging");
        assert!(rev.is_diverging());
        let a0 = pal.sample(0.0);
        let r1 = rev.sample(1.0);
        for c in 0..3 {
            assert!((a0[c] - r1[c]).abs() < 1e-4, "{name}_r reversal mismatch");
        }
    }

    assert!(ColorPalette::from_name("not_a_palette").is_none());
}

#[test]
fn custom_palette_stop_lists_and_weighted_stop_tuples_work() {
    let src = r#"
h1: Heatmap, func: (x, y) => x, x_domain: (0, 1), y_domain: (0, 1), resolution: 4,
    palette: {#112233, #eeddcc}
h2: Heatmap, func: (x, y) => x, x_domain: (0, 1), y_domain: (0, 1), resolution: 4,
    palette: {(0.0, #000000), (0.25, #ff0000), (1.0, #ffffff)}
"#;
    let (tl, diags) = build_with_diagnostics(src);
    assert!(
        diags.iter().all(|d| d.code != DiagnosticCode::InvalidPropertyValue),
        "unexpected invalid value diagnostics: {diags:?}"
    );
    let h1_id = find_entity_id(&tl, "h1").expect("h1");
    let s1 = tl.resolve_color_scale_for(h1_id, 0, None).expect("h1 scale");
    let low = s1.palette.sample(0.0);
    let high = s1.palette.sample(1.0);
    assert!((low[0] - 0x11 as f32 / 255.0).abs() < 0.02);
    assert!((high[0] - 0xee as f32 / 255.0).abs() < 0.02);

    let h2_id = find_entity_id(&tl, "h2").expect("h2");
    let s2 = tl.resolve_color_scale_for(h2_id, 0, None).expect("h2 scale");
    let at_quarter = s2.palette.sample(0.25);
    assert!(at_quarter[0] > 0.95 && at_quarter[1] < 0.05 && at_quarter[2] < 0.05);
}

#[test]
fn legacy_plots_without_palette_preserve_default_behavior() {
    let src = r#"
h: Heatmap, func: (x, y) => x + y, x_domain: (-1, 1), y_domain: (-1, 1), resolution: 4, color: #ff0000
c: ContourSet, func: (x, y) => x^2 + y^2, levels: {0.5, 1.0}, x_domain: (-2, 2), y_domain: (-2, 2), resolution: 8, stroke: #00ff00
v: VectorField, func: (x, y) => (x, y), x_domain: (-1, 1), y_domain: (-1, 1), density: 4, stroke: #0000ff
"#;
    let tl = build_timeline(src);
    for name in ["h", "c", "v"] {
        let id = find_entity_id(&tl, name).expect(name);
        assert!(
            tl.resolve_color_scale_for(id, 0, None).is_none(),
            "legacy plot {name} should not activate scientific color scale when palette is omitted"
        );
    }
    // Legacy VectorField emits a single combined VelloPath.
    assert_eq!(item_paths_at(&tl, "v", 0.0).len(), 1);
}

#[test]
fn color_domain_auto_symmetric_and_fixed_resolution() {
    // Diverging auto-centers zero-crossing data to [-max_abs, max_abs].
    assert_eq!(resolve_domain(ColorDomainSpec::Auto, Some([-2.0, 5.0]), true), [-5.0, 5.0]);
    // Diverging does not force zero-centering when data is strictly positive.
    assert_eq!(resolve_domain(ColorDomainSpec::Auto, Some([1.0, 5.0]), true), [1.0, 5.0]);
    // Explicit symmetric always centers around zero.
    assert_eq!(resolve_domain(ColorDomainSpec::Symmetric, Some([1.0, 4.0]), false), [-4.0, 4.0]);
    // Fixed overrides sampled range.
    assert_eq!(
        resolve_domain(ColorDomainSpec::Fixed([-10.0, 20.0]), Some([0.0, 1.0]), true),
        [-10.0, 20.0]
    );

    let src = r#"
h_div: Heatmap, func: (x, y) => x, x_domain: (-1, 3), y_domain: (0, 1), resolution: 4, palette: "coolwarm"
h_sym: Heatmap, func: (x, y) => x, x_domain: (1, 3), y_domain: (0, 1), resolution: 4, palette: "viridis", color_domain: "symmetric"
h_fix: Heatmap, func: (x, y) => x, x_domain: (-1, 3), y_domain: (0, 1), resolution: 4, palette: "viridis", color_domain: (-10, 10)
"#;
    let tl = build_timeline(src);
    let div_scale = tl
        .resolve_color_scale_for(find_entity_id(&tl, "h_div").unwrap(), 0, None)
        .unwrap();
    assert!(div_scale.is_diverging);
    assert!((div_scale.domain[0] + div_scale.domain[1]).abs() < 1e-6);
    assert!(div_scale.domain[1] > 2.0);

    let sym_scale = tl
        .resolve_color_scale_for(find_entity_id(&tl, "h_sym").unwrap(), 0, None)
        .unwrap();
    assert!((sym_scale.domain[0] + sym_scale.domain[1]).abs() < 1e-6);

    let fix_scale = tl
        .resolve_color_scale_for(find_entity_id(&tl, "h_fix").unwrap(), 0, None)
        .unwrap();
    assert_eq!(fix_scale.domain, [-10.0, 10.0]);
}

#[test]
fn out_of_range_clamp_vs_mask_and_invalid_property_diagnostics() {
    let src = r#"
h_clamp: Heatmap, func: (x, y) => x, x_domain: (0, 4), y_domain: (0, 1), resolution: 4,
    palette: "viridis", color_domain: (1, 3), out_of_range: "clamp"
h_mask: Heatmap, func: (x, y) => x, x_domain: (0, 4), y_domain: (0, 1), resolution: 4,
    palette: "viridis", color_domain: (1, 3), out_of_range: "mask"
h_omit: Heatmap, func: (x, y) => x, x_domain: (0, 4), y_domain: (0, 1), resolution: 4,
    palette: "viridis", color_domain: (1, 3), out_of_range: "omit"
c_mask: ContourSet, func: (x, y) => x^2 + y^2, levels: {0.25, 1.0, 3.0},
    x_domain: (-2, 2), y_domain: (-2, 2), resolution: 12,
    palette: "plasma", color_domain: (0.5, 2.0), out_of_range: "mask"
v_mask: VectorField, func: (x, y) => (x, 0), x_domain: (0, 4), y_domain: (0, 1), density: 4,
    palette: "magma", color_domain: (1, 3), out_of_range: "mask"
"#;
    let tl = build_timeline(src);

    // 4x4 grid = 16 cells when clamped; x in {0.5, 1.5, 2.5, 3.5} -> only 2 columns in [1, 3] = 8 cells when masked.
    assert_eq!(item_paths_at(&tl, "h_clamp", 0.0).len(), 16);
    assert_eq!(item_paths_at(&tl, "h_mask", 0.0).len(), 8);
    assert_eq!(item_paths_at(&tl, "h_omit", 0.0).len(), 8);
    // Only level 1.0 falls inside [0.5, 2.0].
    assert_eq!(item_paths_at(&tl, "c_mask", 0.0).len(), 1);
    // 2 middle columns out of 4x4 = 8 arrows.
    assert_eq!(item_paths_at(&tl, "v_mask", 0.0).len(), 8);

    // Invalid names emit InvalidPropertyValue warnings.
    let bad_src = r#"
bad: Heatmap, func: (x, y) => x, x_domain: (0, 1), y_domain: (0, 1), resolution: 4,
    palette: "rainbow_bogus", color_domain: "bogus_mode", out_of_range: "explode"
cb: Colorbar, target: missing_actor, orientation: "diagonal"
"#;
    let (_, diags) = build_with_diagnostics(bad_src);
    let invalid_subjects: Vec<Option<&str>> = diags
        .iter()
        .filter(|d| d.code == DiagnosticCode::InvalidPropertyValue)
        .map(|d| d.location.subject.as_deref())
        .collect();
    assert!(invalid_subjects.contains(&Some("bad.palette")), "{diags:?}");
    assert!(invalid_subjects.contains(&Some("bad.color_domain")), "{diags:?}");
    assert!(invalid_subjects.contains(&Some("bad.out_of_range")), "{diags:?}");
    assert!(invalid_subjects.contains(&Some("cb.orientation")), "{diags:?}");
    assert!(invalid_subjects.contains(&Some("cb.target")), "{diags:?}");
}

#[test]
fn graph_shared_scale_unifies_domains_and_respects_child_overrides() {
    let src = r#"
g: Graph, x_domain: (0, 2), y_domain: (0, 2), size: (300, 300), palette: "viridis" {
    heat: Heatmap, func: (x, y) => x, resolution: 4
    cont: ContourSet, func: (x, y) => x + y, levels: {0.0, 5.0, 10.0}, resolution: 8
    indep: Heatmap, func: (x, y) => x * 100.0, resolution: 4, palette: "plasma", color_domain: (0, 50)
}
"#;
    let tl = build_timeline(src);
    let g_id = find_entity_id(&tl, "g").unwrap();
    let heat_id = find_entity_id(&tl, "g.heat").unwrap();
    let cont_id = find_entity_id(&tl, "g.cont").unwrap();
    let indep_id = find_entity_id(&tl, "g.indep").unwrap();

    let g_scale = tl.resolve_color_scale_for(g_id, 0, None).unwrap();
    let heat_scale = tl.resolve_color_scale_for(heat_id, 0, None).unwrap();
    let cont_scale = tl.resolve_color_scale_for(cont_id, 0, None).unwrap();
    let indep_scale = tl.resolve_color_scale_for(indep_id, 0, None).unwrap();

    // Participating children (heat and cont) unify to [0.0, 10.0] (cont's max 10.0 extends heat's [0.25, 1.75]).
    assert_eq!(g_scale.domain, [0.0, 10.0]);
    assert_eq!(heat_scale.domain, g_scale.domain);
    assert_eq!(cont_scale.domain, g_scale.domain);
    assert_eq!(heat_scale.palette, ColorPalette::from_name("viridis").unwrap());

    // Independent child keeps its own palette and fixed domain and does not pollute the Graph's unified domain.
    assert_eq!(indep_scale.palette, ColorPalette::from_name("plasma").unwrap());
    assert_eq!(indep_scale.domain, [0.0, 50.0]);
}

#[test]
fn colorbar_ticks_guarantee_zero_on_diverging_scales() {
    let div_ticks = compute_colorbar_ticks([-3.0, 3.0], 4, true);
    assert!(
        div_ticks.iter().any(|&v| v.abs() < 1e-9),
        "diverging ticks must include 0.0: {div_ticks:?}"
    );
    let asym_div_ticks = compute_colorbar_ticks([-1.0, 3.0], 3, true);
    assert!(
        asym_div_ticks.iter().any(|&v| v.abs() < 1e-9),
        "zero-crossing diverging ticks must include 0.0: {asym_div_ticks:?}"
    );
    let seq_ticks = compute_colorbar_ticks([0.0, 10.0], 5, false);
    assert!(seq_ticks.len() >= 2);
}

#[test]
fn colorbar_orientation_gradient_labels_and_live_target_sync() {
    let src = r#"
g: Graph, x_domain: (0, 2), y_domain: (0, 2), size: (240, 240), palette: "coolwarm" {
    heat: Heatmap, func: (x, y) => x - 1.0, resolution: 4
}
cb_v: Colorbar, target: g.heat, orientation: "vertical", title: "Temp", unit: "K", tick_count: 5
cb_h: Colorbar, target: g, orientation: "horizontal", title: "Flux", tick_count: 5

#1s
g.heat.func = (x, y) => (x - 1.0) * 4.0 [1s]
g.color_domain = (-10, 10) [1s]
g.palette = "plasma" [1s]
"#;
    let (tl, diags) = build_with_diagnostics(src);
    assert!(
        diags.iter().all(|d| d.code != DiagnosticCode::InvalidPropertyValue),
        "unexpected invalid diagnostics: {diags:?}"
    );

    let cb_v_cmds = item_commands_at(&tl, "cb_v", 0.0);
    let cb_h_cmds = item_commands_at(&tl, "cb_h", 0.0);

    let first_gradient = |cmds: &[RenderCommand]| {
        cmds.iter()
            .find_map(|c| match c {
                RenderCommand::Paths { paths } => {
                    paths.first().and_then(|p| p.fill_gradient.as_deref()).cloned()
                },
                _ => None,
            })
            .expect("colorbar gradient")
    };
    let text_cmd_count = |cmds: &[RenderCommand]| {
        cmds.iter().filter(|c| matches!(c, RenderCommand::Text { .. })).count()
    };

    let grad_v = first_gradient(&cb_v_cmds);
    assert_eq!(grad_v.space, GradientSpace::Oklab);
    assert_eq!(grad_v.shape, GradientShape::Linear { angle: 0.0 });
    assert!(grad_v.stops.len() >= 16);

    let grad_h = first_gradient(&cb_h_cmds);
    assert_eq!(grad_h.space, GradientSpace::Oklab);
    assert_eq!(grad_h.shape, GradientShape::Linear { angle: 90.0 });

    // Verify tick + title/unit text commands are produced.
    assert!(
        text_cmd_count(&cb_v_cmds) >= 2,
        "cb_v should emit tick and heading text commands"
    );
    assert!(
        text_cmd_count(&cb_h_cmds) >= 2,
        "cb_h should emit tick and heading text commands"
    );

    // Verify live target sync at t = 0ms vs t = 2000ms after func transition + keyframed domain/palette.
    let s0 = tl.resolve_target_color_scale("g.heat", 0, None).unwrap();
    assert!(s0.is_diverging);
    assert!(s0.domain[1] < 1.5);

    let s2 = tl.resolve_target_color_scale("g.heat", 2000, None).unwrap();
    assert_eq!(s2.palette, ColorPalette::from_name("plasma").unwrap());
    assert_eq!(s2.domain, [-10.0, 10.0]);

    // Evaluating at 2s should produce updated gradient stops matching plasma.
    let cb_v_2_cmds = item_commands_at(&tl, "cb_v", 2.0);
    let grad_v_2 = first_gradient(&cb_v_2_cmds);
    assert_ne!(grad_v.stops[0].color, grad_v_2.stops[0].color);
}

#[test]
fn heatmap_presentation_emits_single_nearest_neighbor_raster_draw_and_debug_keeps_paths() {
    let src = r#"
fn wave(x, y, phase) {
    return sin(x + phase) * cos(y)
}

#0s
h: Heatmap, func: (x, y) => wave(x, y, t), x_domain: (-3, 3), y_domain: (-3, 3),
    size: (320, 320), resolution: 24, palette: "coolwarm",
    color_domain: symmetric, out_of_range: clamp
"#;
    let tl = build_timeline(src);
    let dims = SceneDimensions {
        width: 640,
        height: 360,
    };

    // Presentation / normal evaluation emits 1 nearest-neighbor ImageBrush rect draw
    // (plus scene background if any), never 24*24 = 576 vector path draws.
    let scene = tl.evaluate(0.5, dims);
    let image_brushes: Vec<&peniko::ImageBrush> = scene
        .draws()
        .iter()
        .filter_map(|draw| match draw {
            Draw::FillRect {
                brush: DrawBrush::Complex(complex),
                ..
            } => match complex.as_ref() {
                peniko::Brush::Image(img) => Some(img),
                _ => None,
            },
            _ => None,
        })
        .collect();
    assert_eq!(
        image_brushes.len(),
        1,
        "Heatmap presentation frame must emit exactly 1 ImageBrush FillRect draw, got draws={:?}",
        scene.draws().len()
    );
    assert_eq!(image_brushes[0].sampler.quality, peniko::ImageQuality::Low);
    assert_eq!((image_brushes[0].image.width, image_brushes[0].image.height), (24, 24));

    // Debug SceneItem collection preserves per-cell VelloPaths for test/inspector parity.
    assert_eq!(item_paths_at(&tl, "h", 0.5).len(), 24 * 24);
}

#[test]
fn heatmap_raster_grid_and_shared_parametric_trails_use_fast_paths() {
    let dims = SceneDimensions {
        width: 1920,
        height: 1080,
    };

    // 1. 56x56 Heatmap renders as 1 nearest-neighbor ImageBrush draw.
    let sci_src = r#"
config { canvas: (1920, 1080), bg: #080c14, duration: 4.0 }
#0s
  field: Heatmap, at: (960, 540), size: (640, 640),
    x_domain: (-3, 3), y_domain: (-3, 3), resolution: 56,
    func: (x, y) => sin(x * 1.4 + t) * cos(y * 1.2 - 0.5 * t),
    palette: "viridis", color_domain: (-1, 1)
"#;
    let t_sci_build = std::time::Instant::now();
    let sci_tl = build_timeline(sci_src);
    let sci_build_ms = t_sci_build.elapsed().as_secs_f64() * 1000.0;

    let _warmup = sci_tl.evaluate(1.0, dims);
    let t_sci_frame = std::time::Instant::now();
    let mut last_draws = 0usize;
    let mut last_images = 0usize;
    for step in 0..8 {
        let scene = sci_tl.evaluate(0.5 + step as f64 * 0.25, dims);
        last_draws = scene.draws().len();
        last_images = scene
            .draws()
            .iter()
            .filter(|d| {
                matches!(
                    d,
                    Draw::FillRect {
                        brush: DrawBrush::Complex(b),
                        ..
                    } if matches!(b.as_ref(), peniko::Brush::Image(img) if img.sampler.quality == peniko::ImageQuality::Low && img.image.width == 56 && img.image.height == 56)
                )
            })
            .count();
    }
    let sci_frame_us = t_sci_frame.elapsed().as_secs_f64() * 1e6 / 8.0;
    assert_eq!(
        last_images, 1,
        "sci-color-field Heatmap must emit 1 56x56 Low-quality ImageBrush"
    );
    assert!(
        last_draws < 250,
        "sci-color-field total draws should drop from ~3,197 to <250, got {last_draws}"
    );

    // 2. 4 presampled trails (2 sibling pairs) share buffers & slice memos.
    let dp_src = r#"
config { canvas: (1920, 1080), bg: #080c14, duration: 6.0 }
let curve_a = (u) => (220 * sin(2.1 * u), 180 * cos(3.0 * u))
let curve_b = (u) => (220 * sin(2.1 * u + 0.05), 180 * cos(3.0 * u + 0.05))
#0s
  g: Graph, at: (960, 540), size: (760, 520), x_domain: (-260, 260), y_domain: (-220, 220) {
    trail_a_glow: PlotCurve, kind: parametric, func: curve_a, t_domain: (0, 6), resolution: 240,
      stroke: #38bdf844, stroke_width: 6.0, reveal: 0.0
    trail_a_core: PlotCurve, kind: parametric, func: curve_a, t_domain: (0, 6), resolution: 240,
      stroke: #38bdf8, stroke_width: 2.0, reveal: 0.0
    trail_b_glow: PlotCurve, kind: parametric, func: curve_b, t_domain: (0, 6), resolution: 240,
      stroke: #fbbf2444, stroke_width: 6.0, reveal: 0.0
    trail_b_core: PlotCurve, kind: parametric, func: curve_b, t_domain: (0, 6), resolution: 240,
      stroke: #fbbf24, stroke_width: 2.0, reveal: 0.0
  }
  always {
    let p = clamp(t / 6.0, 0.05, 1.0)
    g.trail_a_glow.reveal = p
    g.trail_a_core.reveal = p
    g.trail_b_glow.reveal = p
    g.trail_b_core.reveal = p
  }
"#;
    let t_dp_build = std::time::Instant::now();
    let dp_tl = build_timeline(dp_src);
    let dp_build_ms = t_dp_build.elapsed().as_secs_f64() * 1000.0;

    // First frame triggers presampling of the 4 parametric trails (sharing 2 unique buffers).
    let t_dp_first = std::time::Instant::now();
    let first_scene = dp_tl.evaluate(1.5, dims);
    let dp_first_ms = t_dp_first.elapsed().as_secs_f64() * 1000.0;
    assert!(!first_scene.draws().is_empty());

    let t_dp_frame = std::time::Instant::now();
    for step in 0..8 {
        let scene = dp_tl.evaluate(2.0 + step as f64 * 0.35, dims);
        assert!(!scene.draws().is_empty());
    }
    let dp_frame_us = t_dp_frame.elapsed().as_secs_f64() * 1e6 / 8.0;

    eprintln!(
        "[unoptimized-debug-timings] sci-color-field: build={sci_build_ms:.1}ms frame={sci_frame_us:.0}us draws={last_draws}; double-pendulum: build={dp_build_ms:.1}ms first_presample_frame={dp_first_ms:.1}ms steady_frame={dp_frame_us:.0}us"
    );
}

fn reference_map_rgba8(
    scale: &crate::timeline::plot::ResolvedColorScale,
    val: f64,
    alpha_mul: f32,
) -> Option<[u8; 4]> {
    let mapped = scale.map_value(val)?;
    let a = (mapped[3] * alpha_mul).clamp(0.0, 1.0);
    let c = peniko::Color::from_rgba8(
        (mapped[0].clamp(0.0, 1.0) * 255.0).round() as u8,
        (mapped[1].clamp(0.0, 1.0) * 255.0).round() as u8,
        (mapped[2].clamp(0.0, 1.0) * 255.0).round() as u8,
        (a * 255.0).round() as u8,
    )
    .to_rgba8();
    Some([c.r, c.g, c.b, c.a])
}

#[test]
fn lerp_oklab_short_circuits_equal_endpoints_without_roundtrip_drift() {
    let colors = [
        [0.0, 0.0, 0.0, 1.0],
        [1.0, 1.0, 1.0, 1.0],
        [68.0 / 255.0, 1.0 / 255.0, 84.0 / 255.0, 1.0],
        [13.0 / 255.0, 8.0 / 255.0, 135.0 / 255.0, 0.75],
        [0.37, 0.61, 0.19, 0.4],
    ];
    for c in colors {
        for t in [0.0_f32, 0.1, 0.25, 0.5, 0.75, 0.9, 1.0] {
            assert_eq!(lerp_oklab(c, c, t), c, "equal-endpoint drift for {c:?} at t={t}");
        }
    }
}

#[test]
fn color_scale_lut_continuous_palettes_within_one_lsb() {
    use crate::timeline::plot::{OutOfRangePolicy, ResolvedColorScale};

    let palettes = [
        ColorPalette::from_name("viridis").unwrap(),
        ColorPalette::from_name("plasma").unwrap(),
        ColorPalette::from_name("magma").unwrap(),
        ColorPalette::from_name("inferno").unwrap(),
        ColorPalette::from_name("cividis").unwrap(),
        ColorPalette::from_name("turbo").unwrap(),
        ColorPalette::from_name("grayscale").unwrap(),
        ColorPalette::from_name("coolwarm").unwrap(),
        ColorPalette::from_name("rdbu").unwrap(),
        ColorPalette::from_name("piyg").unwrap(),
        ColorPalette::from_name("spectral").unwrap(),
        ColorPalette::from_name("viridis_r").unwrap(),
        ColorPalette::from_colors(vec![
            [0.1, 0.2, 0.9, 0.2],
            [0.9, 0.4, 0.1, 0.8],
            [0.2, 0.95, 0.3, 1.0],
        ])
        .unwrap(),
    ];
    let domains: [[f64; 2]; 5] = [
        [0.0, 1.0],
        [-10.0, 42.5],
        [-1e308, 1e308],
        [10.0, -5.0],
        [1e308, -1e308],
    ];

    for palette in &palettes {
        for &domain in &domains {
            let scale = ResolvedColorScale {
                palette: palette.clone(),
                domain,
                out_of_range: OutOfRangePolicy::Clamp,
                is_diverging: palette.is_diverging(),
            };
            for alpha_mul in [0.0_f32, 0.5, 1.0] {
                let lut = scale.build_rgba8_lut(alpha_mul);
                assert!(!lut.is_discrete(), "continuous palette should not use discrete LUT");
                for step in 0..=257 {
                    let frac = step as f64 / 257.0;
                    let val = if (domain[1] - domain[0]).is_finite() {
                        domain[0] + (domain[1] - domain[0]) * frac
                    } else {
                        (domain[0] * 0.5 + (domain[1] * 0.5 - domain[0] * 0.5) * frac) * 2.0
                    };
                    let expected = reference_map_rgba8(&scale, val, alpha_mul).unwrap();
                    let actual = lut.map_value_rgba8(val).unwrap();
                    for ch in 0..4 {
                        let diff = expected[ch].abs_diff(actual[ch]);
                        assert!(
                            diff <= 1,
                            "LUT mismatch >1 LSB for palette={:?} domain={domain:?} alpha={alpha_mul} val={val}: expected={expected:?} actual={actual:?}",
                            palette.name
                        );
                    }
                }
            }
        }
    }
}

#[test]
fn color_scale_lut_edges_oob_nonfinite_and_degenerate_domains_exact() {
    use crate::timeline::plot::{OutOfRangePolicy, ResolvedColorScale};

    let palette = ColorPalette::from_name("coolwarm").unwrap();
    let cases: [([f64; 2], OutOfRangePolicy); 10] = [
        ([0.0, 10.0], OutOfRangePolicy::Clamp),
        ([0.0, 10.0], OutOfRangePolicy::Mask),
        ([-1e308, 1e308], OutOfRangePolicy::Clamp),
        ([-1e308, 1e308], OutOfRangePolicy::Mask),
        ([5.0, 5.0], OutOfRangePolicy::Clamp),
        ([5.0, 5.0], OutOfRangePolicy::Mask),
        ([1.0, 1.0 + f64::EPSILON * 0.5], OutOfRangePolicy::Clamp),
        ([1.0, 1.0 + f64::EPSILON * 0.5], OutOfRangePolicy::Mask),
        ([10.0, 0.0], OutOfRangePolicy::Clamp),
        ([10.0, 0.0], OutOfRangePolicy::Mask),
    ];

    for (domain, policy) in cases {
        let scale = ResolvedColorScale {
            palette: palette.clone(),
            domain,
            out_of_range: policy,
            is_diverging: true,
        };
        for alpha_mul in [0.0_f32, 0.5, 1.0] {
            let lut = scale.build_rgba8_lut(alpha_mul);
            let probes = [
                f64::NAN,
                f64::INFINITY,
                f64::NEG_INFINITY,
                -f64::MAX,
                f64::MAX,
                domain[0],
                domain[1],
                domain[0] - 1.0,
                domain[0] + 1.0,
                domain[1] - 1.0,
                domain[1] + 1.0,
                0.0,
                5.0,
            ];
            for val in probes {
                let expected = reference_map_rgba8(&scale, val, alpha_mul);
                let actual = lut.map_value_rgba8(val);
                let is_inverted_mask = domain[0] > domain[1] && policy == OutOfRangePolicy::Mask;
                let is_oob = (domain[0] <= domain[1] && (val < domain[0] || val > domain[1]))
                    || (domain[0] > domain[1] && (val > domain[0] || val < domain[1]));
                if !val.is_finite()
                    || val == domain[0]
                    || val == domain[1]
                    || (domain[1] - domain[0]).abs() <= f64::EPSILON
                    || is_inverted_mask
                    || is_oob
                {
                    assert_eq!(
                        actual, expected,
                        "exact mismatch for domain={domain:?} policy={policy:?} alpha={alpha_mul} val={val}"
                    );
                } else {
                    let e = expected.unwrap();
                    let a = actual.unwrap();
                    for ch in 0..4 {
                        assert!(e[ch].abs_diff(a[ch]) <= 1);
                    }
                }
            }
        }
    }
}

#[test]
fn color_scale_lut_discrete_palettes_exact_zero_boundary_drift() {
    use crate::timeline::plot::{OutOfRangePolicy, ResolvedColorScale};

    let c0 = [68.0 / 255.0, 1.0 / 255.0, 84.0 / 255.0, 1.0];
    let c1 = [33.0 / 255.0, 145.0 / 255.0, 140.0 / 255.0, 0.8];
    let c2 = [253.0 / 255.0, 231.0 / 255.0, 37.0 / 255.0, 1.0];
    let c3 = [220.0 / 255.0, 38.0 / 255.0, 127.0 / 255.0, 0.5];

    let palettes = [
        // Single-color constant palette
        ColorPalette::from_colors(vec![c0]).unwrap(),
        // 3-bin stepped palette with non-dyadic thresholds
        ColorPalette::from_weighted_stops(vec![
            (0.0, c0),
            (0.3, c0),
            (0.3, c1),
            (0.7, c1),
            (0.7, c2),
            (1.0, c2),
        ])
        .unwrap(),
        // 4-bin stepped palette with inset start/end stops
        ColorPalette::from_weighted_stops(vec![
            (0.15, c0),
            (0.33333334, c0),
            (0.33333334, c1),
            (0.6666667, c1),
            (0.6666667, c2),
            (0.85, c2),
            (0.85, c3),
            (0.95, c3),
        ])
        .unwrap(),
        // Jump at t = 0.0
        ColorPalette::from_weighted_stops(vec![(0.0, c0), (0.0, c1), (1.0, c1)]).unwrap(),
        // Jump at t = 1.0
        ColorPalette::from_weighted_stops(vec![(0.0, c0), (1.0, c0), (1.0, c1)]).unwrap(),
    ];

    let domains = [[0.0, 1.0], [-20.0, 80.0], [-1e308, 1e308], [10.0, 0.0]];

    for palette in &palettes {
        for &domain in &domains {
            for policy in [OutOfRangePolicy::Clamp, OutOfRangePolicy::Mask] {
                let scale = ResolvedColorScale {
                    palette: palette.clone(),
                    domain,
                    out_of_range: policy,
                    is_diverging: false,
                };
                for alpha_mul in [0.0_f32, 0.5, 1.0] {
                    let lut = scale.build_rgba8_lut(alpha_mul);
                    assert!(lut.is_discrete(), "stepped palette must select LutBacking::Discrete");

                    // Probe dense grid + tight epsilons around every stop boundary.
                    let mut ts: Vec<f64> = (0..=200).map(|i| i as f64 / 200.0).collect();
                    for stop in &palette.stops {
                        let b = f64::from(stop.offset);
                        ts.extend([
                            (b - 1e-5).clamp(0.0, 1.0),
                            (b - 1e-7).clamp(0.0, 1.0),
                            b,
                            (b + 1e-7).clamp(0.0, 1.0),
                            (b + 1e-5).clamp(0.0, 1.0),
                        ]);
                    }
                    for t in ts {
                        let val = if (domain[1] - domain[0]).is_finite() {
                            domain[0] + (domain[1] - domain[0]) * t
                        } else {
                            (domain[0] * 0.5 + (domain[1] * 0.5 - domain[0] * 0.5) * t) * 2.0
                        };
                        let expected = reference_map_rgba8(&scale, val, alpha_mul);
                        let actual = lut.map_value_rgba8(val);
                        assert_eq!(
                            actual, expected,
                            "discrete LUT drift at t={t} val={val} domain={domain:?} policy={policy:?} alpha={alpha_mul}"
                        );
                    }
                }
            }
        }
    }
}

#[test]
fn contour_set_explicit_stroke_does_not_inherit_parent_graph_palette() {
    let source = r#"
g: Graph, size: (400, 300), x_domain: (-2, 2), y_domain: (-2, 2),
  palette: rdbu, color_domain: (-2, 2) {
  h: Heatmap, func: (x, y) => x, resolution: 12
  c: ContourSet, func: (x, y) => x, levels: {0.0}, resolution: 12, stroke: #090b0f, stroke_width: 2
}
"#;
    let (timeline, _diags) = build_with_diagnostics(source);
    let contour_id = timeline.world.get_id("c").expect("contour actor");
    assert!(
        timeline.resolve_color_scale_for(contour_id, 0, None).is_none(),
        "ContourSet with explicit stroke must not inherit parent Graph palette"
    );
    let paths = crate::timeline::tests::support::baked_paths(&timeline, "c");
    assert!(!paths.is_empty(), "expected contour path at level 0.0");
    let (stroke_color, _) = paths[0].stroke.expect("contour stroke");
    let rgba = stroke_color.to_rgba8();
    assert_eq!((rgba.r, rgba.g, rgba.b), (0x09, 0x0b, 0x0f));
}
