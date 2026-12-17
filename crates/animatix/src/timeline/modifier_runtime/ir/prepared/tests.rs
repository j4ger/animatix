use super::super::ModifierOverrides;
use super::super::overrides::{FrameOverrides, resolve_property_id};
use super::*;
use crate::timeline::{BuildOptions, SceneDimensions, Timeline};

fn build(source: &str, options: BuildOptions<'_>) -> Timeline {
    let (ast, parse_errors) = animatix_syntax::parser::parse_source(source);
    assert!(parse_errors.is_empty(), "{parse_errors:?}");
    let report = Timeline::build_with_options(&ast.unwrap(), &Default::default(), options);
    assert!(
        !report.diagnostics.iter().any(|diagnostic| diagnostic.is_error()),
        "{:?}",
        report.diagnostics
    );
    report.output
}

fn run_both(
    timeline: &Timeline,
    time_ms: u64,
    env_override: Option<(&str, Value)>,
) -> ModifierOverrides {
    run_all_paths(timeline, time_ms, env_override)
}

#[test]
fn fixed_loops_precompute_targets_and_preserve_iteration_writes() {
    let source = r#"
let indices = {0, 1}
let factor = 2
#0s
  for i in indices {
    tiles[i]: Rect, size: (10, 10), at: (20, 20)
  }
  cursor: Rect
  always {
    let running = 1
    for i in indices {
      let x = (i + 1) * factor
      tiles[i].at = (x + t, 12)
      running = running + i
      tiles[i].scale = running
    }
    cursor.at = tiles[1].center
  }
"#;
    let timeline = build(source, Default::default());
    let prepared = timeline.prepared_modifiers.as_ref().unwrap();
    let Statement::Loop {
        body: LoopBody::Fixed(bodies),
        ..
    } = &prepared.statements[1]
    else {
        panic!("constant iteration list must be specialized");
    };
    assert!(matches!(
        bodies[0][1],
        Statement::FastIndexed(ref indexed) if matches!(indexed.index, FastIndex::Bound(_))
    ));
    let values = run_both(&timeline, 500, None);
    assert_eq!(values["tiles__1"]["scale"], Value::Num(2.0));
    assert_eq!(values["cursor"]["at"], Value::Vec2([4.5, 12.0]));
    // A caller-provided environment value bypasses folding with its own values.
    let values = run_both(&timeline, 500, Some(("factor", Value::Num(9.0))));
    assert_eq!(values["cursor"]["at"], Value::Vec2([18.5, 12.0]));
}

#[test]
fn frozen_numeric_closures_keep_captures_and_respect_shadowing() {
    let source = r#"
let bias = 2
let local_pulse = (x, y) => abs(x - y) + bias
#0s
  marker: Rect
  always {
    marker.scale = local_pulse(t, 3)
  }
"#;
    let timeline = build(source, Default::default());
    let Value::Closure(_, body, captures) = timeline.env_base.get("local_pulse").unwrap() else {
        panic!("local_pulse should be a closure");
    };
    assert!(
        timeline
            .env
            .numeric_closures
            .as_ref()
            .is_some_and(|plans| plans.contains_key("local_pulse")),
        "ineligible body {body:?} with bias {:?}, abs {:?}, and frozen abs {:?}",
        captures.0.get("bias"),
        captures.0.get("abs"),
        timeline.env_base.get("abs")
    );
    let env = timeline.build_frame_env(1000, SceneDimensions::default(), &Default::default());
    let argument = |n| (None, CompiledExpr::Const(Value::Num(n)));
    assert_eq!(
        super::super::numeric_closure::try_named_call(
            &env,
            "local_pulse",
            &[argument(1.0), argument(3.0)],
            None
        )
        .expect("static track uses the frozen closure")
        .unwrap(),
        Value::Num(4.0)
    );
    let values = run_both(&timeline, 1000, Some(("bias", Value::Num(99.0))));
    assert_eq!(values["marker"]["scale"], Value::Num(4.0));
    let shadow = Value::NativeFn(Arc::new(|_, _| Ok(Value::Num(12.0))));
    let values = run_both(&timeline, 1000, Some(("local_pulse", shadow)));
    assert_eq!(values["marker"]["scale"], Value::Num(12.0));
}

