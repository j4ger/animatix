use super::*;

#[test]
fn cross_actor_references_are_collected() {
    let (stmts, _) = animatix_syntax::parser::parse_source(
        r#"
#0s
pulse: Rect, size: (120, 120), at: (280, 390)
echo: Ellipse, size: (40, 40), at: pulse.at

always {
  echo.size = (pulse.size.x / 3, pulse.size.y / 3)
}
"#,
    );
    let roots = collect_referenced_roots(&stmts.expect("test fixture should parse"));
    assert!(roots.contains("pulse"), "referenced actor must be collected");
    assert!(roots.contains("echo"), "assignment target must be collected");
}

#[test]
fn unreferenced_actors_are_not_collected() {
    let (stmts, _) = animatix_syntax::parser::parse_source(
        r#"
#0s
a: Rect, size: (100, 100), at: (200, 200)
b: Ellipse, size: (50, 50), at: (600, 300)
"#,
    );
    let roots = collect_referenced_roots(&stmts.expect("test fixture should parse"));
    // Declarations themselves do not make an actor referenced; only
    // expressions naming them do.
    assert!(!roots.contains("a"), "literal-only declarations add no roots");
    assert!(!roots.contains("b"));
}

#[test]
fn action_targets_and_closures_are_collected() {
    let (stmts, _) = animatix_syntax::parser::parse_source(
        r#"
#0s
btn: Rect, size: (80, 80)
plot1: Plot, func: (x) => sin(x * gain)

#1s
move(btn, to: (400, 300), duration: 500ms)
"#,
    );
    let roots = collect_referenced_roots(&stmts.expect("test fixture should parse"));
    assert!(roots.contains("btn"), "action targets are actor references");
    // Closure bodies are walked; `gain` may or may not be an actor but
    // collecting it is the safe direction.
    assert!(roots.contains("gain"));
}

#[test]
fn selective_property_scan_tracks_properties_and_animating_state() {
    let (stmts, _) = animatix_syntax::parser::parse_source(
        r#"
#0s
pulse: Rect, size: (120, 120), at: (280, 390)
echo: Ellipse, size: (40, 40), at: pulse.at

always {
  echo.size = (pulse.size.x / 3, pulse.size.y / 3)
}
"#,
    );
    let scan = scan_references(&stmts.unwrap());
    assert!(!scan.is_animating_used);
    let pulse_props = scan.referenced_properties.get("pulse").unwrap();
    assert!(pulse_props.contains("size"));
    assert!(pulse_props.contains("at"));
    // Never referenced properties should not be present
    assert!(!pulse_props.contains("color"));
    assert!(!pulse_props.contains("opacity"));
    // echo is only an assignment target, not read in expressions
    assert!(!scan.referenced_properties.contains_key("echo"));
}

#[test]
fn is_animating_and_ref_are_detected() {
    let (stmts, _) = animatix_syntax::parser::parse_source(
        r#"
#0s
box: Rect, size: (80, 40), at: (100, 100)
always {
  let moving = is_animating(&box.at)
}
"#,
    );
    let scan = scan_references(&stmts.unwrap());
    assert!(scan.is_animating_used);
    let box_props = scan.referenced_properties.get("box").unwrap();
    assert!(box_props.contains("at"));
}

mod direct_read_tests {
    use super::*;

    #[test]
    fn full_scene_lookup_preserves_direct_receivers_for_opaque_consumers() {
        let (ast, errors) = animatix_syntax::parser::parse_source(
            "let value = sample.rotation\nlet handle = other\nlet call = method_target.rotation()",
        );
        assert!(errors.is_empty());
        let scan = scan_references(&ast.unwrap());
        assert!(scan.referenced_properties["sample"].contains("rotation"));
        assert!(scan.wildcard_actors.contains("sample"));
        assert!(scan.wildcard_actors.contains("other"));
        assert!(scan.wildcard_actors.contains("method_target"));
        assert!(!scan.frame_wildcard_actors.contains("sample"));
        assert!(scan.frame_wildcard_actors.contains("other"));
        assert!(scan.frame_wildcard_actors.contains("method_target"));
    }

