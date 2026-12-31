//! Component methods retain lexical scope through plans and scene builds.

use std::path::Path;

use animatix_syntax::module::ModuleGraph;

use crate::composition::BuildTarget;
use crate::timeline::{BuildOptions, Timeline, TrackAccessor};

fn build(source: &str) -> BuildTarget {
    let mut graph = ModuleGraph::new();
    let mut program = graph
        .load_program_with_source(Path::new("virtual:///component_functions.amx"), Some(source))
        .unwrap();
    let diagnostics = program.typecheck();
    assert!(diagnostics.iter().all(|d| !d.is_error()), "{diagnostics:?}");
    let expanded = program.expand_components().expect("component expansion");
    let report = BuildTarget::build_with_options(
        &expanded.statements,
        &program.namespaces,
        None,
        BuildOptions::default()
            .with_function_context(&program.function_context)
            .with_expanded(&expanded),
    );
    assert!(report.diagnostics.iter().all(|d| !d.is_error()), "{:?}", report.diagnostics);
    report.output
}

fn root_widths(timeline: &Timeline) -> Vec<f32> {
    let mut widths = timeline
        .world
        .root_entities()
        .iter()
        .map(|id| timeline.world.geometry(*id).size.get(0, [0.0; 2])[0] * 2.0)
        .collect::<Vec<_>>();
    widths.sort_by(f32::total_cmp);
    widths
}

const CARD: &str = r#"
component Card(width: Num) {
  box: Rect, size: (width, 20), opacity: 1
  fn scaled(factor: Num) { width * factor }
  pub fn resize(factor: Num = 2) { #{ self.size = (scaled(factor), 20) } }
}
"#;

#[test]
fn independent_plan_sites_keep_same_named_component_methods_private() {
    let source = format!(
        r#"{CARD}
let first = #{{ local: Card, width: 10
  local.resize()
}}
let second = #{{ local: Card, width: 20
  local.resize(factor: 3)
}}
#0s
first
second
"#
    );
    let BuildTarget::SingleScene(timeline) = build(&source) else {
        panic!("single scene")
    };
    assert_eq!(root_widths(&timeline), vec![20.0, 60.0]);
    assert!(timeline.world.get_id("local").is_none());
}

#[test]
fn returned_plans_expand_components_and_bind_methods_on_each_mount() {
    let source = format!(
        r#"{CARD}
fn card(authored_width: Num) {{ #{{ local: Card, width: authored_width
  local.resize()
}} }}
#0s
card(15)
card(25)
"#
    );
    let BuildTarget::SingleScene(timeline) = build(&source) else {
        panic!("single scene")
    };
    assert_eq!(root_widths(&timeline), vec![30.0, 50.0]);
}

#[test]
fn scenes_can_reuse_component_labels_with_distinct_method_bindings() {
    let source = format!(
        r#"{CARD}
# One
#0s
card: Card, width: 12
card.resize()
#1s
play Two
# Two
#0s
card: Card, width: 34
card.resize(factor: 3)
"#
    );
    let BuildTarget::MultiScene(composition) = build(&source) else {
        panic!("composition")
    };
    assert_eq!(root_widths(&composition.scenes["One"].timeline), vec![24.0]);
    assert_eq!(root_widths(&composition.scenes["Two"].timeline), vec![102.0]);
}