#[test]
fn rebuild_reuses_unbound_ir_and_binds_new_scene_entities() {
    let source = r#"
#0s
  tiles[0]: Rect
  always {
    for i in {0} { tiles[i].rotation = sin(t) }
  }
"#;
    let first = build(source, Default::default());
    let cache = [first.modifier_ir_cache().unwrap()];
    let edited = source.replace("#0s\n", "#0s\n  added: Ellipse\n");
    let rebuilt = build(
        &edited,
        BuildOptions {
            modifier_ir_caches: &cache,
            ..Default::default()
        },
    );
    let second_cache = rebuilt.modifier_ir_cache().unwrap();
    assert!(Arc::ptr_eq(&cache[0], &second_cache));
    assert_ne!(first.world.get_id("tiles__0"), rebuilt.world.get_id("tiles__0"));
    let values = run_both(&rebuilt, 250, None);
    assert_eq!(values["tiles__0"]["rotation"], Value::Num(0.25_f64.sin()));
    let changed = edited.replace("rotation = sin(t)", "rotation = sin(t + 1)");
    let changed = build(
        &changed,
        BuildOptions {
            modifier_ir_caches: &cache,
            ..Default::default()
        },
    );
    assert!(!Arc::ptr_eq(&cache[0], &changed.modifier_ir_cache().unwrap()));
}

#[test]
fn modifier_slots_keep_loop_carried_values_and_publish_successful_writes_on_error() {
    let timeline = build(
        r#"
let wave = (x) => abs(x - 0.5)
#0s
  tiles[0]: Rect
  tiles[1]: Rect
  always {
    let accumulated = 0
    for i in {0, 1} {
      let amount = i + 2
      accumulated = accumulated + amount
      let displacement = wave(t) + accumulated
      tiles[i].scale = clamp(displacement, 0, 10)
    }
    let bad = -true
  }
"#,
        Default::default(),
    );
    let plan = timeline.prepared_modifiers.as_ref().unwrap();
    assert_eq!(plan.locals.names, ["accumulated", "amount", "bad", "displacement"]);
    assert!(matches!(plan.statements[1], Statement::Unrolled(_)));
    let dims = SceneDimensions::default();
    let program = &timeline.modifier_programs[0];
    let mut env = timeline.build_frame_env(250, dims, &Default::default());
    assert!(plan.matches(program, &env));
    let mut generic_env = env.clone();
    let mut prepared_typed = FrameOverrides::new();
    let mut generic_typed = FrameOverrides::new();
    let geometry = ModifierGeometry {
        timeline: &timeline,
        time_ms: 250,
        dimensions: dims,
    };
    let expected = super::super::exec::execute_with_geometry(
        program,
        &mut generic_env,
        &mut generic_typed,
        Some(geometry),
    )
    .unwrap_err();
    let actual = timeline
        .apply_modifier_program_into(program, 250, dims, &mut env, &mut prepared_typed)
        .unwrap_err();
    assert_eq!(actual.to_string(), expected.to_string());
    let mut prepared = ModifierOverrides::new();
    prepared_typed.copy_into_legacy_map(&timeline.world, &mut prepared);
    let mut generic = ModifierOverrides::new();
    generic_typed.copy_into_legacy_map(&timeline.world, &mut generic);
    assert_eq!(prepared, generic);
    assert_eq!(prepared["tiles__1"]["scale"], Value::Num(5.25));
    for name in &plan.locals.names {
        assert_eq!(env.get(name), generic_env.get(name));
    }
    assert_eq!(env.get("i"), generic_env.get("i"));
    assert!(env.modifier_locals.iter().all(Option::is_none));

    let shadow = Value::NativeFn(Arc::new(|_, env| Ok(env.get("accumulated").unwrap())));
    env.set("wave", shadow);
    assert!(!plan.matches(program, &env));
}

#[test]
fn opaque_modifier_calls_keep_environment_visible() {
    let timeline = build(
        r#"
#0s
  tiles[0]: Rect
  always {
    let visible_value = t + 1
    tiles[0].scale = inspect()
  }
"#,
        Default::default(),
    );
    assert!(
        timeline
            .prepared_modifiers
            .as_ref()
            .is_none_or(|plan| plan.locals.names.is_empty())
    );
    let inspect = Value::NativeFn(Arc::new(|_, env| Ok(env.get("visible_value").unwrap())));
    let values = run_both(&timeline, 500, Some(("inspect", inspect)));
    assert_eq!(values["tiles__0"]["scale"], Value::Num(1.5));
}

