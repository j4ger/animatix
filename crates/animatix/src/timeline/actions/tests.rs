//! Built-in timeline callable backend tests.

use std::collections::HashMap;
use std::sync::Arc;

use super::*;
use crate::ast::Modifier;
use crate::diagnostics::DiagnosticCode;
use crate::primitives::{BuildCtx, Primitive};
use crate::timeline::actions::BuiltinInvocation;
use crate::timeline::{ActorCategory, ContainerMetadata, EntityId, LayoutType, PropertyTrack};

struct FlexContainer;

impl Primitive for FlexContainer {
    fn type_name(&self) -> &str {
        "FlexContainer"
    }

    fn build(
        &self,
        ctx: &mut BuildCtx,
        label: &str,
        _props: &[crate::ast::Property],
        _modifiers: &[crate::ast::Modifier],
        _children: &[crate::ast::InlineItem],
    ) -> Result<(), Vec<Diagnostic>> {
        std::sync::Arc::make_mut(&mut ctx.timeline.world).spawn(label, "Rect");
        Ok(())
    }
}

#[test]
fn extension_layout_container_expands_for_leaf_actions() {
    let (ast, errors) =
        animatix_syntax::parser::parse_source("root: FlexContainer { a: Rect, b: Rect }");
    assert!(errors.is_empty(), "parse errors: {errors:?}");
    let ast = ast.expect("parsed AST");

    let mut registry = crate::primitives::PrimitiveRegistry::new();
    let mut flex_info = animatix_core::builtins::PrimitiveInfo::extension(
        "FlexContainer",
        ActorCategory::Container,
    );
    flex_info.capabilities.layout_container = true;
    flex_info.capabilities.is_container = true;
    registry
        .register(Arc::new(FlexContainer), flex_info)
        .expect("register FlexContainer");
    let report = Timeline::build_with_options(
        &ast,
        &HashMap::new(),
        crate::timeline::BuildOptions::default().with_primitive_registry(Arc::new(registry)),
    );
    let build_unexpected: Vec<_> = report
        .diagnostics
        .iter()
        .filter(|d| !matches!(d.code, animatix_syntax::diagnostics::DiagnosticCode::NeverRevealed))
        .collect();
    assert!(build_unexpected.is_empty(), "unexpected diagnostics: {build_unexpected:?}");
    let mut timeline = report.output;
    let root_id = timeline.get_entity_id("root").expect("root track");
    let children: Vec<&str> = timeline.world.child_labels(root_id).collect();
    assert_eq!(children, vec!["a", "b"]);

    let action = BuiltinInvocation {
        verb: "fade_in".to_string(),
        targets: vec!["root".to_string()],
        args: vec![],
        modifiers: vec![Modifier {
            name: None,
            value: crate::ast::Expr::Ident("1s".to_string()),
        }],
        byte_span: None,
        target_index: vec![],
        target_index_position: vec![],
    };
    let mut diagnostics = Vec::new();
    process_action(&action, 0.0, &mut timeline, &mut diagnostics, None);
    let unexpected: Vec<_> = diagnostics
        .iter()
        .filter(|d| !matches!(d.code, animatix_syntax::diagnostics::DiagnosticCode::NeverRevealed))
        .collect();
    assert!(unexpected.is_empty(), "unexpected diagnostics: {unexpected:?}");
    assert!(
        timeline
            .world
            .style(timeline.world.get_id("root").expect("root"))
            .opacity
            .is_none(),
        "layout container itself should not receive the leaf action"
    );
    for label in ["a", "b"] {
        let opacity = timeline
            .world
            .style(timeline.world.get_id(label).expect(label))
            .opacity
            .get(0, 1.0);
        assert_eq!(opacity, 0.0, "{label} should receive the expanded leaf action");
    }
}

#[test]
fn fades_keep_model_space_targets_and_write_overall_opacity() {
    use crate::timeline::property_track::TrackAccessor;

    let (ast, errors) = animatix_syntax::parser::parse_source(
        r#"
model: Space3D, at:(100,100), opacity:1 {
  box: Box3D, size:(30,30,30), opacity:1
  ball: Sphere, radius:12, opacity:1
  assembly: Group, xyz:(0,0,10), opacity:1 { inner: Sphere, radius:5 }
  board: Plane, mount:"front", opacity:1 { label: Text, text:"x" }
}
#0s
fade_out(target:model, duration:1s, ease:linear)
fade_out(target:model.box, duration:1s, ease:linear)
fade_out(target:model.ball, duration:1s, ease:linear)
fade_out(target:model.assembly, duration:1s, ease:linear)
fade_out(target:model.board, duration:1s, ease:linear)
"#,
    );
    assert!(errors.is_empty(), "parse errors: {errors:?}");
    let report = Timeline::build_with_diagnostics(&ast.expect("parsed AST"), &HashMap::new());
    let timeline = report.output;
    for label in ["model", "box", "ball", "assembly", "board"] {
        let id = timeline.world.get_id(label).expect("actor id");
        let opacity = &timeline.world.style(id).opacity;
        assert_eq!(opacity.get(0, 1.0), 1.0, "{label} starts opaque");
        assert_eq!(opacity.get(500, 1.0), 0.5, "{label} midpoint opacity");
        assert_eq!(opacity.get(1000, 1.0), 0.0, "{label} ends transparent");
    }
    assert!(report.diagnostics.iter().all(|d| !d.is_error()), "{:?}", report.diagnostics);
}

#[test]
fn two_dimensional_motion_is_rejected_for_model_targets_but_kept_on_canvas() {
    let (ast, errors) = animatix_syntax::parser::parse_source(
        r#"model: Space3D, at:(20,20) { ball: Sphere, radius:10 }
dot: Ellipse, size:(10,10)
#0s
shift(target:model.ball, by:(12,0), duration:1s)
shift(target:model, by:(12,0), duration:1s)
shift(target:dot, by:(12,0), duration:1s)
"#,
    );
    assert!(errors.is_empty(), "parse errors: {errors:?}");
    let report = Timeline::build_with_diagnostics(&ast.expect("parsed AST"), &HashMap::new());
    let timeline = report.output;
    let ball = timeline.world.get_id("ball").expect("ball id");
    let model = timeline.world.get_id("model").expect("space id");
    let dot = timeline.world.get_id("dot").expect("dot id");
    assert!(timeline.world.geometry(ball).motion_offset.is_none());
    assert!(timeline.world.geometry(model).motion_offset.is_some());
    assert!(timeline.world.geometry(dot).motion_offset.is_some());
    assert!(
        report
            .diagnostics
            .iter()
            .any(|d| d.code == DiagnosticCode::UnsupportedActionTarget)
    );
}

