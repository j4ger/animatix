//! Phase 2 DSL polish & architecture contract tests:
//! 1. `Pattern.kind` native enum (`dot_grid | blueprint_grid | cross_grid` + legacy `0..=2`) & `std/fx::Backdrop` enum
//! 2. `Space3D` 2D `precise_bounds_for` & `Filter` auto-bounds (solids + perspective planes)
//! 3. `std/diagram::CalloutCard` de-shadowing (coexisting with built-in `Callout`) + `ComponentShadowsBuiltin` warning
//! 4. `Mask` `@clip { ... }` slot (anonymous, labeled animated, multi-shape, component-expanded) & `Graph` `child_coord: data`

use std::path::Path;

use animatix::scene::Draw;
use animatix::timeline::effects::{
    EffectChain, EffectParamValue, EffectRegion, FilterBackend, PendingBackdrop,
};
use animatix::timeline::image::SceneImage;
use animatix::timeline::{
    BuildOptions, DebugRenderOptions, SceneDimensions, SpatialDepthMode, Timeline,
};
use animatix_syntax::diagnostics::{Diagnostic, DiagnosticCode, DiagnosticSeverity};
use animatix_syntax::module::{ModuleGraph, SourceAccess};
use animatix_syntax::parser::{parse_source, parse_source_with_occurrences};
use animatix_syntax::symbol_table::SymbolTable;
use animatix_syntax::token::tokenize;

fn load_and_typecheck(source: &str) -> (animatix_syntax::module::LoadedProgram, Vec<Diagnostic>) {
    let mut graph = ModuleGraph::new().with_source_access(SourceAccess::SourcesOnly);
    let entry = Path::new("virtual:///dsl_polish_phase2.amx");
    graph.upsert_source(entry.to_path_buf(), source.to_string());
    let mut program = graph.load_program(entry).expect("fixture should parse and load");
    let tc_diags = program.typecheck();
    (program, tc_diags)
}

fn build_report(source: &str) -> (Timeline, Vec<Diagnostic>) {
    let (program, tc_diags) = load_and_typecheck(source);
    let tc_errors: Vec<_> = tc_diags.into_iter().filter(|d| d.is_error()).collect();
    assert!(tc_errors.is_empty(), "unexpected typecheck errors: {tc_errors:?}");
    let expanded = program.expand_components().expect("component expansion");
    let report = Timeline::build_with_options(
        &expanded.statements,
        &program.namespaces,
        BuildOptions::default()
            .with_function_context(&program.function_context)
            .with_expanded(&expanded),
    );
    (report.output, report.diagnostics)
}

fn build_clean(source: &str) -> Timeline {
    let (timeline, diagnostics) = build_report(source);
    assert!(diagnostics.is_empty(), "unexpected build diagnostics: {diagnostics:?}");
    timeline
}

fn hit_bounds(timeline: &Timeline, t_s: f64, dims: SceneDimensions, label: &str) -> kurbo::Rect {
    let opts = DebugRenderOptions {
        compute_hit_regions: true,
        ..Default::default()
    };
    let _scene = timeline.evaluate_with_debug(t_s, dims, opts, &mut None);
    let hits = timeline.hit_regions();
    hits.iter()
        .find(|(actor, _)| actor == label)
        .unwrap_or_else(|| {
            panic!(
                "missing hit region for '{label}'; available: {:?}",
                hits.iter().map(|(a, _)| a.as_str()).collect::<Vec<_>>()
            )
        })
        .1
}

#[derive(Default)]
struct RecordingFilterBackend {
    calls: Vec<(animatix::scene::Scene, Option<EffectRegion>, EffectChain)>,
}

impl FilterBackend for RecordingFilterBackend {
    fn render_scene_to_image_gpu_filtered(
        &mut self,
        scene: &animatix::scene::Scene,
        dimensions: SceneDimensions,
        region: Option<EffectRegion>,
        chain: &EffectChain,
    ) -> Result<SceneImage, String> {
        self.calls.push((scene.clone(), region, chain.clone()));
        let _ = dimensions;
        Ok(SceneImage::from_rgba8(1, 1, vec![0; 4]))
    }

    fn enqueue_backdrop(&mut self, _backdrop: &PendingBackdrop) -> Result<(), String> {
        Ok(())
    }
}