    #[test]
    fn frame_env_excludes_build_action_targets_and_dotted_field_wildcards() {
        use crate::timeline::timeline_impl::EnvInjectDecision;

        let source = r#"
#0s
a: Rect, at: (10, 20), size: (30, 40)
b: Rect, at: (50, 60), size: (30, 40)
#1s
fade_in(a, 0.5s)
always {
  b.at = a.at + (10, 0)
}
"#;
        let (ast, errors) = animatix_syntax::parser::parse_source(source);
        assert!(errors.is_empty(), "{errors:?}");
        let stmts = ast.unwrap();
        let scan = scan_references(&stmts);
        assert!(!scan.has_opaque_frame_calls);
        // `a` is a build-action target (roots only) and a property read in
        // `always`; the dotted read keeps the build-env wildcard, while frame
        // injection stays selective through `referenced_properties`.
        assert!(scan.wildcard_actors.contains("a"));
        assert!(!scan.frame_wildcard_actors.contains("a"));
        assert!(!scan.frame_wildcard_actors.contains("b"));

        let report = crate::timeline::Timeline::build_with_diagnostics(&stmts, &Default::default());
        assert!(report.diagnostics.iter().all(|d| !d.is_error()), "{:?}", report.diagnostics);
        assert!(matches!(
            report.output.frame_env_inject_decision("a"),
            EnvInjectDecision::Props { allowed, .. } if allowed.contains("at") && allowed.len() == 1
        ));
        assert!(matches!(
            report.output.frame_env_inject_decision("b"),
            EnvInjectDecision::NoProps
        ));
    }

    #[test]
    fn opaque_frame_calls_trigger_conservative_fallback() {
        let source = r#"
#0s
gauge: Rect, rotation: 0.5
out: Rect, rotation: 0
always {
  out.rotation = test::angle()
}
"#;
        let (ast, errors) = animatix_syntax::parser::parse_source(source);
        assert!(errors.is_empty(), "{errors:?}");
        let scan = scan_references(&ast.unwrap());
        assert!(scan.has_opaque_frame_calls);
    }

    #[test]
    fn chained_method_receiver_stays_frame_wildcard_while_plot_stdlib_does_not_trigger_opaque() {
        let source = r#"
#0s
p: PlotCurve, func: sin
always {
  let y = card.badge.read()
  let m = slow.graph.map(6, 1)
  let top = g.map(6, 1)
}
"#;
        let (ast, errors) = animatix_syntax::parser::parse_source(source);
        assert!(errors.is_empty(), "{errors:?}");
        let scan = scan_references(&ast.unwrap());
        assert!(!scan.has_opaque_frame_calls);
        assert!(scan.frame_wildcard_actors.contains("card"));
        assert!(!scan.frame_wildcard_actors.contains("card.badge"));
        assert!(!scan.frame_wildcard_actors.contains("slow.graph"));
        assert!(scan.frame_wildcard_actors.contains("g"));
        assert!(scan.frame_wildcard_actors.is_subset(&scan.wildcard_actors));
    }

    #[test]
    fn top_level_let_closures_do_not_trigger_opaque_frame_calls() {
        let source = r#"
let sstep = (edge0, edge1, x) => {
  let u = clamp((x - edge0) / (edge1 - edge0), 0, 1)
  u * u * (3 - 2 * u)
}
let bell = (t0, t1, ramp, x) => sstep(t0, t0 + ramp, x) * (1.0 - sstep(t1 - ramp, t1, x))

#0s
a: Rect, at: (10, 20), size: (30, 40)
b: Rect, at: (50, 60), size: (30, 40)

always {
  b.opacity = bell(0.0, 2.0, 0.25, t)
}
"#;
        let (ast, errors) = animatix_syntax::parser::parse_source(source);
        assert!(errors.is_empty(), "{errors:?}");
        let scan = scan_references(&ast.unwrap());
        assert!(!scan.has_opaque_frame_calls);
        assert!(!scan.frame_wildcard_actors.contains("a"));
        assert!(!scan.frame_wildcard_actors.contains("b"));
    }

    #[test]
    fn reassigned_let_closure_stays_opaque() {
        let source = r#"
let helper = (x) => x * 2
let helper = 42

#0s
a: Rect, at: (10, 20), size: (30, 40)

always {
  a.opacity = helper(t)
}
"#;
        let (ast, errors) = animatix_syntax::parser::parse_source(source);
        assert!(errors.is_empty(), "{errors:?}");
        let scan = scan_references(&ast.unwrap());
        assert!(scan.has_opaque_frame_calls);
    }
}