#[test]
fn model_fade_in_lifts_pre_keyframe_opacity_for_the_target_subtree() {
    use crate::timeline::property_track::TrackAccessor;

    let (ast, errors) = animatix_syntax::parser::parse_source(
        r#"model: Space3D, opacity:1 {
  assembly: Group, xyz:(0,0,5) { inner: Sphere, radius:5 }
}
#0s
fade_in(target:model.assembly, duration:1s, ease:linear)
"#,
    );
    assert!(errors.is_empty(), "parse errors: {errors:?}");
    let report = Timeline::build_with_diagnostics(&ast.expect("parsed AST"), &HashMap::new());
    let timeline = report.output;
    let assembly = timeline.world.get_id("assembly").expect("group id");
    let group_opacity = &timeline.world.style(assembly).opacity;
    assert_eq!(group_opacity.get(0, 1.0), 0.0);
    assert_eq!(group_opacity.get(500, 1.0), 0.5);
    assert_eq!(group_opacity.get(1000, 1.0), 1.0);

    let inner = timeline.world.get_id("inner").expect("solid id");
    let child_opacity = &timeline.world.style(inner).opacity;
    assert_eq!(child_opacity.get(0, 1.0), 1.0);
    assert_eq!(child_opacity.get(500, 1.0), 1.0);
    assert_eq!(child_opacity.get(1000, 1.0), 1.0);
}

#[test]
fn runtime_action_names_match_builtins_registry() {
    let mut runtime: Vec<String> =
        BuiltinActionKind::ALL.iter().map(|a| a.signature().name.clone()).collect();
    let mut registry: Vec<String> = animatix_core::builtins::callable::callables()
        .iter()
        .filter(|signature| {
            // These functions compose plans without dispatching an actor action.
            signature.return_type == animatix_core::callable::CallableType::Timeline
                && !matches!(signature.name.as_str(), "stretch" | "fit_duration" | "stagger_each")
        })
        .map(|signature| signature.name.clone())
        .collect();
    runtime.sort();
    registry.sort();
    assert_eq!(
        runtime, registry,
        "runtime timeline functions drifted from the standard callable catalog"
    );
}

#[test]
fn every_registered_action_name_resolves_and_executes() {
    for kind in BuiltinActionKind::ALL {
        let name = kind.descriptor().name.as_str();
        let kind = BuiltinActionKind::from_name(name)
            .unwrap_or_else(|| panic!("registered action '{name}' has no static handler"));
        assert_eq!(kind.signature().name, name);

        let mut timeline = Timeline::new();
        timeline.spawn_entity("a", "Rect");
        timeline.spawn_entity("b", "Rect");
        let targets = if name == "swap" {
            vec!["a".to_string(), "b".to_string()]
        } else {
            vec!["a".to_string()]
        };
        let action = BuiltinInvocation {
            verb: name.to_string(),
            targets,
            args: vec![],
            modifiers: vec![],
            byte_span: None,
            target_index: vec![],
            target_index_position: vec![],
        };
        let mut diagnostics = Vec::new();

        process_action(&action, 0.0, &mut timeline, &mut diagnostics, None);

        assert!(
            !diagnostics
                .iter()
                .any(|diagnostic| diagnostic.code == DiagnosticCode::UnknownAction),
            "registered action '{name}' was not dispatched to a built-in handler: {diagnostics:?}"
        );
    }
}

#[test]
fn unknown_actions_emit_diagnostics() {
    let action = BuiltinInvocation {
        verb: "spin-in".to_string(),
        targets: vec!["shape".to_string()],
        args: vec![],
        modifiers: vec![Modifier {
            name: None,
            value: crate::ast::Expr::Ident("1s".to_string()),
        }],
        byte_span: None,
        target_index: vec![],
        target_index_position: vec![],
    };
    let mut timeline = Timeline::new();
    let mut diagnostics = Vec::new();

    process_action(&action, 0.0, &mut timeline, &mut diagnostics, None);

    assert!(
        diagnostics
            .iter()
            .any(|diagnostic| diagnostic.code == DiagnosticCode::UnknownAction)
    );
}

#[test]
fn action_signatures_include_reveal_actions() {
    let signatures = get_action_signatures();
    for action in ["reveal_out", "draw_out", "reveal_in"] {
        assert!(
            signatures.iter().any(|signature| signature.name == action),
            "missing `{action}` action signature"
        );
    }
}

fn modifier_names(action: &str) -> Vec<String> {
    get_action_signatures()
        .into_iter()
        .find(|signature| signature.name == action)
        .unwrap_or_else(|| panic!("action '{action}' is not registered"))
        .params
        .into_iter()
        .map(|param| param.name)
        .collect()
}

#[test]
fn pulse_and_bounce_signatures_do_not_declare_frequency() {
    for action in ["pulse", "bounce"] {
        let modifiers = modifier_names(action);
        assert!(
            modifiers.iter().any(|name| name == "intensity"),
            "{action} must still declare intensity: {modifiers:?}"
        );
        assert!(
            !modifiers.iter().any(|name| name == "frequency"),
            "{action} does not read frequency and must not declare it: {modifiers:?}"
        );
    }
}

#[test]
fn shake_signature_still_declares_frequency() {
    let modifiers = modifier_names("shake");
    assert!(
        modifiers.iter().any(|name| name == "frequency"),
        "shake reads frequency, so its signature must declare it: {modifiers:?}"
    );
}