fn eval_recorded_filters(
    timeline: &Timeline,
    t_s: f64,
    dims: SceneDimensions,
    opts: DebugRenderOptions,
) -> Vec<(animatix::scene::Scene, Option<EffectRegion>, EffectChain)> {
    let mut backend = RecordingFilterBackend::default();
    let mut fb: Option<&mut dyn FilterBackend> = Some(&mut backend);
    let _scene = timeline.evaluate_with_debug(t_s, dims, opts, &mut fb);
    backend.calls
}

fn collect_pattern_kinds(
    calls: &[(animatix::scene::Scene, Option<EffectRegion>, EffectChain)],
) -> Vec<u32> {
    let mut kinds = Vec::new();
    for (_, _, chain) in calls {
        for inst in &chain.instances {
            if inst.id.as_str() == "Pattern"
                && let Some(EffectParamValue::U32(k)) = inst.params.values.first()
            {
                kinds.push(*k);
            }
        }
    }
    kinds
}

#[test]
fn pattern_kind_accepts_bare_enums_and_legacy_integers_and_rejects_strings_or_typos() {
    let source = r#"
#0s
fx_enum: Filter {
  pat: Pattern, kind: blueprint_grid, opacity: 0.25
  plate: Rect((200, 120)), color: #112233
}
fx_legacy: Filter {
  pat_num: Pattern, kind: 2, opacity: 0.25
  plate_num: Rect((200, 120)), color: #112233
}
#1s
fx_enum.pat.kind = cross_grid
fx_legacy.pat_num.kind = 1
"#;
    let timeline = build_clean(source);
    let dims = SceneDimensions::default();
    let s0 = eval_recorded_filters(&timeline, 0.0, dims, DebugRenderOptions::default());
    assert_eq!(
        collect_pattern_kinds(&s0),
        vec![1, 2],
        "t=0s should resolve blueprint_grid=1 and legacy 2"
    );

    let s1 = eval_recorded_filters(&timeline, 1.0, dims, DebugRenderOptions::default());
    assert_eq!(
        collect_pattern_kinds(&s1),
        vec![2, 1],
        "t=1s should resolve cross_grid=2 and legacy 1"
    );

    // Quoted string and unknown enum variant must fail static typecheck cleanly.
    for bad in [
        "#0s\nfx: Filter {\n  pat: Pattern, kind: \"dot_grid\", opacity: 0.2\n  r: Rect((80, 80))\n}\n",
        "#0s\nfx: Filter {\n  pat: Pattern, kind: hex_grid, opacity: 0.2\n  r: Rect((80, 80))\n}\n",
        "#0s\nfx: Filter {\n  pat: Pattern, kind: dot_grid, opacity: 0.2\n  r: Rect((80, 80))\n}\n#1s\nfx.pat.kind = hex_grid\n",
    ] {
        let (_, tc) = load_and_typecheck(bad);
        assert!(
            tc.iter().any(|d| {
                d.code == DiagnosticCode::InvalidPropertyValue && d.message.contains("dot_grid")
            }),
            "expected InvalidPropertyValue mentioning dot_grid for `{bad}`, got {tc:?}"
        );
    }

    // Highlighting marks `blueprint_grid` as `enumMember`.
    let hl_src = "#0s\nfx: Filter {\n  pat: Pattern, kind: blueprint_grid, opacity: 0.2\n}\n";
    let tokens = tokenize(hl_src);
    let (_, _, occs) = parse_source_with_occurrences(hl_src);
    let ranges = animatix_syntax::highlight::ranges(&tokens, &occs, &[]);
    assert!(
        ranges
            .iter()
            .any(|&(s, e, role)| &hl_src[s..e] == "blueprint_grid" && role == "enumMember"),
        "expected blueprint_grid highlighted as enumMember, got {ranges:?}"
    );
}

#[test]
fn std_fx_backdrop_enum_evaluates_all_variants() {
    for (variant, expected_pattern_kinds) in [
        ("dot_grid", vec![0]),
        ("blueprint_grid", vec![1]),
        ("cross_grid", vec![2]),
        ("paper_grain", vec![]),
        ("solid", vec![]),
    ] {
        let src = format!(
            "import \"std/fx\"\n#0s\nbg: Backdrop({variant}), opacity: 0.25, grain_amount: 0.03\n"
        );
        let timeline = build_clean(&src);
        let scene = eval_recorded_filters(
            &timeline,
            0.0,
            SceneDimensions::default(),
            DebugRenderOptions::default(),
        );
        assert_eq!(
            collect_pattern_kinds(&scene),
            expected_pattern_kinds,
            "unexpected Pattern kind for Backdrop({variant})"
        );
    }
}

