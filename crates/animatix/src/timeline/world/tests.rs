use super::*;

#[test]
fn spawn_returns_stable_ids_and_keeps_stores_aligned() {
    let mut world = World::new();
    let a = world.spawn("a", "Rect");
    let b = world.spawn("b", "Rect");
    assert_eq!(a.index(), 0);
    assert_eq!(b.index(), 1);
    assert_eq!(world.len(), 2);
    assert_eq!(world.hierarchy.len(), 2);
    assert_eq!(world.caps.len(), 2, "caps stays slot-aligned");
    assert_eq!(world.behavior.len(), 2, "behavior stays slot-aligned");
    assert_eq!(world.is_root.len(), 2, "is_root stays slot-aligned");
    // Optional sparse stores grow lazily on first write rather than on spawn.
    assert_eq!(world.plot_payload.len(), 0, "unused optional store stays empty");
    assert_eq!(world.svg_payload.len(), 0, "unused optional store stays empty");
    assert_eq!(world.image_payload.len(), 0, "unused optional store stays empty");
    assert_eq!(world.container_layout.len(), 0);
    assert_eq!(world.coordinate_frame.len(), 0);
    assert_eq!(world.local_bounds.len(), 0);
    assert_eq!(world.label(a), Some("a"));
    assert_eq!(world.get_id("b"), Some(b));

    assert_eq!(world.spawn("a", "Ellipse"), a);
    assert_eq!(world.len(), 2);
    assert_eq!(world.actor_type(a), "Rect");
}

#[test]
fn spawn_replacing_keeps_the_id_and_resets_hierarchy() {
    let mut world = World::new();
    let parent = world.spawn("parent", "Rect");
    let id = world.spawn("box", "Rect");
    world.link(parent, id);
    assert_eq!(world.hierarchy(id).parent, Some(parent));

    world.spawn_replacing("box", "Ellipse");
    assert_eq!(world.get_id("box"), Some(id));
    assert_eq!(world.hierarchy(id), &SceneHierarchyComponent::default());
    assert_eq!(world.actor_type(id), "Ellipse");
    assert!(!world.hierarchy(parent).children.contains(&id));
    assert!(world.is_root(id));
}

#[test]
fn spawn_replacing_detaches_former_children_without_promoting_ghost_roots() {
    let mut world = World::new();
    let parent = world.spawn("group", "Group");
    let child_a = world.spawn("a", "Rect");
    let child_b = world.spawn("b", "Circle");
    world.link(parent, child_a);
    world.link(parent, child_b);
    assert_eq!(world.hierarchy(child_a).parent, Some(parent));
    assert_eq!(world.hierarchy(child_b).parent, Some(parent));

    let replaced = world.spawn_replacing("group", "Rect");
    assert_eq!(replaced, parent);
    assert!(world.hierarchy(parent).children.is_empty());
    assert_eq!(world.hierarchy(child_a).parent, None);
    assert_eq!(world.hierarchy(child_b).parent, None);
    assert!(!world.is_root(child_a), "detached former child must not become a ghost root");
    assert!(!world.is_root(child_b), "detached former child must not become a ghost root");
}

#[test]
fn spawn_replacing_clears_the_coordinate_frame() {
    let mut world = World::new();
    let id = world.spawn("g", "Graph");
    world.coordinate_frame.insert(
        id,
        CoordinateFrameComponent {
            x_domain: [0.0, 4.0],
            ..CoordinateFrameComponent::default()
        },
    );
    assert!(world.coordinate_frame(id).is_some());

    let replacement = world.spawn_replacing("g", "Graph");
    assert_eq!(replacement, id, "replacement keeps the entity id");
    assert!(
        world.coordinate_frame(id).is_none(),
        "spawn_replacing must not inherit the previous scene's frame"
    );
}