/// Pulse does not consume `frequency`; an authored key must be reported as an
/// unsupported modifier rather than silently ignored.
#[test]
fn pulse_frequency_modifier_produces_unsupported_modifier_key() {
    let mut timeline = Timeline::new();
    timeline.spawn_entity("badge", "Rect");
    let action = BuiltinInvocation {
        verb: "pulse".to_string(),
        targets: vec!["badge".to_string()],
        args: vec![],
        modifiers: vec![
            Modifier {
                name: Some("frequency".to_string()),
                value: crate::ast::Expr::Num(5.0),
            },
            Modifier {
                name: None,
                value: crate::ast::Expr::Ident("500ms".to_string()),
            },
        ],
        byte_span: None,
        target_index: vec![],
        target_index_position: vec![],
    };

    let mut diagnostics = Vec::new();
    process_action(&action, 0.0, &mut timeline, &mut diagnostics, None);

    assert!(
        diagnostics
            .iter()
            .any(|diagnostic| diagnostic.code == DiagnosticCode::UnsupportedModifierKey
                && diagnostic.message.contains("frequency")),
        "pulse [frequency: 5] must warn about the unsupported key, got: {diagnostics:?}"
    );
}

#[test]
fn vector_reveal_targets_reject_container_nodes_with_leaf_only_message() {
    let mut timeline = Timeline::new();
    let row_id = timeline.spawn_entity("row", "Rect");
    let child_id = timeline.spawn_entity("row.child", "Rect");
    std::sync::Arc::make_mut(&mut timeline.world).link(row_id, child_id);

    let mut diagnostics = Vec::new();
    let ok = ensure_vector_reveal_target(&timeline, "row", "draw_in", &mut diagnostics, None);

    assert!(!ok);
    assert!(diagnostics.iter().any(|diagnostic| {
        diagnostic.code == DiagnosticCode::UnsupportedActionTarget
            && diagnostic.message.contains("container/group node")
            && diagnostic.message.contains("leaf actors with vector paths")
    }));
}

fn make_action(verb: &str, targets: &[&str]) -> BuiltinInvocation {
    BuiltinInvocation {
        verb: verb.to_string(),
        targets: targets.iter().map(|s| s.to_string()).collect(),
        args: vec![],
        modifiers: vec![Modifier {
            name: None,
            value: crate::ast::Expr::Ident("500ms".to_string()),
        }],
        byte_span: None,
        target_index: vec![],
        target_index_position: vec![],
    }
}

#[test]
fn swap_action_requires_exactly_two_targets() {
    let action = make_action("swap", &["a"]);
    let mut timeline = Timeline::new();
    let mut diagnostics = Vec::new();

    process_action(&action, 0.0, &mut timeline, &mut diagnostics, None);

    assert!(diagnostics.iter().any(|d| d.code == DiagnosticCode::InvalidModifierValue));
    assert_eq!(timeline.child_orders_iter().count(), 0);
}

#[test]
fn swap_action_requires_existing_targets() {
    let action = make_action("swap", &["a", "b"]);
    let mut timeline = Timeline::new();
    let mut diagnostics = Vec::new();

    process_action(&action, 0.0, &mut timeline, &mut diagnostics, None);

    assert!(diagnostics.iter().any(|d| d.code == DiagnosticCode::UnsupportedActionTarget));
    assert_eq!(timeline.child_orders_iter().count(), 0);
}

#[test]
fn swap_action_requires_common_parent() {
    let mut timeline = Timeline::new();
    timeline.spawn_entity("a", "Rect");
    timeline.spawn_entity("b", "Rect");

    let action = make_action("swap", &["a", "b"]);
    let mut diagnostics = Vec::new();

    process_action(&action, 0.0, &mut timeline, &mut diagnostics, None);

    assert!(diagnostics.iter().any(|d| d.code == DiagnosticCode::UnsupportedActionTarget));
    assert_eq!(timeline.child_orders_iter().count(), 0);
}

#[test]
fn swap_action_sets_child_order_keyframe() {
    let mut timeline = Timeline::new();

    // Set up container with children
    let row_id = std::sync::Arc::make_mut(&mut timeline.world).spawn("row", "Rect");

    // Set up child tracks with layout size so they're admitted
    let child_a = std::sync::Arc::make_mut(&mut timeline.world).spawn("a", "Rect");
    std::sync::Arc::make_mut(&mut timeline.world).geometry_mut(child_a).layout_size =
        Some(PropertyTrack::new([15.0, 20.0]));
    std::sync::Arc::make_mut(&mut timeline.world).link(row_id, child_a);

    let child_b = std::sync::Arc::make_mut(&mut timeline.world).spawn("b", "Rect");
    std::sync::Arc::make_mut(&mut timeline.world).geometry_mut(child_b).layout_size =
        Some(PropertyTrack::new([15.0, 40.0]));
    std::sync::Arc::make_mut(&mut timeline.world).link(row_id, child_b);

    // Set up container metadata with layout children
    timeline.set_container_layout(
        "row",
        ContainerMetadata {
            layout_type: LayoutType::Row,
            gap: [8.0, 8.0],
            padding: [0.0, 0.0, 0.0, 0.0],
            align: "center".to_string(),
            vertical_align: "center".to_string(),
            cols: None,
            child_order: timeline.world.hierarchy(row_id).children.clone(),
        },
    );

    let action = BuiltinInvocation {
        verb: "swap".to_string(),
        targets: vec!["a".to_string(), "b".to_string()],
        args: vec![],
        modifiers: vec![Modifier {
            name: None,
            value: crate::ast::Expr::Ident("500ms".to_string()),
        }],
        byte_span: None,
        target_index: vec![],
        target_index_position: vec![],
    };
    let mut diagnostics = Vec::new();

    process_action(&action, 0.0, &mut timeline, &mut diagnostics, None);

    assert!(diagnostics.is_empty(), "unexpected diagnostics: {:?}", diagnostics);
    assert_eq!(timeline.child_orders_iter().count(), 1);

    let track = &timeline.child_order("row").unwrap().track;
    assert_eq!(track.keyframes.len(), 2);
    let (start_order, _) = track.keyframes.get(&0).unwrap();
    assert_eq!(start_order, &vec![child_a, child_b]);
    let (end_order, _) = track.keyframes.get(&500).unwrap();
    assert_eq!(end_order, &vec![child_b, child_a]);
}

