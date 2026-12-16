#![allow(unused_imports, dead_code)]

pub(super) use std::collections::HashMap;

pub(super) use animatix_syntax::module::ModuleGraph;
pub(super) use animatix_syntax::parser::parse_source;

pub(super) use super::super::*;
pub(super) use crate::test_support::temp_dir;
pub(super) use crate::timeline::camera::CAMERA_TARGET;
pub(super) use tempfile::TempDir;

// Fixtures

/// Parse `source` and build through the canonical composition path.
pub(super) fn build_composition(source: &str) -> BuildReport<Composition> {
    let parsed = parse_source(source).0.expect("source parses");
    Composition::build_test(&parsed, &HashMap::new())
}

/// [`BuildTarget`] dispatch, for tests that care which mode was produced.
pub(super) fn build_target(source: &str) -> BuildReport<BuildTarget> {
    let parsed = parse_source(source).0.expect("source parses");
    BuildTarget::build_test(&parsed, &HashMap::new())
}

pub(super) fn assert_no_errors<T>(report: &BuildReport<T>) {
    let errors: Vec<_> = report.diagnostics.iter().filter(|d| d.is_error()).collect();
    assert!(errors.is_empty(), "errors: {errors:?}");
}

pub(super) fn has_code<T>(report: &BuildReport<T>, code: DiagnosticCode) -> bool {
    report.diagnostics.iter().any(|d| d.code == code)
}

pub(super) fn scene<'a>(comp: &'a Composition, name: &str) -> &'a CompositionScene {
    comp.scenes.get(name).unwrap_or_else(|| panic!("scene `{name}`"))
}

pub(super) fn assert_track(scene: &CompositionScene, label: &str) {
    assert!(
        scene.timeline.world.tracks.contains_key(label),
        "{}: `{label}` track must exist",
        scene.name
    );
}

pub(super) fn assert_root(scene: &CompositionScene, label: &str) {
    let id = scene
        .timeline
        .get_entity_id(label)
        .unwrap_or_else(|| panic!("`{label}` entity"));
    assert!(scene.timeline.world.is_root(id), "{}: `{label}` must be re-rooted", scene.name);
}

pub(super) fn assert_actor_type(scene: &CompositionScene, label: &str, ty: &str) {
    assert_track(scene, label);
    let id = scene.timeline.world.tracks.get_id(label).unwrap();
    assert_eq!(
        scene.timeline.world.actor_type(id),
        ty,
        "{}: carried `{label}` must stay {ty}",
        scene.name
    );
}

/// Stage `scenes.amx` and an importing `main.amx` with `play_line`.
pub(super) fn build_cross_file(
    tag: &str,
    scenes: &str,
    play_line: &str,
) -> (TempDir, BuildReport<Composition>) {
    let dir = temp_dir(tag);
    let scenes_file = dir.path().join("scenes.amx");
    let main_file = dir.path().join("main.amx");
    std::fs::write(&scenes_file, scenes).unwrap();
    std::fs::write(
        &main_file,
        format!(
            "import \"{}\" as scenes\n\n# Intro\n#0s\ntitle: Text, text: \"Welcome\"\n{play_line}\n",
            scenes_file.display()
        ),
    )
    .unwrap();
    let mut graph = ModuleGraph::new();
    let program = graph.load_program(&main_file).unwrap();
    let expanded = program.expand_components().expect("component expansion");
    (
        dir,
        Composition::build_with_options(
            &expanded.statements,
            &program.namespaces,
            crate::timeline::BuildOptions::default()
                .with_function_context(&program.function_context)
                .with_expanded(&expanded),
        ),
    )
}

/// The 500 ms window before `intro_dur` is where a `play` transition overlaps
/// backwards into the outgoing scene.
pub(super) fn blend_in_window(comp: &Composition, intro_dur: f64) -> TransitionBlend {
    (0..40)
        .find_map(|step| {
            let t = intro_dur - 0.45 + f64::from(step) * 0.01;
            comp.evaluate(t).2.filter(|b| b.progress > 0.0 && b.progress < 1.0)
        })
        .expect("a 500ms fade must open a blend window")
}
