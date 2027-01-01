//! Wave 1 tests for unified `@slot` SSOT, `Extrude @top/@bottom` face slots,
//! and `Callout`/`Brace @label` content slots.

use super::support::{build, build_timeline};
use crate::timeline::SceneDimensions;
use crate::timeline::behavior::builtin::annotation::{
    resolve_brace_label_anchor, resolve_callout_label_anchor,
};
use crate::timeline::callout_geometry::CalloutGeometry;

const DIMS: SceneDimensions = SceneDimensions {
    width: 640,
    height: 360,
};

#[test]
fn extrude_top_and_bottom_slots_build_place_and_project() {
    let source = r#"
#0s
  stage: Space3D, anchor: center, view: ortho(0, 0) {
    prism: Extrude, depth: 60 {
      profile: Rect, size: (120, 80)
      @top {
        top_label: Text("TOP"), font_size: 20
      }
      @bottom {
        bot_label: Text("BOT"), font_size: 20
      }
    }
  }
"#;
    let timeline = build_timeline(source);
    let scene = timeline.evaluate(0.0, DIMS);
    assert!(
        !scene.draws().is_empty(),
        "expected Extrude with @top/@bottom to render draw commands"
    );

    // Check synthesized face children exist with distinct entity IDs.
    let top_id = timeline.world.get_id("prism.faces.top").expect("prism.faces.top should exist");
    let bot_id = timeline
        .world
        .get_id("prism.faces.bottom")
        .expect("prism.faces.bottom should exist");
    assert_ne!(top_id, bot_id);

    // Profile child must remain intact and not be duplicated/contaminated by face slots.
    let prism_id = timeline.world.get_id("prism").expect("prism should exist");
    let child_labels: Vec<&str> = timeline.world.child_labels(prism_id).collect();
    assert!(
        child_labels.contains(&"profile"),
        "expected profile child on Extrude, got {child_labels:?}"
    );
    assert!(
        child_labels.contains(&"prism.faces.top"),
        "expected prism.faces.top child on Extrude, got {child_labels:?}"
    );
    assert!(
        child_labels.contains(&"prism.faces.bottom"),
        "expected prism.faces.bottom child on Extrude, got {child_labels:?}"
    );

    // Verify face centers project through a second actor referencing them.
    let proj_source = r#"
#0s
  stage: Space3D, anchor: center, view: ortho(0, 0) {
    prism: Extrude, depth: 60 {
      profile: Rect, size: (120, 80)
      @top {
        top_label: Text("TOP"), font_size: 20
      }
      @bottom {
        bot_label: Text("BOT"), font_size: 20
      }
    }
  }
  top_pin: Circle(4), at: prism.faces.top.center
  bot_pin: Circle(4), at: prism.faces.bottom.center
"#;
    let proj_tl = build_timeline(proj_source);
    let proj_scene = proj_tl.evaluate(0.0, DIMS);
    assert!(!proj_scene.draws().is_empty());
}

#[test]
fn extrude_rejects_invalid_and_duplicate_face_slots() {
    let invalid_slot = r#"
#0s
  stage: Space3D, anchor: center {
    prism: Extrude, depth: 40 {
      profile: Rect, size: (80, 60)
      @front {
        bad: Text("NO")
      }
    }
  }
"#;
    let report = build(invalid_slot);
    assert!(
        report.diagnostics.iter().any(|d| d.is_error()),
        "expected error for invalid @front slot on Extrude, got {:?}",
        report.diagnostics
    );

    let duplicate_slot = r#"
#0s
  stage: Space3D, anchor: center {
    prism: Extrude, depth: 40 {
      profile: Rect, size: (80, 60)
      @top {
        a: Text("A")
      }
      @top {
        b: Text("B")
      }
    }
  }
"#;
    let dup_report = build(duplicate_slot);
    assert!(
        dup_report.diagnostics.iter().any(|d| d.is_error()),
        "expected error for duplicate @top slot on Extrude, got {:?}",
        dup_report.diagnostics
    );
}

#[test]
fn callout_and_brace_label_slots_build_and_position_at_anchor() {
    let source = r#"
#0s
  note: Callout, from: (100, 100), to: (220, 180) {
    @label {
      eq: Math("x^2")
    }
  }
  br: Brace, from: (300, 120), to: (460, 120) {
    @label {
      row: Row {
        t: Text("L")
        c: Circle(4)
      }
    }
  }
#1s
  note.to = (260, 220)
  br.to = (500, 120)
"#;
    let timeline = build_timeline(source);
    let note_id = timeline.world.get_id("note").expect("note should exist");
    let br_id = timeline.world.get_id("br").expect("br should exist");
    assert!(
        timeline.world.geometry(note_id).extras().is_some_and(|e| e.has_label_slot),
        "Callout should have has_label_slot = true"
    );
    assert!(
        timeline.world.geometry(br_id).extras().is_some_and(|e| e.has_label_slot),
        "Brace should have has_label_slot = true"
    );

    // Evaluate at t=0 and t=1 to ensure both frames render cleanly without errors.
    let s0 = timeline.evaluate(0.0, DIMS);
    let s1 = timeline.evaluate(1.0, DIMS);
    assert!(!s0.draws().is_empty());
    assert!(!s1.draws().is_empty());

    // Sanity check anchor helpers return distinct positions when endpoints move.
    let geom = CalloutGeometry {
        to: [220.0, 180.0],
        from: [100.0, 100.0],
        label_point: [220.0, 230.0],
        is_targeted: false,
        target_centre: [0.0, 0.0],
        target_half: [0.0, 0.0],
        standoff: 0.0,
        place: crate::timeline::animation_track::CalloutPlace::Top,
    };
    let a0 = resolve_callout_label_anchor(None, &geom, [100.0, 100.0], [220.0, 180.0], [0.0, 0.0]);
    let a1 = resolve_callout_label_anchor(None, &geom, [100.0, 100.0], [260.0, 220.0], [0.0, 0.0]);
    assert_ne!(a0, a1);

    let b0 = resolve_brace_label_anchor([380.0, 120.0], [0.0, -1.0], 12.0);
    let b1 = resolve_brace_label_anchor([400.0, 120.0], [0.0, -1.0], 12.0);
    assert_ne!(b0, b1);
}

#[test]
fn callout_and_brace_reject_invalid_label_slot_combinations() {
    let cases = [
        (
            "callout label prop + @label slot",
            r#"
#0s
  note: Callout, from: (0, 0), to: (100, 100), label: "foo" {
    @label {
      t: Text("bar")
    }
  }
"#,
        ),
        (
            "callout empty @label",
            r#"
#0s
  note: Callout, from: (0, 0), to: (100, 100) {
    @label {
    }
  }
"#,
        ),
        (
            "callout duplicate @label",
            r#"
#0s
  note: Callout, from: (0, 0), to: (100, 100) {
    @label {
      a: Text("A")
    }
    @label {
      b: Text("B")
    }
  }
"#,
        ),
        (
            "brace unknown @foo",
            r#"
#0s
  br: Brace, from: (0, 0), to: (100, 0) {
    @foo {
      a: Text("A")
    }
  }
"#,
        ),
    ];

    for (name, src) in cases {
        let report = build(src);
        assert!(
            report.diagnostics.iter().any(|d| d.is_error()),
            "expected error for case '{name}', got {:?}",
            report.diagnostics
        );
    }
}
