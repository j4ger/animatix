//! Regression tests: a re-declaration must not drop authored plan tracks.
//!
//! Plan slots are lazy now: a write creates the slot and later declarations
//! leave it in place, so re-declaration preserves every authored keyframe by
//! construction. These tests pin that contract for the properties that used to
//! be silently discarded when a rebuilt plan replaced the old one.

use super::support::build_clean;

#[test]
fn re_declaration_keeps_u32_plan_track() {
    let timeline = build_clean(
        r##"
#0s
caption: Captions, max_lines: 3

#2s
caption: Captions, color: red
"##,
    );
    let id = timeline.world().get_id("caption").expect("caption entity");
    assert_eq!(
        timeline.world().property_plan(id).sample_u32_prop("max_lines", 2000, 2),
        3,
        "max_lines authored at #0s must survive the #2s re-declaration"
    );
}

#[test]
fn re_declaration_keeps_f32_plan_track() {
    let timeline = build_clean(
        r##"
#0s
box: Rect, elevation: 4

#1s
box: Rect, color: red
"##,
    );
    let id = timeline.world().get_id("box").expect("box entity");
    let plan = timeline.world().property_plan(id);
    assert_eq!(
        plan.sample_f32_prop("elevation", 0, 0.0),
        4.0,
        "elevation authored at #0s must still read at 0ms"
    );
    assert_eq!(
        plan.sample_f32_prop("elevation", 1000, 0.0),
        4.0,
        "elevation authored at #0s must survive the #1s re-declaration"
    );
}

#[test]
fn type_changing_re_declaration_keeps_still_applicable_plan_track() {
    let timeline = build_clean(
        r##"
#0s
box: Rect, elevation: 4

#1s
box: Ellipse, color: red
"##,
    );
    let id = timeline.world().get_id("box").expect("box entity");
    assert_eq!(
        timeline.world().property_plan(id).sample_f32_prop("elevation", 1000, 0.0),
        4.0,
        "a property still applicable after Rect -> Ellipse must keep its track"
    );
}