#[test]
fn filter_auto_bounds_wrap_unsized_space3d_solids_and_perspective_planes() {
    let source = r#"
config { canvas: (1280, 720), bg: #060911, duration: 1.0 }
#0s
  fx: Filter {
    blur: Blur, radius: 12
    stage: Space3D, at: (640, 360), view: perspective(-38deg, 22deg, 920) {
      floor_plane: Plane, mount: top, xyz: (0, 0, -90) {
        plate: Rect((320, 180)), color: #1e293b
      }
      orb: Sphere(72), xyz: (0, 0, 40), color: #38bdf8
    }
  }
"#;
    let timeline = build_clean(source);
    let dims = SceneDimensions {
        width: 1280,
        height: 720,
    };
    let opts = DebugRenderOptions {
        spatial_depth: SpatialDepthMode::Gpu,
        ..Default::default()
    };
    let calls = eval_recorded_filters(&timeline, 0.0, dims, opts);
    assert_eq!(calls.len(), 1, "expected 1 Filter composite around Space3D");
    let (sub_scene, region_opt, _chain) = &calls[0];

    let spatial_layer = sub_scene
        .draws()
        .iter()
        .find_map(|d| match d {
            Draw::Spatial { layer, .. } => Some(layer),
            _ => None,
        })
        .expect("expected SpatialLayer inside Filter sub-scene");

    let region =
        region_opt.expect("Filter wrapping localized Space3D should derive a bounded EffectRegion");
    assert!(
        f64::from(region.origin[0]) <= spatial_layer.bounds.x0
            && f64::from(region.origin[1]) <= spatial_layer.bounds.y0
            && f64::from(region.origin[0] + region.size.width as f32) >= spatial_layer.bounds.x1
            && f64::from(region.origin[1] + region.size.height as f32) >= spatial_layer.bounds.y1,
        "Filter EffectRegion {region:?} must enclose SpatialLayer bounds {:?}",
        spatial_layer.bounds
    );
    // Regression guard: plane-local child bounds near (0, 0) must NOT drag Filter region to x=0, y=0.
    assert!(
        region.origin[0] > 100.0 && region.origin[1] > 50.0,
        "Filter EffectRegion {region:?} was polluted by unprojected plane-local child bounds"
    );
}

#[test]
fn std_diagram_callout_card_coexists_with_builtin_callout_and_shadowing_warns() {
    let source = r#"
import "std/diagram"
#0s
  node: Node, label: "Parser", at: (360, 360)
  card: CalloutCard, title: "NOTE", body: "Structured card component", at: (820, 260)
  leader: Callout, target: node, place: right, standoff: 20, label: "Built-in leader"
"#;
    let timeline = build_clean(source);
    let _scene = timeline.evaluate(0.0, SceneDimensions::default());

    // All std/* modules themselves must emit zero ComponentShadowsBuiltin warnings.
    for std_mod in animatix_syntax::module::std_modules::STD_MODULE_NAMES {
        let src = animatix_syntax::module::std_modules::std_module_source(std_mod)
            .expect("std module source");
        let tokens = tokenize(src);
        let (ast, p_diags) = parse_source(src);
        assert!(p_diags.is_empty(), "{std_mod} parse errors: {p_diags:?}");
        let stmts = ast.unwrap();
        let symbols = SymbolTable::build(&stmts);
        let sem = animatix_syntax::semantic_diagnostics::collect_semantic_diagnostics(
            &stmts, &symbols, &tokens, src,
        );
        let warnings: Vec<_> = sem
            .into_iter()
            .filter(|d| d.code == DiagnosticCode::ComponentShadowsBuiltin)
            .collect();
        assert!(warnings.is_empty(), "{std_mod} must not shadow built-in actors: {warnings:?}");
    }

    // User component shadowing a built-in actor or built-in alias emits ComponentShadowsBuiltin.
    for shadow_name in ["Callout", "Circle", "Box3D"] {
        let shadow_src = format!(
            "pub component {shadow_name}(w: Num = 40) {{\n  r: Rect((w, w))\n}}\n#0s\nx: {shadow_name}\n"
        );
        let tokens = tokenize(&shadow_src);
        let (ast, p_diags) = parse_source(&shadow_src);
        assert!(p_diags.is_empty());
        let stmts = ast.unwrap();
        let symbols = SymbolTable::build(&stmts);
        let sem = animatix_syntax::semantic_diagnostics::collect_semantic_diagnostics(
            &stmts,
            &symbols,
            &tokens,
            &shadow_src,
        );
        assert!(
            sem.iter().any(|d| {
                d.code == DiagnosticCode::ComponentShadowsBuiltin
                    && d.severity == DiagnosticSeverity::Warning
            }),
            "expected ComponentShadowsBuiltin warning for `{shadow_name}`, got {sem:?}"
        );
    }
}

#[test]
fn mask_at_clip_slot_supports_anonymous_labeled_multi_shape_and_components() {
    let source = r#"
pub component PillMask(r: Num = 40) {
  m: Mask, at: (900, 360) {
    @clip {
      Circle(r)
    }
    fill_bar: Rect((300, 200)), color: #22c55e
  }
}

#0s
m_anon: Mask, at: (240, 360) {
  @clip {
    Circle(50)
  }
  bar_anon: Rect((300, 200)), color: #38bdf8
}
m_labeled: Mask, at: (560, 360) {
  @clip {
    win: Circle(30)
  }
  bar_labeled: Rect((300, 200)), color: #f59e0b
}
m_multi: Mask, at: (560, 600) {
  @clip {
    Circle(30), at: (-40, 0)
    Circle(30), at: (40, 0)
  }
  bar_multi: Rect((300, 120)), color: #a855f7
}
comp_inst: PillMask(35)

#1s
win.radius = 80 [1s, linear]
"#;
    let timeline = build_clean(source);
    let dims = SceneDimensions::default();

    let anon_bounds = hit_bounds(&timeline, 0.0, dims, "bar_anon");
    assert!(
        (anon_bounds.width() - 100.0).abs() < 2.0 && (anon_bounds.height() - 100.0).abs() < 2.0,
        "anonymous @clip Circle(50) should clip bar_anon to ~100x100, got {anon_bounds:?}"
    );

    let labeled_t0 = hit_bounds(&timeline, 0.0, dims, "bar_labeled");
    assert!(
        (labeled_t0.width() - 60.0).abs() < 2.0,
        "labeled @clip Circle(30) at t=0 should clip width to ~60, got {labeled_t0:?}"
    );

    let multi_t0 = hit_bounds(&timeline, 0.0, dims, "bar_multi");
    assert!(
        (multi_t0.width() - 140.0).abs() < 2.0 && (multi_t0.height() - 60.0).abs() < 2.0,
        "multi-shape @clip two Circle(30) at +-40 should clip to ~140x60, got {multi_t0:?}"
    );

    let comp_bounds = hit_bounds(&timeline, 0.0, dims, "comp_inst.fill_bar");
    assert!(
        (comp_bounds.width() - 70.0).abs() < 2.0,
        "component @clip Circle(35) should clip width to ~70, got {comp_bounds:?}"
    );

    let labeled_t2 = hit_bounds(&timeline, 2.0, dims, "bar_labeled");
    assert!(
        (labeled_t2.width() - 160.0).abs() < 2.0,
        "animated win.radius=80 at t=2s should clip width to ~160, got {labeled_t2:?}"
    );

    // Combining `clip:` property with `@clip` slot must emit an error.
    let conflict_src = r#"
#0s
m: Mask, clip: c {
  @clip {
    Circle(40)
  }
  c: Circle(40)
  body: Rect((100, 100))
}
"#;
    let (_, conflict_diags) = build_report(conflict_src);
    assert!(
        conflict_diags.iter().any(|d| d.is_error()),
        "expected error when combining clip: and @clip, got {conflict_diags:?}"
    );
}

#[test]
fn graph_child_coord_data_defaults_children_and_allows_local_override() {
    let source = r#"
#0s
g: Graph, at: (400, 300), size: (300, 200),
  x_domain: (-2, 6), y_domain: (-1, 3),
  padding: (60, 20, 30, 50), ticks: true,
  child_coord: data {
    curve: PlotCurve, func: (x) => 0.5 * x
    data_dot: Circle(6), at: (2, 1)
    origin_dot: Circle(4), at: (0, 0)
    local_override: Circle(4), at: (12, -18), coord: local
}
always {
  data_dot.at = (2 + t * 2, 1)
}
"#;
    let timeline = build_clean(source);
    let dims = SceneDimensions::default();

    let origin_b = hit_bounds(&timeline, 0.0, dims, "origin_dot");
    let data_t0 = hit_bounds(&timeline, 0.0, dims, "data_dot");
    let local_b = hit_bounds(&timeline, 0.0, dims, "local_override");

    // local_override with `coord: local` sits at graph center (400, 300) + (12, -18) = (412, 282).
    assert!(
        (local_b.center().x - 412.0).abs() < 1e-2 && (local_b.center().y - 282.0).abs() < 1e-2,
        "local_override center {:?} != (412, 282)",
        local_b.center()
    );
    // data_dot (2, 1) is strictly right of and above origin_dot (0, 0) in screen coords (y-down).
    assert!(
        data_t0.center().x > origin_b.center().x + 20.0
            && data_t0.center().y < origin_b.center().y - 10.0,
        "data_dot {:?} should map to data (2,1) relative to origin_dot {:?}",
        data_t0.center(),
        origin_b.center()
    );

    // At t=1s, `always` advances data_dot to (4, 1), moving further right in data coordinates!
    let data_t1 = hit_bounds(&timeline, 1.0, dims, "data_dot");
    let step_0_to_2 = data_t0.center().x - origin_b.center().x;
    let step_2_to_4 = data_t1.center().x - data_t0.center().x;
    assert!(
        (step_0_to_2 - step_2_to_4).abs() < 0.5,
        "linear data-space step 0->2 ({step_0_to_2}) must match 2->4 ({step_2_to_4})"
    );
}

#[test]
fn plot_declarations_dispatch_all_applicable_tagged_properties_generically() {
    use animatix::timeline::{ActorField, PropertyValue};

    let source = r#"
#0s
leg: Legend
g: Graph, at: (400, 300), size: (320, 220),
  x_domain: (-2, 2), y_domain: (-2, 2),
  child_coord: data, overflow: clip,
  idle: float, elevation: 6 {
    wave: PlotCurve,
      func: (x) => value * sin(x),
      value: 1.5,
      stroke: #38bdf8,
      render_style: sketch,
      sketch_roughness: 1.25,
      legend: "Scaled Sine"
}
"#;
    let timeline = build_clean(source);
    let g_id = timeline.get_entity_id("g").expect("graph entity");
    let wave_id = timeline.get_entity_id("wave").expect("plot curve entity");
    let leg_id = timeline.get_entity_id("leg").expect("legend entity");

    assert_eq!(
        timeline.world().read_property_value(g_id, ActorField::Tagged("child_coord"), 0),
        Some(PropertyValue::Enum("data".to_string()))
    );
    assert_eq!(
        timeline.world().read_property_value(g_id, ActorField::Tagged("overflow"), 0),
        Some(PropertyValue::Enum("clip".to_string()))
    );
    assert_eq!(
        timeline.world().read_property_value(g_id, ActorField::Tagged("idle"), 0),
        Some(PropertyValue::Enum("float".to_string()))
    );
    assert_eq!(
        timeline.world().read_property_value(g_id, ActorField::Tagged("elevation"), 0),
        Some(PropertyValue::F32(6.0))
    );
    assert_eq!(
        timeline
            .world()
            .read_property_value(wave_id, ActorField::Tagged("render_style"), 0),
        Some(PropertyValue::Enum("sketch".to_string()))
    );
    assert_eq!(
        timeline
            .world()
            .read_property_value(wave_id, ActorField::Tagged("sketch_roughness"), 0),
        Some(PropertyValue::F32(1.25))
    );
    assert_eq!(
        timeline.world().read_property_value(wave_id, ActorField::Tagged("legend"), 0),
        Some(PropertyValue::Variant {
            name: "label".to_string(),
            value: Box::new(PropertyValue::String("Scaled Sine".to_string())),
        })
    );
    // `value: 1.5` is a `func` closure parameter on `PlotCurve`, not Counter's tagged `value` track:
    assert_eq!(
        timeline.world().read_property_value(wave_id, ActorField::Tagged("value"), 0),
        None
    );
    let legend_entries = timeline.world().legend(leg_id).expect("legend component").entries.clone();
    assert!(
        legend_entries.iter().any(|(label, _)| label == "Scaled Sine"),
        "PlotCurve declaration `legend: \"Scaled Sine\"` should populate Legend entries: {legend_entries:?}"
    );
}