fn setup_container_with_children(
    timeline: &mut Timeline,
    container: &str,
    children: &[&str],
) -> EntityId {
    let row_id = std::sync::Arc::make_mut(&mut timeline.world).spawn(container, "Rect");

    for &label in children {
        let child_id = std::sync::Arc::make_mut(&mut timeline.world).spawn(label, "Rect");
        std::sync::Arc::make_mut(&mut timeline.world).geometry_mut(child_id).layout_size =
            Some(PropertyTrack::new([15.0, 20.0]));
        std::sync::Arc::make_mut(&mut timeline.world).link(row_id, child_id);
    }

    timeline.set_container_layout(
        container,
        ContainerMetadata {
            layout_type: LayoutType::Row,
            gap: [8.0, 8.0],
            padding: [0.0, 0.0, 0.0, 0.0],
            align: "center".to_string(),
            vertical_align: "center".to_string(),
            cols: None,
            child_order: timeline.world.hierarchy(row_id).children.clone(),
        },
    );

    row_id
}

#[test]
fn swap_action_detects_overlapping_swaps() {
    let mut timeline = Timeline::new();
    setup_container_with_children(&mut timeline, "row", &["a", "b", "c"]);

    // First swap: a,b at 0s, completes at 500ms
    let action1 = BuiltinInvocation {
        verb: "swap".to_string(),
        targets: vec!["a".to_string(), "b".to_string()],
        args: vec![],
        modifiers: vec![Modifier {
            name: None,
            value: crate::ast::Expr::Ident("500ms".to_string()),
        }],
        byte_span: None,
        target_index: vec![],
        target_index_position: vec![],
    };
    let mut diagnostics = Vec::new();
    process_action(&action1, 0.0, &mut timeline, &mut diagnostics, None);
    assert!(diagnostics.is_empty());

    // Second swap: b,c at 200ms, would complete at 700ms — overlaps with first
    let action2 = BuiltinInvocation {
        verb: "swap".to_string(),
        targets: vec!["b".to_string(), "c".to_string()],
        args: vec![],
        modifiers: vec![Modifier {
            name: None,
            value: crate::ast::Expr::Ident("500ms".to_string()),
        }],
        byte_span: None,
        target_index: vec![],
        target_index_position: vec![],
    };
    let mut diagnostics2 = Vec::new();
    process_action(&action2, 200.0, &mut timeline, &mut diagnostics2, None);

    assert!(diagnostics2.iter().any(|d| d.code == DiagnosticCode::ConflictingModifierKey));
    // Only the first swap's keyframes should exist (start + end)
    let track = &timeline.child_order("row").unwrap().track;
    assert_eq!(track.keyframes.len(), 2);
}

#[test]
fn reorder_action_requires_exactly_one_target() {
    let action = BuiltinInvocation {
        verb: "reorder".to_string(),
        targets: vec![],
        args: vec![],
        modifiers: vec![],
        byte_span: None,
        target_index: vec![],
        target_index_position: vec![],
    };
    let mut timeline = Timeline::new();
    let mut diagnostics = Vec::new();

    process_action(&action, 0.0, &mut timeline, &mut diagnostics, None);

    assert!(diagnostics.iter().any(|d| d.code == DiagnosticCode::InvalidModifierValue));
    assert_eq!(timeline.child_orders_iter().count(), 0);
}

#[test]
fn reorder_action_requires_order_modifier() {
    let mut timeline = Timeline::new();
    std::sync::Arc::make_mut(&mut timeline.world).spawn("row", "Rect");

    let action = make_action("reorder", &["row"]);
    let mut diagnostics = Vec::new();

    process_action(&action, 0.0, &mut timeline, &mut diagnostics, None);

    assert!(diagnostics.iter().any(|d| d.code == DiagnosticCode::InvalidModifierValue));
    assert_eq!(timeline.child_orders_iter().count(), 0);
}

#[test]
fn reorder_action_sets_child_order_keyframe() {
    let mut timeline = Timeline::new();
    let row_id = setup_container_with_children(&mut timeline, "row", &["a", "b", "c"]);

    let action = BuiltinInvocation {
        verb: "reorder".to_string(),
        targets: vec!["row".to_string()],
        args: vec![],
        modifiers: vec![
            Modifier {
                name: Some("order".to_string()),
                value: crate::ast::Expr::List(vec![
                    crate::ast::Expr::Ident("c".to_string()),
                    crate::ast::Expr::Ident("b".to_string()),
                    crate::ast::Expr::Ident("a".to_string()),
                ]),
            },
            Modifier {
                name: None,
                value: crate::ast::Expr::Ident("500ms".to_string()),
            },
        ],
        byte_span: None,
        target_index: vec![],
        target_index_position: vec![],
    };
    let mut diagnostics = Vec::new();

    process_action(&action, 0.0, &mut timeline, &mut diagnostics, None);

    assert!(diagnostics.is_empty(), "unexpected diagnostics: {:?}", diagnostics);
    assert_eq!(timeline.child_orders_iter().count(), 1);

    let track = &timeline.child_order("row").unwrap().track;
    assert_eq!(track.keyframes.len(), 2);
    let (start_order, _) = track.keyframes.get(&0).unwrap();
    assert_eq!(start_order, &timeline.world.hierarchy(row_id).children);
    let (end_order, _) = track.keyframes.get(&500).unwrap();
    let reversed: Vec<_> = start_order.iter().rev().copied().collect();
    assert_eq!(end_order, &reversed);
}

#[test]
fn reorder_action_detects_overlapping_reorders() {
    let mut timeline = Timeline::new();
    setup_container_with_children(&mut timeline, "row", &["a", "b"]);

    // First reorder at 0s, completes at 500ms
    let action1 = BuiltinInvocation {
        verb: "reorder".to_string(),
        targets: vec!["row".to_string()],
        args: vec![],
        modifiers: vec![
            Modifier {
                name: Some("order".to_string()),
                value: crate::ast::Expr::List(vec![
                    crate::ast::Expr::Ident("b".to_string()),
                    crate::ast::Expr::Ident("a".to_string()),
                ]),
            },
            Modifier {
                name: None,
                value: crate::ast::Expr::Ident("500ms".to_string()),
            },
        ],
        byte_span: None,
        target_index: vec![],
        target_index_position: vec![],
    };
    let mut diagnostics = Vec::new();
    process_action(&action1, 0.0, &mut timeline, &mut diagnostics, None);
    assert!(diagnostics.is_empty());

    // Second reorder at 200ms, would complete at 700ms — overlaps with first
    let action2 = BuiltinInvocation {
        verb: "reorder".to_string(),
        targets: vec!["row".to_string()],
        args: vec![],
        modifiers: vec![
            Modifier {
                name: Some("order".to_string()),
                value: crate::ast::Expr::List(vec![
                    crate::ast::Expr::Ident("a".to_string()),
                    crate::ast::Expr::Ident("b".to_string()),
                ]),
            },
            Modifier {
                name: None,
                value: crate::ast::Expr::Ident("500ms".to_string()),
            },
        ],
        byte_span: None,
        target_index: vec![],
        target_index_position: vec![],
    };
    let mut diagnostics2 = Vec::new();
    process_action(&action2, 200.0, &mut timeline, &mut diagnostics2, None);

    assert!(diagnostics2.iter().any(|d| d.code == DiagnosticCode::ConflictingModifierKey));
    // Only the first reorder's keyframes should exist (start + end)
    let track = &timeline.child_order("row").unwrap().track;
    assert_eq!(track.keyframes.len(), 2);
}

