use super::support::build;
use super::*;
use crate::diagnostics::DiagnosticCode;
use crate::primitives::RenderCommand;
use crate::primitives::colorbar::compute_colorbar_ticks;
use crate::renderer::types::{GradientShape, GradientSpace};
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
