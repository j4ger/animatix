use super::*;

fn two_actor_timeline(prop: &str) -> Timeline {
    use crate::timeline::plan_value::ActorRef;
    let mut timeline = Timeline::new();
    timeline.eval_caches.build_lookup_index.replace(Some(Default::default()));
    timeline.referenced_roots = Some(std::sync::Arc::new(["first".into(), "second".into()].into()));
    for label in ["first", "second"] {
        std::sync::Arc::make_mut(&mut timeline.world).spawn(label, "Rect");
        timeline.env.set(label, Value::ActorRef(ActorRef::caller(label)));
        std::sync::Arc::make_mut(&mut timeline.referenced_properties)
            .insert(label.into(), [prop.into()].into());
    }
    timeline
}

#[test]
fn declaration_scope_does_not_inject_other_referenced_actors() {
    use crate::ast::{BinaryOp, Expr, Property};
    use crate::timeline::plan_value::ActorRef;

    let mut timeline = two_actor_timeline("rotate");
    let field = |label: &str| Expr::Field(Box::new(Expr::Ident(label.into())), "rotate".into());
    let mut props = [Property::new(
        "rotate",
        Expr::Binary(Box::new(field("first")), BinaryOp::Add, Box::new(Expr::Num(0.1))),
    )];
    let all = timeline.build_eval_env(0);
    let scoped = timeline.build_declaration_eval_env("Rect", &props, 0);
    assert!(all.get("first.rotate").is_some() && all.get("second.rotate").is_some());
    assert_eq!(scoped.get("first.rotate"), all.get("first.rotate"));
    assert!(scoped.get("second.rotate").is_none());

    timeline.env.set("first", Value::ActorRef(ActorRef::caller("second")));
    let aliased = timeline.build_declaration_eval_env("Rect", &props, 0);
    assert!(aliased.get("second.rotate").is_some());
    timeline.env.set("first", Value::ActorRef(ActorRef::caller("first")));
    props[0].value = Expr::Call(Box::new(Expr::Ident("pick".into())), vec![]);
    let called = timeline.build_declaration_eval_env("Rect", &props, 0);
    assert!(called.get("second.rotate").is_some());
}

#[test]
fn declaration_reads_two_actors_at_its_own_time() {
    let (stmts, errors) = animatix_syntax::parser::parse_source(
        r#"
config { duration: 3 }
#0s
first: Rect, rotate: 0.125
second: Rect, rotate: 0.25
#1s
first.rotate = 0.5
#2s
third: Rect, rotate: first.rotate + second.rotate
"#,
    );
    assert!(errors.is_empty(), "{errors:?}");
    let report = Timeline::build_with_diagnostics(&stmts.unwrap(), &Default::default());
    assert!(report.diagnostics.is_empty(), "{:?}", report.diagnostics);
    let timeline = report.output;
    let id = timeline.get_entity_id("third").unwrap();
    let field = super::super::property_registry::lookup_property("rotate").unwrap();
    assert_eq!(
        timeline.world().read_property_value_or_default(id, field, 2000),
        super::super::PropertyValue::F32(0.75)
    );
}

#[test]
fn unrestricted_world_edit_invalidates_cached_build_slots() {
    let mut timeline = Timeline::new();
    timeline.referenced_roots = Some(std::sync::Arc::new(["target".into()].into()));
    std::sync::Arc::make_mut(&mut timeline.wildcard_actors).insert("target".into());
    timeline.eval_caches.build_lookup_index.replace(Some(Default::default()));
    std::sync::Arc::make_mut(&mut timeline.world).spawn("old", "Rect");
    assert!(timeline.build_lookup_ids().unwrap().is_empty());
    let world = timeline.world_mut();
    world.clear();
    world.spawn("target", "Rect");
    assert!(timeline.build_eval_env(0).get("target.rotate").is_some());
}

#[test]
fn sparse_build_index_extends_only_new_matching_slots() {
    let mut timeline = Timeline::new();
    timeline.referenced_roots = Some(std::sync::Arc::new(["later".into()].into()));
    timeline.eval_caches.build_lookup_index.replace(Some(Default::default()));
    std::sync::Arc::make_mut(&mut timeline.world).tracks.insert("earlier".into());
    assert!(timeline.build_lookup_ids().unwrap().is_empty());
    let later = std::sync::Arc::make_mut(&mut timeline.world).tracks.insert("later".into());
    assert_eq!(&*timeline.build_lookup_ids().unwrap(), &[later]);

    let _unread = std::sync::Arc::make_mut(&mut timeline.world).tracks.insert("unread".into());
    assert_eq!(&*timeline.build_lookup_ids().unwrap(), &[later]);

    let (ast, errors) = animatix_syntax::parser::parse_source("let angle = earlier.rotate");
    assert!(errors.is_empty());
    timeline.merge_reference_scan(crate::timeline::build::referenced_roots::scan_references(
        &ast.unwrap(),
    ));
    assert_eq!(&*timeline.build_lookup_ids().unwrap(), &[EntityId(0), later]);
}