#[test]
fn swap_action_bounds_transition_to_duration() {
    // Regression test: consecutive swaps should not create a transition
    // that spans the gap between the end of swap N and the end of swap N+1.
    let mut timeline = Timeline::new();
    setup_container_with_children(&mut timeline, "row", &["a", "b", "c"]);

    // First swap at 0s, 500ms duration → keyframes at 0 and 500
    let action1 = BuiltinInvocation {
        verb: "swap".to_string(),
        targets: vec!["a".to_string(), "b".to_string()],
        args: vec![],
        modifiers: vec![Modifier {
            name: None,
            value: crate::ast::Expr::Ident("500ms".to_string()),
        }],
        byte_span: None,
        target_index: vec![],
        target_index_position: vec![],
    };
    process_action(&action1, 0.0, &mut timeline, &mut Vec::new(), None);

    // Second swap at 1000ms, 500ms duration → keyframes at 1000 and 1500
    let action2 = BuiltinInvocation {
        verb: "swap".to_string(),
        targets: vec!["b".to_string(), "c".to_string()],
        args: vec![],
        modifiers: vec![Modifier {
            name: None,
            value: crate::ast::Expr::Ident("500ms".to_string()),
        }],
        byte_span: None,
        target_index: vec![],
        target_index_position: vec![],
    };
    process_action(&action2, 1000.0, &mut timeline, &mut Vec::new(), None);

    let track = &timeline.child_order("row").unwrap().track;
    assert_eq!(track.keyframes.len(), 4, "expected start+end for each swap");

    // At 600ms (after first swap ends, before second starts) the order
    // should be stable — not interpolating toward the second swap.
    let row = timeline.get_entity_id("row").unwrap();
    let layout_600 = timeline.compute_animated_layout(row, 600);
    let layout_500 = timeline.compute_animated_layout(row, 500);
    assert_eq!(layout_600, layout_500, "order should be stable between swaps");

    // At 1250ms (midway through second swap) the order should be
    // interpolating, not already finished.
    let layout_1000 = timeline.compute_animated_layout(row, 1000);
    let layout_1500 = timeline.compute_animated_layout(row, 1500);
    let layout_1250 = timeline.compute_animated_layout(row, 1250);
    assert_ne!(layout_1250, layout_1000, "should be mid-transition at 1250ms");
    assert_ne!(layout_1250, layout_1500, "should not be finished at 1250ms");
}

#[test]
fn swap_action_animates_positions_smoothly() {
    // Regression test: verify that bar positions actually change during a swap.
    let mut timeline = Timeline::new();

    let bars_id = std::sync::Arc::make_mut(&mut timeline.world).spawn("bars", "Rect");

    let sizes: [f32; 2] = [30.0, 40.0]; // half-size (60x80 rects)
    for label in ["bar1", "bar2", "bar3", "bar4", "bar5"] {
        let child_id = std::sync::Arc::make_mut(&mut timeline.world).spawn(label, "Rect");
        std::sync::Arc::make_mut(&mut timeline.world).geometry_mut(child_id).layout_size =
            Some(PropertyTrack::new(sizes));
        std::sync::Arc::make_mut(&mut timeline.world).link(bars_id, child_id);
    }

    timeline.set_container_layout(
        "bars",
        ContainerMetadata {
            layout_type: LayoutType::Row,
            gap: [8.0, 8.0],
            padding: [0.0, 0.0, 0.0, 0.0],
            align: "bottom".to_string(),
            vertical_align: "center".to_string(),
            cols: None,
            child_order: timeline.world.hierarchy(bars_id).children.clone(),
        },
    );

    let action = BuiltinInvocation {
        verb: "swap".to_string(),
        targets: vec!["bar1".to_string(), "bar2".to_string()],
        args: vec![],
        modifiers: vec![Modifier {
            name: None,
            value: crate::ast::Expr::Ident("500ms".to_string()),
        }],
        byte_span: None,
        target_index: vec![],
        target_index_position: vec![],
    };
    process_action(&action, 2000.0, &mut timeline, &mut Vec::new(), None);

    // Positions at start (2000ms) and end (2500ms) should differ for swapped bars
    let bars = timeline.get_entity_id("bars").unwrap();
    let bar1 = timeline.get_entity_id("bar1").unwrap();
    let bar2 = timeline.get_entity_id("bar2").unwrap();
    let layout_start = timeline.compute_animated_layout(bars, 2000);
    let layout_end = timeline.compute_animated_layout(bars, 2500);

    let bar1_start = layout_start.get_by_id(bar1).copied().unwrap();
    let bar1_end = layout_end.get_by_id(bar1).copied().unwrap();
    let bar2_start = layout_start.get_by_id(bar2).copied().unwrap();
    let bar2_end = layout_end.get_by_id(bar2).copied().unwrap();

    assert_ne!(
        bar1_start, bar1_end,
        "bar1 should move during swap (start={:?}, end={:?})",
        bar1_start, bar1_end
    );
    assert_ne!(
        bar2_start, bar2_end,
        "bar2 should move during swap (start={:?}, end={:?})",
        bar2_start, bar2_end
    );

    // Mid-transition position should be between start and end
    let layout_mid = timeline.compute_animated_layout(bars, 2250);
    let bar1_mid = layout_mid.get_by_id(bar1).copied().unwrap();
    let bar2_mid = layout_mid.get_by_id(bar2).copied().unwrap();

    assert_ne!(bar1_mid, bar1_start, "bar1 should have left start position");
    assert_ne!(bar1_mid, bar1_end, "bar1 should not yet be at end position");
    assert_ne!(bar2_mid, bar2_start, "bar2 should have left start position");
    assert_ne!(bar2_mid, bar2_end, "bar2 should not yet be at end position");
}

