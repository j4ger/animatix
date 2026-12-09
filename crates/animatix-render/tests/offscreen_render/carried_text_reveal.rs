//! A persisted text actor with a word reveal must render its final revealed
//! state at the start of the successor scene.
//!
//! Carry collapses every text tier track to a single t=0 keyframe holding the
//! value sampled at the source boundary (`docs/ecs.md` §5). `char_progress` and
//! the reveal lanes used to be left on the source time axis, so the receiving
//! scene evaluated them at local t=0 and showed the pre-reveal state: an
//! invisible caption. The pixel probe below distinguishes the two behaviours.

use super::*;

const SOURCE: &str = concat!(
    "config { colorscheme: \"paper\", canvas_size: (640, 360), duration: 2s }\n",
    "\n# SceneA\n",
    "#0s\n",
    "caption: Text, text: \"carried words\", font_size: 32, at: (320, 180)\n",
    "reveal_in(target: caption, by: word, stagger: 150ms, duration: 800ms)\n",
    "persist(target: caption)\n",
    "play SceneB\n",
    "\n# SceneB\n",
    "#0s\n",
    "marker: Rect, size: (40, 40), at: (40, 40), color: hex_color(\"333333\")\n",
);

#[test]
fn carried_text_with_a_reveal_shows_its_final_state_at_the_next_scene_start() {
    let Some(mut renderer) = new_renderer() else {
        return;
    };

    let parsed = animatix_syntax::parser::parse_source(SOURCE).0.expect("fixture parses");
    let report = animatix::composition::BuildTarget::build_with_options(
        &parsed,
        &std::collections::HashMap::new(),
        None,
        animatix::timeline::BuildOptions::default(),
    );
    assert!(
        report.diagnostics.iter().all(|diagnostic| !diagnostic.is_error()),
        "fixture build errors: {:?}",
        report.diagnostics
    );
    let animatix::composition::BuildTarget::MultiScene(composition) = report.output else {
        panic!("fixture must build as a multi-scene composition");
    };

    let scene_a = composition.scenes.get("SceneA").expect("SceneA exists");
    let dims_a = scene_a.timeline.canvas_dimensions();
    let pre_reveal = render(&mut renderer, &scene_a.timeline, 0.0, dims_a);
    let pre_ink = dark_ink_in(&pre_reveal, 120, 140, dims_a.width.saturating_sub(120), 220);
    assert!(
        pre_ink < 10,
        "the probe must read an unrevealed caption as empty; pre_ink={pre_ink}"
    );

    let scene_b = composition.scenes.get("SceneB").expect("SceneB exists");
    let carried = scene_b.timeline.world().get_id("caption").expect("caption is carried");
    let text = scene_b.timeline.world().text(carried).expect("carried text tier");
    let progress = text
        .char_progress
        .as_ref()
        .expect("the reveal writes char_progress")
        .evaluate(0);
    assert_eq!(progress, 1.0, "carried reveal must freeze at the final progress");

    let dims = scene_b.timeline.canvas_dimensions();
    let frame = render(&mut renderer, &scene_b.timeline, 0.0, dims);
    let ink = dark_ink_in(&frame, 120, 140, dims.width.saturating_sub(120), 220);
    assert!(
        ink > 100,
        "carried text must render its final revealed state at SceneB t=0; ink={ink}"
    );
}