#[test]
fn declaration_scope_handles_canvas_builtins_shadowing_and_nested_fields() {
    use crate::ast::{BinaryOp, Expr, Property};

    let mut timeline = two_actor_timeline("size");
    timeline.env.set_canvas_defaults(1280, 720);

    // `scene.center` and `w` + `pi` avoid injecting unrelated actors.
    let canvas_props = [
        Property::new("at", Expr::Field(Box::new(Expr::Ident("scene".into())), "center".into())),
        Property::new(
            "opacity",
            Expr::Binary(
                Box::new(Expr::Ident("w".into())),
                BinaryOp::Add,
                Box::new(Expr::Ident("pi".into())),
            ),
        ),
    ];
    let fast = timeline.build_declaration_eval_env("Circle", &canvas_props, 0);
    assert!(fast.get("first.size").is_none());
    assert_eq!(fast.get("w"), Some(Value::Num(1280.0)));
    assert_eq!(fast.get("scene.center"), Some(Value::Vec2([640.0, 360.0])));

    // Shadowed `w` or `scene`, or `scene.background_color`, falls back safely.
    timeline.env.set("w", Value::Num(100.0));
    let shadowed_w = timeline.build_declaration_eval_env("Circle", &canvas_props, 0);
    assert!(shadowed_w.get("first.size").is_some());
    timeline.env.overrides.remove("w");

    let bg_props = [Property::new(
        "color",
        Expr::Field(Box::new(Expr::Ident("scene".into())), "background_color".into()),
    )];
    let bg_env = timeline.build_declaration_eval_env("Circle", &bg_props, 0);
    assert!(bg_env.get("scene.background_color").is_some());
    assert!(bg_env.get("first.size").is_some());

    // 2-level nested field `first.size.x` injects only `first`, omitting `second`.
    let nested_props = [Property::new(
        "width",
        Expr::Field(
            Box::new(Expr::Field(Box::new(Expr::Ident("first".into())), "size".into())),
            "x".into(),
        ),
    )];
    let nested = timeline.build_declaration_eval_env("Rect", &nested_props, 0);
    assert!(nested.get("first.size").is_some());
    assert!(nested.get("second.size").is_none());
}

#[test]
fn declaration_scope_fast_paths_semantic_tokens_and_local_vars() {
    use crate::ast::{Expr, Property};
    use crate::timeline::plan_value::ActorRef;

    let mut tl = Timeline::new();
    tl.eval_caches.build_lookup_index.replace(Some(Default::default()));
    tl.referenced_roots = Some(std::sync::Arc::new(["first".into()].into()));
    std::sync::Arc::make_mut(&mut tl.world).spawn("first", "Rect");
    tl.env.set("first", Value::ActorRef(ActorRef::caller("first")));
    std::sync::Arc::make_mut(&mut tl.referenced_properties)
        .insert("first".into(), ["size".into()].into());
    tl.env
        .set_host_global("theme.color.accent", Value::Color([0.38, 0.78, 1.0, 1.0]));
    tl.env.set_host_global("theme.color.ink", Value::Color([0.9, 0.9, 0.9, 1.0]));
    tl.env.set_host_global("theme.text_md", Value::Num(24.0));
    tl.env.set_host_global("roles::note", Value::Str("note".into()));
    tl.env.set("x", Value::Num(120.0));
    tl.env.set("y", Value::Num(80.0));
    tl.env.set("unrelated", Value::Num(999.0));

    let field = |r: &str, f: &str| Expr::Field(Box::new(Expr::Ident(r.into())), f.into());
    let theme_color_accent = Expr::Field(Box::new(field("theme", "color")), "accent".into());
    let props = [
        Property::new("color", theme_color_accent),
        Property::new("text_color", Expr::Path(vec!["theme".into(), "color".into(), "ink".into()])),
        Property::new("font_size", field("theme", "text_md")),
        Property::new("role", Expr::QualifiedPath(vec!["roles".into(), "note".into()])),
        Property::new("at", Expr::Tuple(vec![Expr::Ident("x".into()), Expr::Ident("y".into())])),
    ];

    let scoped = tl.build_declaration_eval_env("Text", &props, 0);
    assert!(scoped.get("first.size").is_none() && scoped.get("unrelated").is_none());
    assert_eq!(
        (scoped.get("x"), scoped.get("y")),
        (Some(Value::Num(120.0)), Some(Value::Num(80.0)))
    );
    assert_eq!(scoped.get("theme.color.accent"), Some(Value::Color([0.38, 0.78, 1.0, 1.0])));
    assert_eq!(scoped.get("theme.color.ink"), Some(Value::Color([0.9, 0.9, 0.9, 1.0])));
    assert_eq!(scoped.get("theme.text_md"), Some(Value::Num(24.0)));
    assert_eq!(scoped.get("roles::note"), Some(Value::Str("note".into())));

    tl.env.set("theme", Value::Num(1.0));
    let shadowed = tl.build_declaration_eval_env("Text", &props, 0);
    assert!(shadowed.get("first.size").is_some() && shadowed.get("unrelated").is_some());
}