#[test]
fn imported_scenes_expand_private_component_imports_in_their_defining_modules() {
    use animatix_syntax::module::SourceAccess;
    let mut graph = ModuleGraph::new().with_source_access(SourceAccess::SourcesOnly);
    graph.upsert_source(
        Path::new("/project/ui.amx").to_path_buf(),
        r#"
let secret = 5
fn base() { secret }
pub component Card(width: Num = 10) {
  box: Rect, size: (width, 20), opacity: 1
  pub fn resize() { #{ self.size = (width + base(), 20) } }
}
"#,
    );
    graph.upsert_source(
        Path::new("/project/scenes.amx").to_path_buf(),
        r#"
import "ui.amx" as widgets
# Remote
#0s
card: widgets::Card, width: 20
card.resize()
#1s
"#,
    );
    let program = graph
        .load_program_with_source(
            Path::new("/project/main.amx"),
            Some(
                r#"
import "scenes.amx" as remote
# Intro
#0s
title: Rect, size: (10, 20), opacity: 1
#1s
play remote::Remote
"#,
            ),
        )
        .unwrap();
    let expanded = program.expand_components().expect("component expansion");
    let report = BuildTarget::build_with_options(
        &expanded.statements,
        &program.namespaces,
        None,
        BuildOptions::default()
            .with_function_context(&program.function_context)
            .with_expanded(&expanded),
    );
    assert!(report.diagnostics.iter().all(|d| !d.is_error()), "{:?}", report.diagnostics);
    let BuildTarget::MultiScene(composition) = report.output else {
        panic!("composition")
    };
    assert_eq!(root_widths(&composition.scenes["remote::Remote"].timeline), vec![25.0]);
}

#[test]
fn same_named_inline_children_keep_instance_identity_and_animation_isolated() {
    // Regression for the old component label collector: it collected `body`
    // but not its inline `arm`, so both instances shared the bare `arm` track.
    let BuildTarget::SingleScene(timeline) = build(
        r#"
component Switch(x: Num) {
  body: Group, at: (x, 100), opacity: 1 {
    arm: Line, from: (0, 0), to: (40, 50), opacity: 1
  }
}
a: Switch, x: 100
b: Switch, x: 300
#1s
a.arm.to = (0, 50) [1s]
#3s
b.arm.to = (20, 50) [1s]
"#,
    ) else {
        panic!("single scene")
    };
    let a = timeline.get_entity_id("a.arm").expect("a owns its inline arm");
    let b = timeline.get_entity_id("b.arm").expect("b owns its inline arm");
    assert_ne!(a, b, "same-named children must be distinct entities");
    assert!(timeline.get_entity_id("arm").is_none(), "no unqualified shared child");
    assert_eq!(timeline.world.resolve_path(&["a", "arm"]).as_deref(), Some("a.arm"));
    assert_eq!(timeline.world.resolve_path(&["b", "arm"]).as_deref(), Some("b.arm"));

    let endpoint =
        |entity, time_ms| timeline.world.shape_or_default(entity).line_to.get(time_ms, [0.0; 2]);
    assert_eq!(endpoint(a, 0), [40.0, 50.0]);
    assert_eq!(endpoint(b, 0), [40.0, 50.0]);
    let a_mid = endpoint(a, 1500);
    assert!(a_mid[0] > 0.0 && a_mid[0] < 40.0, "a must move continuously: {a_mid:?}");
    assert_eq!(a_mid[1], 50.0);
    for time_ms in [1000, 1500, 2000, 2500] {
        assert_eq!(endpoint(b, time_ms), [40.0, 50.0], "a must not animate b at {time_ms}");
    }
    let b_mid = endpoint(b, 3500);
    assert!(b_mid[0] > 20.0 && b_mid[0] < 40.0, "b must move continuously: {b_mid:?}");
    assert_eq!(b_mid[1], 50.0);
    for time_ms in [2000, 3000, 3500, 4000] {
        assert_eq!(endpoint(a, time_ms), [0.0, 50.0], "b must not animate a at {time_ms}");
    }
    assert_eq!(endpoint(b, 4000), [20.0, 50.0]);
}

#[test]
fn group_component_uses_instance_domain_and_box_slots_receive_2d_components() {
    let source = r#"
config {canvas_size:(240,160)}
component Carrier() {
  parts: Group { @slot }
}
component Badge() {
  ink: Rect, size:(10,6)
}
#0s
  screen: Carrier, at:(20,30) {
    @parts { mark: Badge }
  }
  view: Space3D, at:(100,80), view:front {
    model: Carrier, xyz:(20,0,5) {
      @parts {
        shell: Box3D, size:(60,40,20) {
          @front { serial: Badge, at:(5,3) }
        }
      }
    }
    empty_model: Carrier
  }
  empty_screen: Carrier
#1s
  empty_screen.at = (11,12)
  empty_model.xyz = (9,8,7)
"#;
    let BuildTarget::SingleScene(tl) = build(source) else {
        panic!("single scene")
    };
    let point = |label, t| {
        tl.actor_world_affine(label, t, Default::default()).unwrap_or_else(|| {
            panic!("{label}, labels: {:?}", tl.actor_labels().collect::<Vec<_>>())
        }) * kurbo::Point::ORIGIN
    };
    assert_eq!(point("empty_screen", 1000), kurbo::Point::new(11., 12.));
    let em = point("empty_model", 1000);
    assert!((em.x - 109.).abs() < 1e-5 && (em.y - 73.).abs() < 1e-5, "em={em:?}");
    assert_eq!(point("mark", 0), kurbo::Point::new(20., 30.));
    let sp = point("serial", 0);
    assert!((sp.x - 125.).abs() < 1e-5 && (sp.y - 78.).abs() < 1e-5, "sp={sp:?}");
}

#[test]
fn canvas_component_declared_loop_parts_stay_in_instance_coordinates() {
    let BuildTarget::SingleScene(timeline) = build(
        r#"
component MarkedPanel {
  panel: Rect, size:(40,20)
  for x, i in {15,25} {
    tick[i]: Rect, at:(x,90), size:(2,8)
  }
}
#0s
  card: MarkedPanel, at:(100,60)
"#,
    ) else {
        panic!("single scene")
    };
    let dims = timeline.canvas_dimensions();
    let point = |label| timeline.actor_world_affine(label, 0, dims).unwrap() * kurbo::Point::ORIGIN;
    assert_eq!(point("card"), kurbo::Point::new(100.0, 60.0));
    assert_eq!(point("card.tick__0"), kurbo::Point::new(115.0, 150.0));
    assert_eq!(point("card.tick__1"), kurbo::Point::new(125.0, 150.0));
}

#[test]
fn model_component_keeps_first_part_and_loop_geometry_in_each_instance() {
    let BuildTarget::SingleScene(timeline) = build(
        r#"
config { canvas_size:(240,160) }
component Tray {
  base: Box3D, xyz:(0,0,-5), size:(66,42,10)
  for x, i in {-24,24} {
    rail[i]: Box3D, xyz:(x,0,2), size:(6,42,4)
  }
  pin: Sphere, xyz:(0,0,6), radius:6,
    contact_shadow:contact(receiver:base.faces.top, footprint:(18,18), fade_height:20)
  pub fn lift() { #{ self.pin.xyz = (0,0,16) [1s] } }
}
#0s
  model: Space3D, at:(120,80), view:front {
    left: Tray, xyz:(-55,0,0)
    right: Tray, xyz:(55,0,0)
  }
#1s
  right.lift()
"#,
    ) else {
        panic!("single scene")
    };
    let entity = |label: &str| {
        timeline
            .get_entity_id(label)
            .unwrap_or_else(|| panic!("{label}: {:?}", timeline.actor_labels().collect::<Vec<_>>()))
    };
    let point = |label: &str, time| {
        timeline.actor_world_affine(label, time, timeline.canvas_dimensions()).unwrap()
            * kurbo::Point::ORIGIN
    };
    for (instance, x) in [("left", 65.0), ("right", 175.0)] {
        assert_eq!(timeline.world.actor_type(entity(instance)), "Group");
        assert_eq!(timeline.world.actor_type(entity(&format!("{instance}.base"))), "Box3D");
        let pin = entity(&format!("{instance}.pin"));
        let receiver = entity(&format!("{instance}.base.faces.top"));
        assert_eq!(timeline.world.contact_casters.get(receiver).unwrap().as_slice(), [pin]);
        for (index, dx) in [-24.0, 24.0].into_iter().enumerate() {
            let rail = format!("{instance}.rail__{index}");
            assert_eq!(timeline.world.hierarchy(entity(&rail)).parent, Some(entity(instance)));
            let rp = point(&rail, 0);
            assert!((rp.x - (x + dx)).abs() < 1e-9 && (rp.y - 78.0).abs() < 1e-9, "rp={rp:?}");
        }
    }
    assert_eq!(point("left.pin", 0), point("left.pin", 2000));
    assert_eq!(point("right.pin", 0).y, 74.0);
    assert!(point("right.pin", 1500).y < 74.0 && point("right.pin", 1500).y > 64.0);
    assert_eq!(point("right.pin", 2000).y, 64.0);
}

#[test]
fn single_primitive_model_component_preserves_its_named_part() {
    let BuildTarget::SingleScene(timeline) = build(
        r#"
component Tray {
  base: Box3D, size:(66,42,10), xyz:(0,0,-5)
}
#0s
  model: Space3D, view:front {
    tray: Tray
    pin: Sphere, xyz:(0,0,6), radius:6,
      contact_shadow:contact(receiver:tray.base.face("top"), footprint:(18,18), fade_height:20)
  }
"#,
    ) else {
        panic!("single scene")
    };
    assert_eq!(timeline.world.actor_type(timeline.get_entity_id("tray").unwrap()), "Group");
    let face = timeline.get_entity_id("tray.base.faces.top").unwrap();
    let pin = timeline.get_entity_id("pin").unwrap();
    assert_eq!(timeline.world.contact_casters.get(face).unwrap().as_slice(), [pin]);
}

#[test]
fn persisting_a_model_freezes_camera_pose_and_face_layout_at_the_handoff() {
    let source = r#"
config { canvas_size:(240,160) }
# Before
#0s
  bench: Space3D, at:(120,80), view:front {
    body: Box3D, size:(50,30,20) {
      @front { badge: Rect, size:(50%,50%) }
    }
  }
  body.size=(80,40,40) [1s]
  body.xyz=(12,0,4) [1s]
  bench.view=ortho(azimuth: 30deg, pitch: 20deg) [1s]
#1s
  persist(target:bench)
# After
#0s
"#;
    let BuildTarget::MultiScene(composition) = build(source) else {
        panic!("multiple scenes")
    };
    let before = &composition.scenes["Before"].timeline;
    let after = &composition.scenes["After"].timeline;
    let dims = before.canvas_dimensions();
    for label in ["bench", "body", "body.faces.front", "badge"] {
        let at_end = before.actor_world_affine(label, 1000, dims).unwrap();
        assert_eq!(after.actor_world_affine(label, 0, dims).unwrap(), at_end, "{label} at handoff");
        assert_eq!(
            after.actor_world_affine(label, 1000, dims).unwrap(),
            at_end,
            "{label} after handoff"
        );
    }
    let geom = after.world.geometry(after.get_entity_id("badge").unwrap());
    assert_eq!(geom.layout_size_get(0), Some([20., 10.]));
}

#[test]
fn named_solid_faces_share_projected_centers_with_dynamic_selection() {
    let BuildTarget::SingleScene(timeline) = build(
        r#"
config { canvas_size:(320,240) }
component Gauge {
  stem: Cylinder, radius:15, height:40, xyz:(0,0,20) {
    @top { stamp: Rect, at:(5,4), size:(3,4) }
  }
  base: Box3D, xyz:(0,0,-4), size:(28,28,8)
}
#0s
  model: Space3D, at:(160,180), view:ortho(pitch: 30deg) {
    still: Gauge, xyz:(-40,0,0)
    gauge: Gauge, xyz:(40,0,0)
  }
  let sampled = gauge.stem.faces.top.center
  fixed: Rect, at:sampled, size:(2,2)
  marker: Rect, size:(2,2)
  reference: Rect, size:(2,2)
  dynamic: Rect, size:(2,2)
  also: Rect, size:(2,2)
  always {
    marker.at = (gauge.stem.faces.top.center.x, gauge.stem.faces.top.center.y)
    reference.at = still.stem.faces.top.center
    let side = "top"
    dynamic.at = face(gauge.stem, side).center
    also.at = gauge.stem.face(side).center
  }
#1s
  gauge.stem.height = 80 [1s]
#2s
  model.view = ortho(azimuth: 0, pitch: -30deg) [1s]
#3s
"#,
    ) else {
        panic!("single scene")
    };
    let dims = timeline.canvas_dimensions();
    for (t, z) in [(3., 60.), (0., 40.), (1.5, 50.), (2.5, 60.), (0., 40.)] {
        let program = timeline.evaluate_program_with_debug(t, dims, Default::default(), &mut None);
        assert!(program.diagnostics.is_empty(), "{:?}", program.diagnostics);
        let position = |label| {
            let actor = program.items.iter().find(|item| item.label == label).unwrap();
            actor.transform * kurbo::Point::ORIGIN
        };
        let cos = if t == 2.5 {
            1.
        } else {
            30f64.to_radians().cos()
        };
        let expected = kurbo::Point::new(200., 180. - z * cos);
        assert!(position("marker").distance(expected) < 1e-4, "{t}: {:?}", position("marker"));
        assert!(position("dynamic").distance(expected) < 1e-4);
        assert!(position("also").distance(expected) < 1e-4);
        assert!(position("reference").distance(kurbo::Point::new(120., 180. - 40. * cos)) < 1e-4);
        assert!(
            position("fixed")
                .distance(kurbo::Point::new(200., 180. - 40. * 30f64.to_radians().cos()))
                < 1e-4
        );
    }
}

#[test]
fn nested_single_part_components_keep_independent_canvas_coordinates() {
    for extra in ["", "decoration: Ellipse, size:(4,4)"] {
        let source = format!(
            r#"
config {{ canvas_size:(400,300) }}
component Tile {{
  ink: Rect, at:(20,30), size:(24,18)
  {extra}
}}
component Card {{
  tile: Tile, at:(40,50)
}}
#0s
  card: Card, at:(180,110)
#1s
  card.tile.ink.at = (30,30) [1s]
#2s
"#,
        );
        let BuildTarget::SingleScene(timeline) = build(&source) else {
            panic!("single scene")
        };
        let dims = timeline.canvas_dimensions();
        let point =
            |label, t| timeline.actor_world_affine(label, t, dims).unwrap() * kurbo::Point::ORIGIN;
        for t in [0, 1500, 2000, 0] {
            assert_eq!(point("card", t), kurbo::Point::new(180., 110.));
            assert_eq!(point("card.tile", t), kurbo::Point::new(220., 160.));
            let x = 240. + ((t as f64 - 1000.) / 1000.).clamp(0., 1.) * 10.;
            assert_eq!(point("card.tile.ink", t), kurbo::Point::new(x, 190.));
        }
    }
}

#[test]
fn nested_single_part_components_keep_independent_model_coordinates() {
    let BuildTarget::SingleScene(timeline) = build(
        r#"
config { canvas_size:(400,300) }
component Piston {
  stem: Cylinder, xyz:(0,0,20), radius:10, height:40
}
component Press {
  piston: Piston, xyz:(20,0,5)
}
#0s
  view: Space3D, at:(200,150), view:front {
    press: Press, xyz:(60,0,0)
  }
#1s
  press.piston.stem.xyz = (10,0,30) [1s]
#2s
"#,
    ) else {
        panic!("single scene")
    };
    let dims = timeline.canvas_dimensions();
    for t in [0, 1500, 2000, 0] {
        let point =
            |label| timeline.actor_world_affine(label, t, dims).unwrap() * kurbo::Point::ORIGIN;
        let pp = point("press");
        assert!((pp.x - 260.).abs() < 1e-9 && (pp.y - 150.).abs() < 1e-9, "pp={pp:?}");
        let piston = point("press.piston");
        assert!((piston.x - 280.).abs() < 1e-5 && (piston.y - 145.).abs() < 1e-5, "{piston:?}");
        let dx = ((t as f64 - 1000.) / 1000.).clamp(0., 1.) * 10.;
        let top = point("press.piston.stem.faces.top");
        assert!(
            (top.x - (280. + dx)).abs() < 1e-5 && (top.y - (105. - dx)).abs() < 1e-5,
            "{top:?}"
        );
    }
}

#[test]
fn conditional_and_mixed_loop_parts_inherit_component_placement() {
    let BuildTarget::SingleScene(timeline) = build(
        r#"
config { canvas_size:(320,240) }
component Part(show: Bool) {
  let enabled = show
  if enabled {
    dot: Rect, at:(18,0), size:(8,8)
  }
  for x, i in {4,8} {
    let pos = (x,15)
    ticks[i]: Rect, at:pos, size:(2,3)
  }
}
#0s
  item: Part, at:(90,100), show:true
  empty: Part, at:(0,0), show:false
  for x, i in {220,260} {
    items[i]: Part, at:(x,80), show:i == 1
  }
#1s
  item.at = (180,150) [1s]
#2s
"#,
    ) else {
        panic!("single scene")
    };
    let dims = timeline.canvas_dimensions();
    assert!(timeline.get_entity_id("empty.dot").is_none());
    assert!(timeline.get_entity_id("items__0.dot").is_none());
    assert_eq!(
        timeline.actor_world_affine("items__1.dot", 0, dims).unwrap() * kurbo::Point::ORIGIN,
        kurbo::Point::new(278., 80.),
    );
    for (t, x, y) in [(0, 90., 100.), (2000, 180., 150.), (0, 90., 100.)] {
        for (label, dx, dy) in [
            ("item.dot", 18., 0.),
            ("item.ticks__0", 4., 15.),
            ("item.ticks__1", 8., 15.),
        ] {
            let p = timeline.actor_world_affine(label, t, dims).unwrap() * kurbo::Point::ORIGIN;
            assert_eq!(p, kurbo::Point::new(x + dx, y + dy), "{label} at {t}");
        }
    }
}

#[test]
fn component_wrapper_size_resolves_body_let_bindings_before_layout_specs() {
    use crate::timeline::taffy_layout::{ChildSizeSpec, SizeSpec};

    let BuildTarget::SingleScene(timeline) = build(
        r#"
config { canvas: (640, 360) }
component Strip(width: Num, depth: Num = 9) {
  strip: Rect((width, depth))
}
component PrintCard() {
  let extent = (136, 100)
  edge: Strip, at: (0, extent[1] / 2), width: extent[0], opacity: 0
  board: Rect(extent)
}
component DirectCard(w: Num) {
  let extent = (w, 50)
  board: Rect(extent)
}
component OuterCard(w: Num) {
  inner: DirectCard(w)
}
#0s
  prints: Row, at: center, gap: 16 {
    first: PrintCard
    second: PrintCard
  }
  direct_a: DirectCard(100)
  direct_b: DirectCard(200)
  outer: OuterCard(160)
"#,
    ) else {
        panic!("single scene")
    };

    let spec_of = |label: &str| {
        let id = timeline.get_entity_id(label).unwrap_or_else(|| panic!("missing '{label}'"));
        timeline.world.geometry(id).size_spec
    };
    assert_eq!(
        spec_of("first"),
        Some(ChildSizeSpec::from_parts(SizeSpec::Fixed(136.0), SizeSpec::Fixed(9.0))),
    );
    assert_eq!(spec_of("second"), spec_of("first"));
    assert_eq!(spec_of("direct_a"), Some(ChildSizeSpec::fixed([50.0, 25.0])));
    assert_eq!(spec_of("direct_b"), Some(ChildSizeSpec::fixed([100.0, 25.0])));
    assert_eq!(spec_of("outer"), Some(ChildSizeSpec::fixed([80.0, 25.0])));
}