#[test]
fn straight_line_scalar_assignments_compile_to_prepared_fast_path() {
    let timeline = build(
        r#"
#0s
  marker: Rect
  always {
    let angle = t + 1
    marker.at = (100 + cos(angle), 75 + sin(angle))
  }
"#,
        Default::default(),
    );
    let plan = timeline.prepared_modifiers.as_ref().expect("straight-line plan prepared");
    assert_eq!(plan.locals.names, ["angle"]);
    assert!(matches!(plan.statements[0], Statement::FastStoreLocal(0, _)));
    assert!(matches!(plan.statements[1], Statement::FastAssign(_)));
    let values = run_both(&timeline, 1000, None);
    assert_eq!(
        values["marker"]["at"],
        Value::Vec2([100.0 + 2.0_f64.cos(), 75.0 + 2.0_f64.sin()])
    );
}

fn run_all_paths(
    timeline: &Timeline,
    time_ms: u64,
    env_override: Option<(&str, Value)>,
) -> ModifierOverrides {
    let dims = SceneDimensions::default();
    let program = &timeline.modifier_programs[0];
    let mut prepared_map = ModifierOverrides::new();
    let mut env = timeline.build_frame_env(time_ms, dims, &prepared_map);
    if let Some((key, value)) = env_override {
        env.set(key, value);
    }
    let mut generic_env = env.clone();
    generic_env.numeric_closures = None;
    let mut generic_typed = FrameOverrides::new();
    super::super::exec::execute_with_geometry(
        program,
        &mut generic_env,
        &mut generic_typed,
        Some(ModifierGeometry {
            timeline,
            time_ms,
            dimensions: dims,
        }),
    )
    .unwrap();
    let mut generic = ModifierOverrides::new();
    generic_typed.copy_into_legacy_map(&timeline.world, &mut generic);

    let mut typed_env = env.clone();
    let mut typed = FrameOverrides::new();
    timeline
        .apply_modifier_program_into(program, time_ms, dims, &mut typed_env, &mut typed)
        .unwrap();
    let mut synced = ModifierOverrides::new();
    typed.copy_into_legacy_map(&timeline.world, &mut synced);

    timeline
        .apply_modifier_program(program, time_ms, dims, &mut env, &mut prepared_map)
        .unwrap();
    assert_eq!(prepared_map, generic);
    assert_eq!(synced, generic);
    prepared_map
}

#[test]
fn straight_line_always_programs_compile_and_match_generic_execution() {
    let source = r#"
#0s
  orbiter: Ellipse, size: (64, 64), at: (820, 390)
  pulse: Rect, size: (120, 120), at: (280, 390)
  echo: Ellipse, size: (40, 40), at: pulse.at
  always {
    orbiter.at = (640 + 180 * cos(t), 390 + 120 * sin(t * 2))
    pulse.size = if (t % 1.0) < 0.5 { (120, 120) } else { (180, 180) }
    echo.size = (pulse.size.x / 3, pulse.size.x / 3)
    echo.at = orbiter.at
  }
"#;
    let timeline = build(source, Default::default());
    let plan = timeline.prepared_modifiers.as_ref().expect("straight-line program compiled");
    assert!(matches!(plan.statements[0], Statement::FastAssign(_)));
    assert!(matches!(plan.statements[1], Statement::Assign(_)));
    assert!(matches!(plan.statements[2], Statement::FastAssign(_)));
    assert!(matches!(plan.statements[3], Statement::Assign(_)));

    for time_ms in [0, 250, 500, 750, 1250] {
        let values = run_all_paths(&timeline, time_ms, None);
        let t = time_ms as f64 / 1000.0;
        let expected_at = Value::Vec2([640.0 + 180.0 * t.cos(), 390.0 + 120.0 * (t * 2.0).sin()]);
        let expected_pulse = if (t % 1.0) < 0.5 { 120.0 } else { 180.0 };
        assert_eq!(values["orbiter"]["at"], expected_at);
        assert_eq!(values["echo"]["at"], expected_at);
        assert_eq!(values["pulse"]["size"], Value::Vec2([expected_pulse, expected_pulse]));
        assert_eq!(
            values["echo"]["size"],
            Value::Vec2([expected_pulse / 3.0, expected_pulse / 3.0])
        );
    }

    // Shadowing a standard builtin or actor root cleanly bypasses PreparedModifiers.
    let shadowed_sin = Value::NativeFn(Arc::new(|args, _| match args {
        [Value::Num(v)] => Ok(Value::Num(v + 0.5)),
        _ => unreachable!(),
    }));
    let values = run_all_paths(&timeline, 500, Some(("sin", shadowed_sin)));
    assert_eq!(values["orbiter"]["at"], Value::Vec2([640.0 + 180.0 * 0.5_f64.cos(), 570.0]));

    let obj = Value::Object(
        "Orbiter".into(),
        std::sync::Arc::new(std::collections::HashMap::from([(
            "at".into(),
            Value::Vec2([0.0, 0.0]),
        )])),
    );
    let env = timeline.build_frame_env(500, SceneDimensions::default(), &Default::default());
    assert!(plan.matches(&timeline.modifier_programs[0], &env));
    let mut shadowed_env = env;
    shadowed_env.set("orbiter", obj);
    assert!(!plan.matches(&timeline.modifier_programs[0], &shadowed_env));
}