// ── grow_in / shrink_out ──────────────────────────────────────────────

fn build_source(source: &str) -> (Timeline, Vec<crate::diagnostics::Diagnostic>) {
    let (ast, errors) = animatix_syntax::parser::parse_source(source);
    assert!(errors.is_empty(), "parse errors: {errors:?}");
    let report =
        Timeline::build_with_diagnostics(ast.as_ref().expect("parsed AST"), &HashMap::new());
    (report.output, report.diagnostics)
}

#[test]
fn grow_in_center_reaches_authored_scale_and_lifts_hidden_default() {
    let (timeline, diagnostics) = build_source(
        r#"
box: Rect, size: (160, 80), at: (320, 240), scale: 1.5

#0s
grow_in(target: box, duration: 1s)
"#,
    );

    let box_id = timeline.world.get_id("box").expect("box id");
    let style = timeline.world.style(box_id);
    let geometry = timeline.world.geometry(box_id);
    assert_eq!(geometry.scale.get(0, 1.0), 0.0, "grow_in starts at zero scale");
    assert_eq!(
        geometry.scale.get(1000, 1.0),
        1.5,
        "grow_in must land on the authored scale, not a hardcoded 1.0"
    );
    assert_eq!(style.opacity.get(0, 1.0), 0.0, "hidden-by-default seed");
    assert_eq!(style.opacity.get(1000, 1.0), 1.0, "grow_in lifts the seed");
    assert!(
        !timeline.world.meta(box_id).hidden_by_default,
        "the hidden flag is consumed by the lift"
    );
    assert!(diagnostics.is_empty(), "unexpected diagnostics: {diagnostics:?}");
}

#[test]
fn grow_in_does_not_fade_an_already_visible_actor() {
    let (timeline, diagnostics) = build_source(
        r#"
#0s
box: Rect, size: (160, 80), at: (320, 240), opacity: 0.4

grow_in(target: box, duration: 500ms)
"#,
    );

    let box_id = timeline.world.get_id("box").expect("box id");
    let style = timeline.world.style(box_id);
    assert_eq!(
        style.opacity.get(500, 1.0),
        0.4,
        "a scale entrance must leave an authored, visible opacity alone"
    );
    assert_eq!(timeline.world.geometry(box_id).scale.get(500, 1.0), 1.0);
    assert!(diagnostics.is_empty(), "unexpected diagnostics: {diagnostics:?}");
}

#[test]
fn grow_in_from_bottom_keeps_the_bottom_edge_fixed() {
    let (timeline, diagnostics) = build_source(
        r#"
#0s
box: Rect, size: (160, 80), at: (320, 240)

grow_in(target: box, from: bottom, duration: 1s)
"#,
    );

    let dimensions = crate::timeline::SceneDimensions::default();
    // Local half-extents are (80, 40); the bottom edge is the local point
    // (0, 40) and must stay at the same world y for the whole ramp.
    for time_ms in [0u64, 250, 500, 750, 1000] {
        let affine = timeline
            .actor_world_affine("box", time_ms, dimensions)
            .expect("box world affine");
        let bottom = affine * kurbo::Point::new(0.0, 40.0);
        assert!(
            (bottom.x - 320.0).abs() < 0.01,
            "bottom edge x drifted at {time_ms}ms: {bottom:?}"
        );
        assert!(
            (bottom.y - 280.0).abs() < 0.01,
            "bottom edge y drifted at {time_ms}ms: {bottom:?}"
        );
    }
    assert!(diagnostics.is_empty(), "unexpected diagnostics: {diagnostics:?}");
}

#[test]
fn shrink_out_reaches_zero_scale_without_touching_opacity() {
    let (timeline, diagnostics) = build_source(
        r#"
#0s
card: Rect, size: (300, 180), at: (640, 360), opacity: 0.8

shrink_out(target: card, to: top, duration: 1s)
"#,
    );

    let card_id = timeline.world.get_id("card").expect("card id");
    let style = timeline.world.style(card_id);
    let geometry = timeline.world.geometry(card_id);
    assert_eq!(geometry.scale.get(0, 1.0), 1.0, "starts at the authored scale");
    assert!(
        geometry.scale.get(500, 1.0) > 0.0 && geometry.scale.get(500, 1.0) < 1.0,
        "mid-ramp scale should be between authored and zero"
    );
    assert_eq!(geometry.scale.get(1000, 1.0), 0.0, "shrink_out ends at zero scale");
    for time_ms in [0u64, 250, 500, 750, 1000] {
        assert_eq!(
            style.opacity.get(time_ms, 1.0),
            0.8,
            "shrink_out must not touch opacity at {time_ms}ms"
        );
    }
    assert!(diagnostics.is_empty(), "unexpected diagnostics: {diagnostics:?}");
}

#[test]
fn grow_in_unknown_origin_warns() {
    let (timeline, diagnostics) = build_source(
        r#"
#0s
box: Rect, size: (160, 80), at: (320, 240)

grow_in(target: box, from: sideways, duration: 1s)
"#,
    );

    assert!(
        diagnostics.iter().any(|diagnostic| {
            diagnostic.code == DiagnosticCode::CallableEvaluationError
                && diagnostic.message.contains("sideways")
        }),
        "unknown origin must be reported, got: {diagnostics:?}"
    );
    let box_id = timeline.world.get_id("box").expect("box id");
    assert!(
        timeline.world.geometry(box_id).scale.as_ref().is_none(),
        "an invalid callable argument must not append animation keyframes"
    );
}

#[test]
fn grow_in_non_center_origin_on_zero_size_actor_warns() {
    let (_, diagnostics) = build_source(
        r#"
#0s
box: Rect, size: (0, 0), at: (320, 240)

grow_in(target: box, from: bottom, duration: 1s)
"#,
    );

    assert!(
        diagnostics.iter().any(|diagnostic| {
            diagnostic.code == DiagnosticCode::InvalidModifierValue
                && diagnostic.message.contains("zero-size")
        }),
        "a non-centre pivot on a zero-size actor must be reported, got: {diagnostics:?}"
    );
}