#[test]
fn loop_and_inline_let_variable_named_t_is_not_shadowed_by_scene_time() {
    let (stmts, errors) = animatix_syntax::parser::parse_source(
        r#"
config { duration: 2 }
#0s
gear: Group {
    for t in range(0, 4) {
        tooth[t]: Rect, size: (10, 10), rotate: t * 0.25
    }
    let t = 7
    marker[t]: Rect, size: (5, 5), rotate: t * 0.25
}
"#,
    );
    assert!(errors.is_empty(), "{errors:?}");
    let report = Timeline::build_with_diagnostics(&stmts.unwrap(), &Default::default());
    assert!(report.diagnostics.iter().all(|d| !d.is_error()), "{:?}", report.diagnostics);
    let timeline = report.output;
    let rot_field = super::super::property_registry::lookup_property("rotate").unwrap();
    for i in 0..4 {
        let label = format!("tooth__{i}");
        let id = timeline
            .get_entity_id(&label)
            .unwrap_or_else(|| panic!("expected distinct indexed actor {label}"));
        assert_eq!(
            timeline.world().read_property_value_or_default(id, rot_field, 0),
            super::super::PropertyValue::F32((i as f32) * 0.25),
            "tooth__{i} should use loop variable t={i} for its rotation"
        );
    }
    let marker_id = timeline
        .get_entity_id("marker__7")
        .expect("expected inline `let t = 7` to produce marker__7");
    assert_eq!(
        timeline.world().read_property_value_or_default(marker_id, rot_field, 0),
        super::super::PropertyValue::F32(1.75),
        "marker__7 should use inline `let t = 7` for its rotation"
    );
    assert!(
        !timeline.env.has_authored_t_binding(),
        "authored_t_binding must be restored after leaving container scope"
    );
}

#[test]
fn spatial_declarations_keep_build_lookup_index_and_face_queries_working() {
    let source = r#"
#0s
stage: Space3D, at: (320, 180), view: ortho(35deg, 25deg) {
    cube: Box3D, size: (80, 60, 40) {
        @top {
            badge: Circle, radius: 8
        }
    }
    drum: Cylinder, radius: 20, height: 40
    orb: Sphere, radius: 15
}
pin_top: Circle, radius: 4, at: cube.faces.top.center
let f = face(cube, "top")
pin_face: Circle, radius: 4, at: f.center
"#;
    let stmts = crate::test_support::parse(source);
    let report = Timeline::build_with_diagnostics(&stmts, &Default::default());
    assert!(
        report.diagnostics.iter().all(|d| !d.is_error()),
        "unexpected build diagnostics: {:?}",
        report.diagnostics
    );
    let tl = report.output;
    assert_eq!(tl.declared_face_hosts.len(), 2);
    assert!(
        tl.env
            .spatial_face_solids
            .as_deref()
            .is_some_and(|m| m.contains_key("cube") && m.contains_key("drum")),
        "Box3D and Cylinder must register in spatial_face_solids"
    );

    // Invalid face queries must still produce the exact build errors.
    let bad_cyl = crate::test_support::parse(
        r#"
#0s
stage: Space3D, at: (320, 180), view: front {
    drum: Cylinder, radius: 20, height: 40
}
let bad = face(drum, "front")
"#,
    );
    let bad_cyl_rep = Timeline::build_with_diagnostics(&bad_cyl, &Default::default());
    assert!(
        bad_cyl_rep
            .diagnostics
            .iter()
            .any(|d| d.message.contains("unknown face 'front' for this solid; valid faces: top, bottom")),
        "expected Cylinder face diagnostic, got: {:?}",
        bad_cyl_rep.diagnostics
    );

    let bad_orb = crate::test_support::parse(
        r#"
#0s
stage: Space3D, at: (320, 180), view: front {
    orb: Sphere, radius: 15
}
let bad = face(orb, "top")
"#,
    );
    let bad_orb_rep = Timeline::build_with_diagnostics(&bad_orb, &Default::default());
    assert!(
        bad_orb_rep
            .diagnostics
            .iter()
            .any(|d| d.message.contains("face requires a declared solid with face slots")),
        "expected non-face-solid diagnostic, got: {:?}",
        bad_orb_rep.diagnostics
    );
}