#[test]
fn frame_overrides_o_dirty_clear_retains_capacity_and_matches_string_keys() {
    let mut source = String::from("#0s\n");
    for i in 0..60 {
        source.push_str(&format!("  box{i}: Rect\n"));
    }
    let timeline = build(&source, Default::default());
    let box0 = timeline.world.get_id("box0").unwrap();
    let box59 = timeline.world.get_id("box59").unwrap();

    // Cover PropertyIds < 64, 64..128, >= 128, non-registry keys, and extra targets.
    let at_id = resolve_property_id("at").unwrap();
    let size_id = resolve_property_id("size").unwrap();
    let elevation_id = resolve_property_id("elevation").unwrap();
    let view_id = resolve_property_id("view").unwrap();
    assert!(at_id.0 < 64);
    assert!((64..128).contains(&size_id.0));
    assert!(elevation_id.0 >= 128 && view_id.0 >= 128);

    let mut overrides = FrameOverrides::new();
    overrides.ensure_entities(timeline.world.len());
    overrides.set_by_id(box0, Some(at_id), "at", Value::Vec2([10.0, 20.0]));
    overrides.set_by_id(box0, Some(size_id), "size", Value::Vec2([30.0, 40.0]));
    overrides.set_by_id(box0, Some(elevation_id), "elevation", Value::Num(12.0));
    overrides.set_by_id(box0, None, "view.azimuth_deg", Value::Num(35.0));
    overrides.set_by_label(&timeline, "camera", "at", Value::Vec2([5.0, 6.0]));

    assert!(overrides.has_entity(box0));
    assert!(!overrides.has_entity(box59));
    let ent0 = overrides.get_by_id(box0).unwrap();
    assert_eq!(ent0.get_by_id(at_id), Some(&Value::Vec2([10.0, 20.0])));
    assert_eq!(ent0.get_by_id(size_id), Some(&Value::Vec2([30.0, 40.0])));
    assert_eq!(ent0.get_by_id(elevation_id), Some(&Value::Num(12.0)));
    assert_eq!(ent0.get("at"), Some(&Value::Vec2([10.0, 20.0])));
    assert_eq!(ent0.get("elevation"), Some(&Value::Num(12.0)));
    assert_eq!(ent0.get("view.azimuth_deg"), Some(&Value::Num(35.0)));
    assert_eq!(
        overrides.get(&timeline.world, "box0").and_then(|t| t.get("size")),
        Some(&Value::Vec2([30.0, 40.0]))
    );
    assert_eq!(
        overrides.get(&timeline.world, "camera").and_then(|t| t.get("at")),
        Some(&Value::Vec2([5.0, 6.0]))
    );

    let mut snapshot = ModifierOverrides::new();
    overrides.copy_into_legacy_map(&timeline.world, &mut snapshot);
    assert_eq!(snapshot["box0"]["at"], Value::Vec2([10.0, 20.0]));
    assert_eq!(snapshot["box0"]["elevation"], Value::Num(12.0));
    assert_eq!(snapshot["box0"]["view.azimuth_deg"], Value::Num(35.0));
    assert_eq!(snapshot["camera"]["at"], Value::Vec2([5.0, 6.0]));

    overrides.clear();
    assert!(overrides.is_empty());
    assert!(!overrides.has_entity(box0));
    assert!(overrides.get(&timeline.world, "camera").is_none());

    // Frame 2: rewriting identical keys updates values in place.
    overrides.set_by_id(box0, Some(at_id), "at", Value::Vec2([11.0, 21.0]));
    overrides.set_by_id(box0, Some(size_id), "size", Value::Vec2([31.0, 41.0]));
    overrides.set_by_id(box0, Some(elevation_id), "elevation", Value::Num(13.0));
    overrides.set_by_id(box0, None, "view.azimuth_deg", Value::Num(36.0));
    overrides.set_by_label(&timeline, "camera", "at", Value::Vec2([7.0, 8.0]));
    assert_eq!(overrides.get_by_id(box0).unwrap().get("at"), Some(&Value::Vec2([11.0, 21.0])));
    assert_eq!(
        overrides.get(&timeline.world, "camera").and_then(|t| t.get("at")),
        Some(&Value::Vec2([7.0, 8.0]))
    );

    // Frame 3: clearing drops previous targets and properties cleanly.
    overrides.clear();
    overrides.set_by_id(box0, Some(at_id), "at", Value::Vec2([12.0, 22.0]));
    let ent0 = overrides.get_by_id(box0).unwrap();
    assert_eq!(ent0.get("at"), Some(&Value::Vec2([12.0, 22.0])));
    assert_eq!(ent0.get("elevation"), None);
    assert!(overrides.get(&timeline.world, "camera").is_none());
}