#[test]
fn plan_ownership_is_slot_aligned_cloned_and_cleared_on_replacement() {
    let mut world = World::new();
    let private = world.spawn("private", "Rect");
    let caller = world.spawn("caller", "Rect");
    let ownership = PlanOwnership::new(41);
    let methods = MethodTableId::new(7);
    world.view_mut(private).unwrap().set_plan_ownership(ownership);
    world.view_mut(private).unwrap().set_method_table_id(methods);
    world.view_mut(private).unwrap().set_public_prop(
        "reading".to_string(),
        caller,
        "value".to_string(),
    );
    world
        .view_mut(private)
        .unwrap()
        .set_default_public_prop(caller, "value".to_string());

    assert_eq!(world.plan_ownership(private), Some(ownership));
    assert_eq!(world.view(private).unwrap().plan_ownership(), Some(ownership));
    assert_eq!(world.method_table_id(private), Some(methods));
    assert_eq!(world.view(private).unwrap().method_table_id(), Some(methods));
    assert_eq!(
        world.public_props(private).and_then(|p| p.aliases.get("reading")),
        Some(&(caller, "value".to_string()))
    );
    assert_eq!(
        world.public_props(private).and_then(|p| p.default_prop.as_ref()),
        Some(&(caller, "value".to_string()))
    );
    assert_eq!(world.plan_ownership(caller), None);
    assert!(world.plan_ownership.len() > private.index());
    assert!(world.method_table_id.len() > private.index());
    assert!(world.public_props.len() > private.index());

    let snapshot = world.clone();
    assert_eq!(snapshot.plan_ownership(private), Some(ownership));
    assert_eq!(snapshot.method_table_id(private), Some(methods));
    assert_eq!(
        snapshot.public_props(private).and_then(|p| p.aliases.get("reading")),
        Some(&(caller, "value".to_string()))
    );
    assert_eq!(
        snapshot.public_props(private).and_then(|p| p.default_prop.as_ref()),
        Some(&(caller, "value".to_string()))
    );
    assert_eq!(snapshot.plan_ownership(caller), None);

    world.spawn_replacing("private", "Ellipse");
    assert_eq!(world.plan_ownership(private), None);
    assert_eq!(world.method_table_id(private), None);
    assert_eq!(world.public_props(private), None);
    world.clear();
    assert!(world.plan_ownership.is_empty());
    assert!(world.method_table_id.is_empty());
    assert!(world.public_props.is_empty());
}

#[test]
fn views_resolve_by_label_and_id() {
    let world = {
        let mut world = World::new();
        world.spawn("a", "Rect");
        world.spawn("b", "Text");
        world
    };
    assert_eq!(world.entity("b").unwrap().id().index(), 1);
    assert_eq!(world.view(EntityId(0)).unwrap().label(), "a");
    assert!(world.entity("missing").is_none());
    assert!(world.view(EntityId(9)).is_none());
    assert_eq!(world.views().count(), 2);
}

#[test]
fn clear_drops_entities_and_components() {
    let mut world = World::new();
    world.spawn("a", "Rect");
    world.clear();
    assert!(world.is_empty());
    assert!(world.hierarchy.is_empty());
    assert!(world.caps.is_empty());
    assert!(world.behavior.is_empty());
    assert!(world.container_layout.is_empty());
    assert!(world.coordinate_frame.is_empty());
    assert!(world.local_bounds.is_empty());
}

#[test]
fn local_bounds_accessors_and_resets_on_replacement() {
    let mut world = World::new();
    let id = world.spawn("box", "Rect");
    assert_eq!(world.local_bounds(id), None);
    assert_eq!(world.view(id).unwrap().local_bounds(), None);

    let rect = kurbo::Rect::new(-50.0, -25.0, 50.0, 25.0);
    world.set_local_bounds(id, rect);
    assert_eq!(world.local_bounds(id), Some(rect));
    assert_eq!(world.view(id).unwrap().local_bounds(), Some(rect));

    world.spawn_replacing("box", "Rect");
    assert_eq!(world.local_bounds(id), None, "replacement clears local_bounds");
    assert_eq!(world.view(id).unwrap().local_bounds(), None);
}

#[test]
fn declaration_span_is_a_component_and_resets_on_replacement() {
    let mut world = World::new();
    let id = world.spawn("box", "Rect");
    world.set_decl_span(id, animatix_syntax::ast::Span::new(1, 1, 1, 10));
    assert_eq!(world.decl_span(id).map(|s| s.start_line), Some(1));

    world.spawn_replacing("box", "Rect");
    assert!(world.decl_span(id).is_none(), "replacement starts from a clean span");
}