#[test]
fn sibling_face_slot_can_read_earlier_face_center() {
    // Box3D face slots expand in canonical order (front, back, left, right, top, bottom),
    // so `@top` runs after `@front` and can read `cube.faces.front.center` while `cube`
    // is still processing its inline children.
    let source = r#"
#0s
stage: Space3D, at: (320, 180), view: ortho(35deg, 25deg) {
    cube: Box3D, size: (80, 60, 40) {
        @front {
            badge: Circle, radius: 8
        }
        @top {
            pin: Circle, radius: 4, at: cube.faces.front.center
        }
    }
}
"#;
    let stmts = crate::test_support::parse(source);
    let report = Timeline::build_with_diagnostics(&stmts, &Default::default());
    assert!(
        report.diagnostics.iter().all(|d| !d.is_error()),
        "sibling face slot should resolve cube.faces.front.center without errors: {:?}",
        report.diagnostics
    );
}

#[test]
fn clear_spatial_face_host_removes_face_tracking_entries() {
    let source = r#"
#0s
stage: Space3D, at: (320, 180), view: front {
    cube: Box3D, size: (80, 60, 40) {
        @top {
            badge: Circle, radius: 8
        }
    }
}
"#;
    let stmts = crate::test_support::parse(source);
    let report = Timeline::build_with_diagnostics(&stmts, &Default::default());
    assert!(report.diagnostics.iter().all(|d| !d.is_error()), "{:?}", report.diagnostics);
    let mut tl = report.output;
    let cube_id = tl.get_entity_id("cube").expect("cube entity");
    assert!(tl.env.spatial_face_solids.as_deref().is_some_and(|m| m.contains_key("cube")));
    assert!(tl.declared_face_hosts.contains(&cube_id));

    tl.clear_spatial_face_host("cube", cube_id);
    assert!(!tl.env.spatial_face_solids.as_deref().is_some_and(|m| m.contains_key("cube")));
    assert!(tl.declared_face_hosts.is_empty());
}

#[test]
fn carried_box3d_restores_spatial_face_solids_and_face_hosts() {
    let (stmts, errors) = animatix_syntax::parser::parse_source(
        r#"
# SceneA
#0s
stage: Space3D, at: (320, 180), view: ortho(35deg, 25deg) {
    cube: Box3D, size: (80, 60, 40) {
        @top {
            badge: Circle, radius: 8
        }
    }
}
#1s
persist(target: stage)
play SceneB

# SceneB
#0s
let f = face(cube, "top")
dot_face: Circle, radius: 4, at: f.center
dot_slot: Circle, radius: 4, at: cube.faces.top.center
#1s
"#,
    );
    assert!(errors.is_empty(), "parse errors: {errors:?}");
    let report = crate::composition::Composition::build_with_options(
        &stmts.unwrap(),
        &Default::default(),
        Default::default(),
    );
    assert!(
        report.diagnostics.iter().all(|d| !d.is_error()),
        "SceneB should resolve face(cube, \"top\") and cube.faces.top.center on carried Box3D: {:?}",
        report.diagnostics
    );
    let scene_b = report.output.scenes.get("SceneB").expect("SceneB");
    assert!(
        scene_b
            .timeline
            .env
            .spatial_face_solids
            .as_deref()
            .is_some_and(|m| m.get("cube") == Some(&animatix_core::spatial::SpatialRole::Box)),
        "carried Box3D must restore spatial_face_solids entry"
    );
    let cube_id = scene_b.timeline.get_entity_id("cube").expect("carried cube entity");
    assert!(
        scene_b.timeline.declared_face_hosts.contains(&cube_id),
        "carried Box3D with face child must restore declared_face_hosts entry"
    );
}