#[test]
fn evaluate_repeated_dynamic_frames_with_typed_overrides() {
    let mut source = String::from(
        "config { dynamic_layout: true }\n#0s\nrow: Row, at: (120, 300), gap: 8 {\n  box0: Rect, size: (50, 50)\n",
    );
    for i in 1..60 {
        source.push_str(&format!("  box{i}: Rect, size: (50, 50)\n"));
    }
    source.push_str(
        "}\nalways {\n  box0.size = (40 + 20 * sin(t), 50)\n  box0.at = (80 + 30 * sin(t * 3), 300)\n}\n",
    );
    let timeline = build(&source, Default::default());
    let dims = SceneDimensions::default();
    let p1 = timeline.evaluate_program_with_debug(
        0.1,
        dims,
        crate::timeline::DebugRenderOptions::default(),
        &mut None,
    );
    let b1 = p1.precise_bounds["box0"];

    for i in 2..8 {
        let p = timeline.evaluate_program_with_debug(
            i as f64 * 0.1,
            dims,
            crate::timeline::DebugRenderOptions::default(),
            &mut None,
        );
        let b = p.precise_bounds["box0"];
        assert!(b.width() > 0.0 && b.height() == 50.0);
        if i == 2 {
            assert_ne!(b.x0, b1.x0);
        }
    }
}

#[test]
fn space3d_view_subproperty_routes_to_entity_extra_in_prepared_program() {
    let timeline = build(
        r#"
#0s
  space: Space3D
  always {
    space.view.azimuth_deg = 25 + t * 10
  }
"#,
        Default::default(),
    );
    assert!(timeline.prepared_modifiers.is_some());
    let values = run_both(&timeline, 500, None);
    assert_eq!(values["space"]["view.azimuth_deg"], Value::Num(30.0));
}

#[test]
fn dynamic_loop_with_seeded_noise_atan_and_bool_locals_uses_fast_path() {
    let timeline = build(
        r#"
#0s
  for i in range(0, 70) {
    drops[i]: Rect
  }
  always {
    let tilt = atan(0.5)
    for i in range(0, 70) {
      let seed = seeded_noise(i * 1.37, 3.1)
      let near = i % 3 == 0
      let y = (100 + i * 13 + t * 50 + seed * 23) % 500
      let dry = y > 250 && abs(i - 35) < 10
      drops[i].opacity = if dry { 0 } else { if near { 0.52 } else { 0.30 } }
      drops[i].at = (i * 10 + tilt, y)
    }
  }
"#,
        Default::default(),
    );
    let plan = timeline.prepared_modifiers.as_ref().expect("dynamic loop plan prepared");
    assert!(matches!(plan.statements[0], Statement::FastStoreLocal(..)));
    let Statement::Loop {
        body: LoopBody::Dynamic(body),
        ..
    } = &plan.statements[1]
    else {
        panic!("expected dynamic loop for 70 iterations");
    };
    assert!(matches!(body[0], Statement::FastStoreLocal(..)));
    assert!(matches!(body[1], Statement::FastStoreLocal(..)));
    assert!(matches!(body[2], Statement::FastStoreLocal(..)));
    assert!(matches!(body[3], Statement::FastStoreLocal(..)));
    assert!(matches!(
        body[4],
        Statement::FastIndexed(ref idx) if matches!(idx.index, FastIndex::FastDynamic(_))
    ));
    assert!(matches!(
        body[5],
        Statement::FastIndexed(ref idx) if matches!(idx.index, FastIndex::FastDynamic(_))
    ));
    let values = run_both(&timeline, 1000, None);
    assert!(values.contains_key("drops__0"));
    assert!(values.contains_key("drops__69"));
}