#[test]
fn entity_meta_defaults_and_resets_on_replacement() {
    for (label, first_seen, changed_flags) in [("box", 100, true), ("direct", 250, false)] {
        let mut world = World::new();
        let id = world.spawn(label, "Rect");
        assert!(world.meta(id).visible);
        assert!(!world.meta(id).locked);
        assert!(world.meta(id).camera_follow);
        assert_eq!(world.meta(id).parallax, 1.0);
        world.meta_mut(id).visible = false;
        assert!(!world.meta(id).visible);
        assert_eq!(world.first_seen(id), u64::MAX);
        world.meta_mut(id).locked = changed_flags;
        world.meta_mut(id).hidden_by_default = changed_flags;
        world.set_first_seen(id, first_seen);
        assert_eq!(world.first_seen(id), first_seen);
        world.set_first_seen(id, 900);
        assert_eq!(world.first_seen(id), first_seen, "first sighting wins");
        world.spawn_replacing(label, "Rect");
        let meta = world.meta(id);
        assert!(meta.visible, "replacement starts visible");
        assert!(!meta.locked, "replacement starts unlocked");
        assert!(!meta.hidden_by_default, "replacement starts revealed");
        assert_eq!(world.first_seen(id), u64::MAX, "replacement starts unseen");
    }
}

#[test]
fn resolve_path_prefers_direct_labels_then_walks_the_hierarchy() {
    let mut world = World::new();
    let parent = world.spawn("card", "Group");
    let child = world.spawn("title", "Text");
    world.link(parent, child);

    assert_eq!(world.resolve_path(&["title"]).as_deref(), Some("title"));
    assert_eq!(world.resolve_path(&["card", "title"]).as_deref(), Some("title"));
    assert_eq!(world.resolve_path(&["missing"]), None);
    assert_eq!(world.resolve_path(&["card", "missing"]), None);
    assert_eq!(world.resolve_path(&[]), None);

    // A flat label that itself contains dots wins over the hierarchy walk.
    world.spawn("card.title", "Text");
    assert_eq!(world.resolve_path(&["card", "title"]).as_deref(), Some("card.title"));
}

#[test]
fn actor_queries_follow_live_placement_and_distinguish_solid_slots() {
    use animatix_core::actor_query::{Access, Operation, SlotName, Support};
    use animatix_core::spatial::Domain;

    let mut world = super::World::default();
    let stage = world.spawn("stage", "Space3D");
    let group = world.spawn("group", "Group");
    let drum = world.spawn("drum", "Cylinder");
    world.link(stage, drum);
    assert_eq!(world.placement_domain(stage), Some(Domain::Canvas));
    assert_eq!(world.placement_domain(drum), Some(Domain::Model));
    assert!(world.insertable_types(Some(drum), SlotName::Face("top")).any(|ty| ty == "Text"));
    assert_eq!(world.insertable_types(Some(drum), SlotName::Default).count(), 0);
    let keyframe = |name| Operation::Property(name, Access::KeyframeWrite);
    assert_eq!(world.supports(group, keyframe("at")), Support::Allowed);
    world.link(stage, group);
    assert_eq!(world.supports(group, keyframe("at")), Support::Allowed);
    assert!(!world.query_supporting(keyframe("xyz")).any(|id| id == group));
    world.unlink(group);
    assert_eq!(world.supports(group, keyframe("at")), Support::Allowed);
}

#[test]
fn spawn_replacing_prunes_old_contact_caster() {
    let mut world = super::World::default();
    let receiver = world.spawn("floor", "Rect");
    let caster = world.spawn("box", "Rect");
    let other = world.spawn("other", "Rect");

    world
        .contact_shadows
        .insert(caster, crate::timeline::contact_shadow::ContactShadow::for_test(receiver));
    world.contact_casters.insert(receiver, vec![caster, other]);

    let replaced = world.spawn_replacing("box", "Ellipse");
    assert_eq!(replaced, caster);
    assert!(world.contact_shadows.get(caster).is_none());
    assert_eq!(world.contact_casters.get(receiver).map(Vec::as_slice), Some(&[other][..]));
}