#[test]
fn shrink_out_then_grow_in_restores_the_authored_scale() {
    let (timeline, diagnostics) = build_source(
        r#"
#0s
box: Rect, size: (160, 80), at: (320, 240), scale: 1.25

shrink_out(target: box, duration: 1s)

#1s
grow_in(target: box, duration: 1s)
"#,
    );

    let box_id = timeline.world.get_id("box").expect("box id");
    let scale = timeline.world.geometry(box_id).scale.get(2_000, 1.0);
    assert_eq!(
        scale, 1.25,
        "grow_in after shrink_out must restore the authored scale, not stay at zero"
    );
    assert!(diagnostics.is_empty(), "unexpected diagnostics: {diagnostics:?}");
}

#[test]
fn grow_in_leaves_a_visible_actor_without_an_opacity_track_alone() {
    let (timeline, diagnostics) = build_source(
        r#"
#0s
box: Rect, size: (160, 80), at: (320, 240)

grow_in(target: box, duration: 500ms)
"#,
    );

    let box_id = timeline.world.get_id("box").expect("box id");
    let style = timeline.world.style(box_id);
    assert_eq!(
        style.opacity.as_ref().map(|track| track.keyframes().len()),
        Some(1),
        "a visible actor without an authored opacity must not receive a fade track"
    );
    assert_eq!(style.opacity.get(250, 1.0), 1.0);
    assert!(diagnostics.is_empty(), "unexpected diagnostics: {diagnostics:?}");
}

#[test]
fn theme_default_easing_preserves_linear_text_wipe_unless_config_ease_is_explicit() {
    let (themed, themed_diags) = build_source(
        r#"
config { theme: "studio" }
#0s
t: Text, text: "Hello", opacity: 0
wipe_in(target: t, duration: 1s)
"#,
    );
    assert!(themed_diags.is_empty(), "unexpected diagnostics: {themed_diags:?}");
    let t_id = themed.world.get_id("t").expect("t id");
    let mid_themed = themed.world.text(t_id).expect("text tracks").char_progress.get(500, 1.0);
    assert!(
        (mid_themed - 0.5).abs() < 1e-4,
        "theme preset without explicit config ease must keep text wipe linear, got {mid_themed}"
    );

    let (overridden, overridden_diags) = build_source(
        r#"
config { theme: "studio", ease: ease_out }
#0s
t: Text, text: "Hello", opacity: 0
wipe_in(target: t, duration: 1s)
"#,
    );
    assert!(overridden_diags.is_empty(), "unexpected diagnostics: {overridden_diags:?}");
    let o_id = overridden.world.get_id("t").expect("t id");
    let mid_overridden =
        overridden.world.text(o_id).expect("text tracks").char_progress.get(500, 1.0);
    assert!(
        mid_overridden > 0.6,
        "explicit config ease must override uneased text wipe, got {mid_overridden}"
    );
}

#[test]
fn pre_keyframe_backdrop_layout_container_starts_hidden_and_fades_linearly_once() {
    let (timeline, diagnostics) = build_source(
        r#"
card: Col, at: (320, 240), padding: 16, backdrop: true, backdrop_color: (0.1, 0.2, 0.3, 1) {
  label: Text("Delayed card")
}

#1s
fade_in(target: card, duration: 1s, ease: linear)
"#,
    );
    assert!(diagnostics.is_empty(), "unexpected diagnostics: {diagnostics:?}");

    let card_id = timeline.world.get_id("card").expect("card id");
    let label_id = timeline.world.get_id("label").expect("label id");
    let card_op = &timeline.world.style(card_id).opacity;
    let label_op = &timeline.world.style(label_id).opacity;

    assert_eq!(card_op.get(0, 1.0), 0.0, "pre-#0s backdrop container must start hidden");
    assert_eq!(card_op.get(500, 1.0), 0.0, "backdrop container stays hidden before #1s");
    assert!(
        (card_op.get(1500, 1.0) - 0.5).abs() < 1e-4,
        "container midpoint opacity must be 0.5"
    );
    assert_eq!(card_op.get(2000, 1.0), 1.0, "container reaches 1.0");
    assert_eq!(
        label_op.get(1500, 1.0),
        1.0,
        "child hidden_by_default must lift at t_start so effective opacity is 0.5, not 0.25 (t^2)"
    );

    // Partial `to:` opacity must not be clobbered to 1.0 by intermediate-container lift.
    let (partial_tl, partial_diags) = build_source(
        r#"
card: Col, at: (320, 240), backdrop: true {
  label: Text("Partial")
}
#0.5s
fade_in(target: card, to: 0.6, duration: 500ms, ease: linear)
"#,
    );
    assert!(partial_diags.is_empty(), "unexpected diagnostics: {partial_diags:?}");
    let pid = partial_tl.world.get_id("card").unwrap();
    assert!((partial_tl.world.style(pid).opacity.get(1000, 1.0) - 0.6).abs() < 1e-4);

    // Transparent layout container (`backdrop` absent/false) keeps container opacity 1.0
    // while only its leaf children are seeded hidden.
    let (plain_tl, plain_diags) = build_source(
        r#"
plain: Col, at: (320, 240) {
  item: Text("Plain")
}
#1s
fade_in(target: plain, duration: 1s, ease: linear)
"#,
    );
    assert!(plain_diags.is_empty(), "unexpected diagnostics: {plain_diags:?}");
    let plain_id = plain_tl.world.get_id("plain").unwrap();
    let item_id = plain_tl.world.get_id("item").unwrap();
    assert_eq!(plain_tl.world.style(plain_id).opacity.get(0, 1.0), 1.0);
    assert!((plain_tl.world.style(item_id).opacity.get(1500, 1.0) - 0.5).abs() < 1e-4);
}