mod lookup_visibility_tests {
    use crate::extension_context::{
        CallableDescriptor, CallablePhase, CallableType, ExtensionContext,
    };
    use crate::timeline::{Timeline, Value};

    #[test]
    fn misspelled_receiver_suggests_a_property_not_explicitly_read() {
        let (ast, errors) = animatix_syntax::parser::parse_source(
            "#0s\ngauge: Rect, rotation: 0.75\nseen: Rect, opacity: gauge.opacity\nout: Rect, stroke_width: guage.rotation",
        );
        assert!(errors.is_empty());
        let report = Timeline::build_with_diagnostics(&ast.unwrap(), &Default::default());
        assert!(
            report
                .diagnostics
                .iter()
                .any(|d| d.message.contains("Did you mean 'gauge.rotation'?"))
        );
    }

    #[test]
    fn registered_callable_can_read_other_properties_of_a_referenced_actor() {
        let (ast, errors) = animatix_syntax::parser::parse_source(
            "#0s\ngauge: Rect, rotation: 0.75\nseen: Rect, opacity: gauge.opacity\nout: Rect, rotation: test::angle()",
        );
        assert!(errors.is_empty());
        let mut ctx = ExtensionContext::new();
        ctx.register_callable(
            CallableDescriptor {
                namespace: "test".into(),
                name: "angle".into(),
                params: vec![],
                return_type: CallableType::Num,
                phase: CallablePhase::Build,
                help: "Read the gauge rotation".into(),
                category: "Test".into(),
            },
            |_, env| Ok(env.get("gauge.rotation").unwrap_or(Value::Num(-1.0))),
        )
        .unwrap();
        let report = Timeline::build_with_context(&ast.unwrap(), &Default::default(), ctx.into());
        assert!(report.diagnostics.is_empty(), "{:?}", report.diagnostics);
        let id = report.output.get_entity_id("out").unwrap();
        let field = crate::timeline::property_registry::lookup_property("rotation").unwrap();
        assert_eq!(
            report.output.world().read_property_value_or_default(id, field, 0),
            crate::timeline::PropertyValue::F32(0.75),
        );
    }

    #[test]
    fn host_merge_and_stdlib_reload_preserve_build_binding_precedence() {
        use crate::timeline::{Environment, env::EnvMap, load_standard_library};
        let (ast, errors) = animatix_syntax::parser::parse_source(
            "#0s\nsample: Rect, rotation: test::scope()\ngauge: Rect\nsin: Rect",
        );
        assert!(errors.is_empty());
        let mut ctx = ExtensionContext::new();
        ctx.register_callable(
            CallableDescriptor {
                namespace: "test".into(),
                name: "scope".into(),
                params: vec![],
                return_type: CallableType::Num,
                phase: CallablePhase::Build,
                category: "Test".into(),
                help: "Check the public environment of a host callback".into(),
            },
            |_, env| {
                let mut base = EnvMap::default();
                base.insert("gauge".into(), Value::Num(-1.0));
                let mut merged = env.clone();
                merged.extend_from(&Environment::with_base(base.into()));
                assert!(matches!(merged.get("gauge"), Some(Value::ActorRef(_))));

                let mut reloaded = env.clone();
                assert!(matches!(reloaded.get("sin"), Some(Value::ActorRef(_))));
                load_standard_library(&mut reloaded);
                assert!(matches!(reloaded.get("sin"), Some(Value::NativeFn(_))));
                Ok(Value::Num(0.75))
            },
        )
        .unwrap();
        let report = Timeline::build_with_context(&ast.unwrap(), &Default::default(), ctx.into());
        assert!(report.diagnostics.is_empty(), "{:?}", report.diagnostics);
        let id = report.output.get_entity_id("sample").unwrap();
        let field = crate::timeline::property_registry::lookup_property("rotation").unwrap();
        assert_eq!(
            report.output.world().read_property_value_or_default(id, field, 0),
            crate::timeline::PropertyValue::F32(0.75)
        );
    }
}