#[test]
fn pure_top_level_closures_inline_into_prepared_fast_path_and_guard_rebinding() {
    let timeline = build(
        r#"
let sstep = (edge0, edge1, x) => {
  let u = clamp((x - edge0) / (edge1 - edge0), 0, 1)
  u * u * (3 - 2 * u)
}
let bell = (t0, t1, ramp, x) => sstep(t0, t0 + ramp, x) * (1.0 - sstep(t1 - ramp, t1, x))
let ray_pt = (x, r, ang) => (x, r * cos(ang), r * sin(ang))

#0s
  dot: Circle(10), at: (100, 100)
  space: Space3D {
    cube: Box3D, size: (10, 10, 10)
  }
  lbl: Text("0"), at: (100, 140)
  always {
    let b = bell(0.2, 1.0, 0.2, t)
    let sw = deg_to_rad(30.0 * b)
    dot.opacity = 0.2 + 0.8 * b
    dot.rotation = sw
    space.cube.xyz = ray_pt(10.0, 20.0 + b * 5.0, sw)
    lbl = "{b:.2}"
  }
"#,
        Default::default(),
    );
    let prepared = timeline.prepared_modifiers.as_ref().expect("prepared modifiers");
    assert!(
        prepared.statements.iter().any(|s| matches!(s, Statement::FastStoreLocal(..))),
        "inlined closure locals should compile to FastStoreLocal"
    );
    assert!(
        prepared
            .statements
            .iter()
            .filter(|s| matches!(s, Statement::FastAssign(_)))
            .count()
            >= 2,
        "scalar and vec3 assignments calling pure closures should compile to FastAssign"
    );
    for time_ms in [0, 300, 600, 900, 1200] {
        let values = run_both(&timeline, time_ms, None);
        assert!(values.contains_key("dot"));
        assert!(values.contains_key("lbl"));
    }

    // Rebinding a guarded closure in frame env must invalidate the prepared plan.
    let mut env = timeline.build_frame_env(500, SceneDimensions::default(), &Default::default());
    let program = prepared.source.as_ref();
    assert!(prepared.matches(program, &env));
    env.set("bell", Value::Num(0.0));
    assert!(!prepared.matches(program, &env));
}

#[test]
fn dense_and_sparse_index_path_resolves_400_dense_and_high_sparse_indices() {
    let timeline = build(
        r#"
#0s
  for i in range(0, 400) {
    d[i]: Circle(4)
  }
  d[10000]: Circle(4)
  always {
    for i in range(0, 400) {
      d[i].at = (i * 2.0 + t * 10.0, 40.0 + (i % 5) * 3.0)
    }
    let hi = if t >= 0.0 { 10000 } else { 0 }
    d[hi].at = (777.0 + t * 5.0, 888.0)
  }
"#,
        Default::default(),
    );
    let plan = timeline.prepared_modifiers.as_ref().expect("prepared modifiers");
    let Statement::Loop {
        body: LoopBody::Dynamic(body),
        ..
    } = &plan.statements[0]
    else {
        panic!("expected dynamic loop for 400 iterations");
    };
    let Statement::FastIndexed(ref loop_indexed) = body[0] else {
        panic!("expected FastIndexed inside 400-actor loop");
    };
    assert_eq!(loop_indexed.base.dense.len(), 400);
    assert_eq!(loop_indexed.base.sparse.len(), 1);
    assert!(loop_indexed.base.get(0).is_some());
    assert!(loop_indexed.base.get(399).is_some());
    assert!(loop_indexed.base.get(400).is_none());
    assert!(loop_indexed.base.get(10000).is_some());

    let values = run_both(&timeline, 500, None);
    assert_eq!(values["d__0"]["at"], Value::Vec2([5.0, 40.0]));
    assert_eq!(values["d__399"]["at"], Value::Vec2([803.0, 52.0]));
    assert_eq!(values["d__10000"]["at"], Value::Vec2([779.5, 888.0]));
}