#[test]
fn backdrop_container_presets_and_callout_card_preserve_explicit_zero_opacity_children() {
    use animatix_syntax::module::ModuleGraph;
    use std::path::Path;

    let source = r#"
import "std/diagram"
config { canvas: (1280, 720), theme: "studio", appearance: dark }

c_fade: CalloutCard(title: "", body: "No heading"), at: (320, 180)
c_pop: CalloutCard(title: "", body: "Pop card"), at: (640, 180)
c_grow: CalloutCard(title: "", body: "Grow card"), at: (960, 180)

#0s
c_explicit_zero: Col, at: (640, 480), backdrop: true, opacity: 0 {
  t: Text("Explicit zero backdrop")
}

#0.5s
fade_in(target: c_fade, duration: 400ms, ease: linear)
pop_in(target: c_pop, duration: 400ms)
grow_in(target: c_grow, duration: 400ms)
grow_in(target: c_explicit_zero, duration: 400ms)

#1.5s
shrink_out(target: c_grow, duration: 300ms)
fade_out(target: c_fade, duration: 300ms)
"#;
    let mut graph = ModuleGraph::new();
    let mut program = graph
        .load_program_with_source(Path::new("callout-backdrop-lifecycle.amx"), Some(source))
        .expect("load program");
    assert!(program.typecheck().iter().all(|d| !d.is_error()));
    let expanded = program.expand_components().expect("expand components");
    let report = Timeline::build_with_options(
        &expanded.statements,
        &program.namespaces,
        crate::timeline::BuildOptions::default()
            .with_function_context(&program.function_context)
            .with_expanded(&expanded),
    );
    assert!(
        report.diagnostics.is_empty(),
        "expected zero build diagnostics on CalloutCard entrances/exits, got: {:?}",
        report.diagnostics
    );

    let tl = &report.output;
    for prefix in ["c_fade", "c_pop", "c_grow"] {
        let box_id = tl.world.get_id(&format!("{prefix}.box")).expect("callout box");
        let heading_id = tl.world.get_id(&format!("{prefix}.heading")).expect("callout heading");
        let copy_id = tl.world.get_id(&format!("{prefix}.copy")).expect("callout copy");

        assert_eq!(
            tl.world.style(box_id).opacity.get(0, 1.0),
            0.0,
            "{prefix}.box must be hidden before #0.5s"
        );
        assert_eq!(
            tl.world.style(heading_id).opacity.get(1000, 1.0),
            0.0,
            "{prefix}.heading (empty title) has explicit `opacity: 0` and must NOT be unhidden"
        );
        assert_eq!(
            tl.world.style(copy_id).opacity.get(1000, 1.0),
            1.0,
            "{prefix}.copy must be revealed at t=1.0s"
        );
    }

    // `c_pop.box` and `c_grow.box` scale as a whole card unit, and `c_grow.box` shrinks out cleanly.
    let pop_box = tl.world.get_id("c_pop.box").unwrap();
    assert!(tl.world.geometry(pop_box).scale.get(500, 1.0) < 1.0);
    assert!((tl.world.geometry(pop_box).scale.get(900, 1.0) - 1.0).abs() < 1e-4);

    let grow_box = tl.world.get_id("c_grow.box").unwrap();
    assert_eq!(tl.world.geometry(grow_box).scale.get(500, 1.0), 0.0);
    assert!((tl.world.geometry(grow_box).scale.get(900, 1.0) - 1.0).abs() < 1e-4);
    assert_eq!(tl.world.geometry(grow_box).scale.get(1800, 1.0), 0.0);

    let fade_box = tl.world.get_id("c_fade.box").unwrap();
    assert_eq!(tl.world.style(fade_box).opacity.get(1800, 1.0), 0.0);

    let explicit_zero = tl.world.get_id("c_explicit_zero").unwrap();
    assert_eq!(tl.world.style(explicit_zero).opacity.get(1000, 1.0), 1.0);
}

#[test]
fn nested_backdrop_containers_and_leaf_wipe_in_reveal_cleanly_without_double_fade() {
    use animatix_syntax::module::ModuleGraph;
    use std::path::Path;

    let source = r#"
import "std/layout"
import "std/diagram"
config { canvas: (1280, 720), theme: "studio", appearance: dark }

focus_panel: Focus, at: (400, 360) {
  @center {
    badge: Badge("LIVE")
  }
}
wipe_card: CalloutCard(title: "STEP 1", body: "Wipe leaf text"), at: (900, 360)

#1.0s
fade_in(target: focus_panel, duration: 1s, ease: linear)
wipe_in(target: wipe_card, duration: 600ms)
"#;
    let mut graph = ModuleGraph::new();
    let mut program = graph
        .load_program_with_source(Path::new("nested-backdrop-and-wipe.amx"), Some(source))
        .expect("load program");
    assert!(program.typecheck().iter().all(|d| !d.is_error()));
    let expanded = program.expand_components().expect("expand components");
    let report = Timeline::build_with_options(
        &expanded.statements,
        &program.namespaces,
        crate::timeline::BuildOptions::default()
            .with_function_context(&program.function_context)
            .with_expanded(&expanded),
    );
    assert!(
        report.diagnostics.is_empty(),
        "unexpected diagnostics: {:?}",
        report.diagnostics
    );

    let tl = &report.output;
    let focus_center = tl.world.get_id("focus_panel.center").expect("focus.center");
    let badge_pill = tl
        .world
        .get_id("badge")
        .or_else(|| {
            tl.world.tracks.iter().find_map(|(lbl, id)| {
                (lbl.ends_with(".badge") || lbl.ends_with(".pill")).then_some(id)
            })
        })
        .expect("badge.pill");
    assert_eq!(tl.world.style(focus_center).opacity.get(0, 1.0), 0.0);
    assert!((tl.world.style(focus_center).opacity.get(1500, 1.0) - 0.5).abs() < 1e-4);
    assert_eq!(
        tl.world.style(badge_pill).opacity.get(1500, 1.0),
        1.0,
        "nested Badge backdrop must lift at t_start so outer Focus provides the sole linear ramp"
    );

    let wipe_box = tl.world.get_id("wipe_card.box").expect("wipe_card.box");
    assert_eq!(tl.world.style(wipe_box).opacity.get(0, 1.0), 0.0);
    assert_eq!(
        tl.world.style(wipe_box).opacity.get(1600, 1.0),
        1.0,
        "wipe_in on Group-wrapped CalloutCard must lift intermediate backdrop container"
    );
}
