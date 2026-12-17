use animatix::timeline::{DebugRenderOptions, EvolveBakeCache, SceneDimensions};

use super::helpers::*;

const WEB_EVOLVE_CACHE_CAP_BYTES: usize = 8 * 1024 * 1024;

fn bob_center_x(built: &BuiltDocument, time_s: f64) -> f64 {
    let target = built.target.as_ref().expect("expected successful build target");
    let BuildTarget::SingleScene(timeline) = target else {
        panic!("expected single-scene target");
    };
    let mut backend = None;
    let program = timeline.evaluate_program_with_debug(
        time_s,
        SceneDimensions::default(),
        DebugRenderOptions::default(),
        &mut backend,
    );
    let rect = program.precise_bounds.get("bob").expect("expected bounds for `bob`");
    (rect.x0 + rect.x1) * 0.5
}

const EVOLVE_V1: &str = r#"
config { duration: 4s }
let stiffness = 4.0

evolve [dt: 1/120, from: 0s, to: 4s, sample_rate: 60] {
  pub state x = 120.0
  state v = 0.0
  v += (-stiffness * x) * dt
  x += v * dt
}

#0s
title: Text, text: "v1", at: (640, 80), color: white
bob: Circle, radius: 14, at: (640, 360), color: blue

always {
  bob.at = (640 + x, 360)
}
"#;

const EVOLVE_V2_UNRELATED_EDITS: &str = r#"
// Unrelated comment lines shifting source spans above `evolve`
// Another comment line
config { duration: 4s }
let stiffness = 4.0

evolve [dt: 1/120, from: 0s, to: 4s, sample_rate: 60] {
  pub state x = 120.0
  state v = 0.0
  v += (-stiffness * x) * dt
  x += v * dt
}

#0s
title: Text, text: "v2 restyled", at: (640, 100), color: yellow
bob: Circle, radius: 22, at: (640, 360), color: red

always {
  bob.at = (640 + x, 360)
}
"#;

#[test]
fn evolve_bake_cache_hits_on_unrelated_edits_and_misses_on_param_change() {
    let cache = Arc::new(EvolveBakeCache::new(WEB_EVOLVE_CACHE_CAP_BYTES));
    let fonts = Arc::new(FontContext::new());

    let doc1 = build_document_with_vars_and_cache(
        EVOLVE_V1,
        &[],
        Arc::clone(&fonts),
        BuildQuality::Draft,
        None,
        &[],
        Some(Arc::clone(&cache)),
    );
    assert!(doc1.result.ok, "initial build failed: {:?}", doc1.result.diagnostics);
    assert_eq!(cache.misses(), 1);
    assert_eq!(cache.hits(), 0);

    // Unrelated styling and comment/line-shift edits must hit EvolveBakeCache.
    let doc2 = build_document_with_vars_and_cache(
        EVOLVE_V2_UNRELATED_EDITS,
        &[],
        Arc::clone(&fonts),
        BuildQuality::Draft,
        None,
        &[],
        Some(Arc::clone(&cache)),
    );
    assert!(doc2.result.ok, "warm rebuild failed: {:?}", doc2.result.diagnostics);
    assert!(cache.hits() >= 1, "unrelated styling/comment edits must hit EvolveBakeCache");
    assert_eq!(cache.hits(), 1);
    assert_eq!(cache.misses(), 1);
    assert_eq!(
        bob_center_x(&doc1, 1.0).to_bits(),
        bob_center_x(&doc2, 1.0).to_bits(),
        "cached rebuild must produce bit-identical simulation position"
    );

    // Changing an evolve parameter must miss and re-bake accurately.
    let v3_changed_param =
        EVOLVE_V2_UNRELATED_EDITS.replace("let stiffness = 4.0", "let stiffness = 9.0");
    let doc3 = build_document_with_vars_and_cache(
        &v3_changed_param,
        &[],
        Arc::clone(&fonts),
        BuildQuality::Draft,
        None,
        &[],
        Some(Arc::clone(&cache)),
    );
    assert!(
        doc3.result.ok,
        "re-bake after param change failed: {:?}",
        doc3.result.diagnostics
    );
    assert_eq!(cache.misses(), 2, "changing evolve parameter must miss cache");
    assert_eq!(cache.hits(), 1);

    let uncached_ref = build_document_with_vars_and_cache(
        &v3_changed_param,
        &[],
        Arc::clone(&fonts),
        BuildQuality::Draft,
        None,
        &[],
        None,
    );
    assert!(uncached_ref.result.ok);
    let x1 = bob_center_x(&doc1, 1.0);
    let x3 = bob_center_x(&doc3, 1.0);
    let x_ref = bob_center_x(&uncached_ref, 1.0);
    assert_eq!(x3.to_bits(), x_ref.to_bits(), "re-baked result must match uncached reference");
    assert!(
        (x3 - x1).abs() > 5.0,
        "re-baked position ({x3}) should differ from old stiffness position ({x1})"
    );
}

#[test]
fn build_prepared_with_cache_reuses_and_invalidates_evolve_series() {
    let cache = Arc::new(EvolveBakeCache::new(WEB_EVOLVE_CACHE_CAP_BYTES));
    let fonts = Arc::new(FontContext::new());

    let prep1 = prepare_document(EVOLVE_V1, &[], &[], None);
    let doc1 = build_prepared_with_cache(
        &prep1,
        Arc::clone(&fonts),
        BuildQuality::Draft,
        None,
        Some(Arc::clone(&cache)),
    );
    assert!(doc1.result.ok, "prepared v1 build failed: {:?}", doc1.result.diagnostics);
    assert_eq!(cache.misses(), 1);
    assert_eq!(cache.hits(), 0);

    let prep2 = prepare_document(EVOLVE_V2_UNRELATED_EDITS, &[], &[], None);
    let doc2 = build_prepared_with_cache(
        &prep2,
        Arc::clone(&fonts),
        BuildQuality::Draft,
        None,
        Some(Arc::clone(&cache)),
    );
    assert!(doc2.result.ok, "prepared v2 build failed: {:?}", doc2.result.diagnostics);
    assert!(cache.hits() >= 1, "prepared rebuild after unrelated edits must hit cache");
    assert_eq!(bob_center_x(&doc1, 1.0).to_bits(), bob_center_x(&doc2, 1.0).to_bits());

    // Changing `dt` modifier on the evolve block must miss and re-bake.
    let v3_changed_dt = EVOLVE_V2_UNRELATED_EDITS.replace("dt: 1/120", "dt: 1/240");
    let prep3 = prepare_document(&v3_changed_dt, &[], &[], None);
    let doc3 = build_prepared_with_cache(
        &prep3,
        Arc::clone(&fonts),
        BuildQuality::Draft,
        None,
        Some(Arc::clone(&cache)),
    );
    assert!(doc3.result.ok, "prepared v3 build failed: {:?}", doc3.result.diagnostics);
    assert_eq!(cache.misses(), 2, "changing evolve dt must miss cache");
}
