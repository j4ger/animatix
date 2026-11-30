use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use animatix::timeline::{SceneDimensions, Timeline};
use animatix_syntax::ast::{Expr, Property, Stmt, Time};
use animatix_syntax::diagnostics::{DiagnosticCode, DiagnosticPhase};

use super::DocumentSession;
use super::load::extension_manifest_for_path;
use super::save::{
    atomic_write, clear_recovery, recovery_is_newer, recovery_is_newer_than, recovery_path,
    write_recovery,
};
use super::timing::{timeline_duration_seconds, timeline_keyframe_times_s};
use crate::error::GuiError;

fn temp_project_dir(name: &str) -> Result<PathBuf, GuiError> {
    let unique = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .expect("system time should be after unix epoch")
        .as_nanos();
    let dir = std::env::temp_dir().join(format!(
        "animatix_gui_{}_{}_{}",
        name,
        std::process::id(),
        unique
    ));
    fs::create_dir_all(&dir).map_err(|err| GuiError::Io {
        path: dir.clone(),
        source: err,
    })?;
    Ok(dir)
}

fn write_file(path: &Path, contents: &str) -> Result<(), GuiError> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|err| GuiError::Io {
            path: parent.to_path_buf(),
            source: err,
        })?;
    }
    fs::write(path, contents).map_err(|err| GuiError::Io {
        path: path.to_path_buf(),
        source: err,
    })?;
    Ok(())
}

#[test]
fn save_and_reopen_preserve_quoted_text_and_typst_payloads() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("scene.amx");
    fs::write(&path, "#0s\n").unwrap();
    let mut document = DocumentSession::load(path.clone()).unwrap();
    let source = r#"// Retain this comment.
title: Text, text: "C:\tmp\file, \"quoted\", \n", opacity: 1
formula: Typst, text: "Price: \$10", opacity: 1
"#;
    document.set_source_text(source.into());
    document.save_to_disk().unwrap();
    let reopened = DocumentSession::load(path).unwrap();
    assert_eq!(reopened.source_text, source);
}

#[test]
fn duration_scans_latest_track_keyframe() {
    let ast = vec![
        Stmt::Keyframe {
            cue_group: None,
            time: Time::Seconds(0.0),
            body: vec![Stmt::ActorDecl {
                is_pub: false,
                is_anonymous: false,
                label: "box".to_string(),
                array_index: None,
                ty: "Rect".to_string(),
                props: vec![Property::new(
                    "size",
                    animatix_syntax::ast::Expr::Tuple(vec![
                        animatix_syntax::ast::Expr::Num(100.0),
                        animatix_syntax::ast::Expr::Num(100.0),
                    ]),
                )],
                modifiers: vec![],
                children: vec![],
                span: None,
            }],
            span: None,
        },
        Stmt::RelativeKeyframe {
            cue_group: None,
            offset: Time::Seconds(2.0),
            body: vec![Stmt::Assignment {
                target: vec![animatix_syntax::ast::TargetSegment::Static(
                    "box".to_string(),
                )],
                property: "scale".to_string(),
                value: animatix_syntax::ast::Expr::Num(0.5),
                modifiers: vec![],
                easing: None,
                value_span: None,
                span: None,
            }],
            span: None,
        },
    ];

    let timeline = Timeline::build(&ast);
    assert_eq!(timeline_duration_seconds(Some(&timeline), None), 2.0);
}

#[test]
fn scene_dimensions_use_config_canvas_size_when_present() {
    let ast = vec![Stmt::Config {
        settings: vec![Property::new(
            "canvas_size",
            Expr::Tuple(vec![Expr::Num(1280.0), Expr::Num(720.0)]),
        )],
        span: None,
    }];

    assert_eq!(
        Timeline::build(&ast).canvas_dimensions(),
        SceneDimensions {
            width: 1280,
            height: 720,
        }
    );
}

#[test]
fn scene_dimensions_fall_back_to_default_when_missing() {
    let ast = vec![Stmt::Comment("no config".to_string(), None)];

    assert_eq!(Timeline::build(&ast).canvas_dimensions(), SceneDimensions::default());
}

#[test]
fn timeline_keyframe_times_handles_missing_and_empty_timeline() {
    let missing = timeline_keyframe_times_s(None, None, None);
    assert!(missing.is_empty(), "expected empty vec, got {missing:?}");

    let ast: Vec<Stmt> = vec![];
    let timeline = Timeline::build(&ast);
    let times = timeline_keyframe_times_s(Some(&timeline), None, None);
    // Empty AST still produces a default background_color keyframe at t=0
    assert_eq!(times, vec![0.0], "expected [0.0] (default bg keyframe), got {times:?}");
}

#[test]
fn timeline_keyframe_times_are_sorted_and_deduped() {
    let ast = vec![
        Stmt::Keyframe {
            cue_group: None,
            time: Time::Seconds(0.0),
            body: vec![Stmt::ActorDecl {
                is_pub: false,
                is_anonymous: false,
                label: "box".to_string(),
                array_index: None,
                ty: "Rect".to_string(),
                props: vec![Property::new(
                    "size",
                    Expr::Tuple(vec![Expr::Num(100.0), Expr::Num(100.0)]),
                )],
                modifiers: vec![],
                children: vec![],
                span: None,
            }],
            span: None,
        },
        Stmt::RelativeKeyframe {
            cue_group: None,
            offset: Time::Seconds(1.0),
            body: vec![Stmt::Assignment {
                target: vec![animatix_syntax::ast::TargetSegment::Static(
                    "box".to_string(),
                )],
                property: "scale".to_string(),
                value: Expr::Num(0.5),
                modifiers: vec![],
                easing: None,
                value_span: None,
                span: None,
            }],
            span: None,
        },
        Stmt::RelativeKeyframe {
            cue_group: None,
            offset: Time::Seconds(1.0),
            body: vec![Stmt::Assignment {
                target: vec![animatix_syntax::ast::TargetSegment::Static(
                    "box".to_string(),
                )],
                property: "stroke_width".to_string(),
                value: Expr::Num(4.0),
                modifiers: vec![],
                easing: None,
                value_span: None,
                span: None,
            }],
            span: None,
        },
        Stmt::RelativeKeyframe {
            cue_group: None,
            offset: Time::Seconds(1.5),
            body: vec![Stmt::Assignment {
                target: vec![animatix_syntax::ast::TargetSegment::Static(
                    "box".to_string(),
                )],
                property: "scale".to_string(),
                value: Expr::Num(1.0),
                modifiers: vec![],
                easing: None,
                value_span: None,
                span: None,
            }],
            span: None,
        },
    ];

    let timeline = Timeline::build(&ast);
    let times = timeline_keyframe_times_s(Some(&timeline), None, None);
    assert!(times.contains(&0.0), "missing 0.0, got {times:?}");
    assert!(times.contains(&1.0), "missing 1.0, got {times:?}");
    assert!(times.contains(&2.0), "missing 2.0, got {times:?}");
    assert!(times.contains(&3.5), "missing 3.5, got {times:?}");
    let mut sorted = times.clone();
    sorted.sort_by(f64::total_cmp);
    sorted.dedup();
    assert_eq!(times, sorted, "times are not sorted and deduped");
}

#[test]
fn rebuild_uses_expanded_program_pipeline_for_imported_components() {
    let dir = temp_project_dir("document_rebuild_components").unwrap();
    let entry = dir.join("scene.amx");
    let library = dir.join("components.amx");

    write_file(
        &library,
        r#"
pub component MetricCard(title: Str = "Default") {
frame: Rect, size: (240, 120), color: blue
title_text: Text { text: title, at: (0, -20) }
badge: Ellipse, radius_x: 12, radius_y: 12, color: gold
badge.color = red
}
"#,
    )
    .unwrap();

    write_file(
        &entry,
        r#"
config { canvas_size: (1280, 720) }
import "./components.amx"

card: MetricCard, title: "Latency"
"#,
    )
    .unwrap();

    let document = DocumentSession::load(entry).expect("document should rebuild");
    let timeline = document.timeline.as_ref().expect("timeline should exist");

    assert!(timeline.has_actor("card"));
    assert!(timeline.has_actor("card.title_text"));
    assert!(timeline.has_actor("card.badge"));
    assert!(document.last_rebuild_error.is_none());
    assert_eq!(
        document.scene_dimensions,
        SceneDimensions {
            width: 1280,
            height: 720,
        }
    );

    let expanded = document
        .expanded_statements
        .as_ref()
        .expect("expanded statements should be stored");
    let expanded_debug = format!("{expanded:#?}");
    assert!(expanded_debug.contains("card.title_text"));
    assert!(!expanded_debug.contains("MetricCard"));
}

#[test]
fn rebuild_supports_multi_scene_compositions() {
    let dir = temp_project_dir("document_rebuild_composition").unwrap();
    let entry = dir.join("scene.amx");

    write_file(
        &entry,
        r#"
# Intro
#0s
title: Text, text: "Welcome"

# Diagram
#0s
graph: Rect, size: (400, 400)
"#,
    )
    .unwrap();

    let document = DocumentSession::load(entry).expect("document should rebuild");
    assert!(document.is_composition());
    assert!(document.timeline.is_none());
    assert!(document.composition.is_some());
    assert_eq!(document.active_scene.as_deref(), Some("Intro"));
    assert_eq!(document.scene_names(), vec!["Intro".to_string(), "Diagram".to_string()]);
    assert!(document.active_timeline().is_some());
    assert!(document.duration_s > 0.0);
}

#[test]
fn rebuild_surfaces_duplicate_component_exports_and_clears_compiled_state() {
    let dir = temp_project_dir("document_rebuild_duplicate_components").unwrap();
    let entry = dir.join("scene.amx");
    let first = dir.join("first.amx");
    let second = dir.join("second.amx");

    write_file(
        &first,
        r#"
pub component MetricCard(title: Str = "One") {
title_text: Text { text: title }
}
"#,
    )
    .unwrap();

    write_file(
        &second,
        r#"
pub component MetricCard(title: Str = "Two") {
title_text: Text { text: title }
}
"#,
    )
    .unwrap();

    write_file(
        &entry,
        r#"
import "./first.amx"
import "./second.amx"

card: MetricCard
"#,
    )
    .unwrap();

    let mut document = DocumentSession::from_error(entry.clone());
    document.source_text = fs::read_to_string(&entry)
        .unwrap_or_else(|_| panic!("failed to read test file: {:?}", entry));

    let error = document.rebuild().expect_err("duplicate exports should fail");

    assert!(error.to_string().contains("Duplicate component export 'MetricCard'"));
    assert!(document.expanded_statements.is_none());
    assert!(document.timeline.is_none());
    assert_eq!(document.diagnostics.len(), 1);
    let diagnostic = &document.diagnostics[0];
    assert_eq!(diagnostic.severity, animatix_syntax::diagnostics::DiagnosticSeverity::Error);
    assert_eq!(diagnostic.phase, DiagnosticPhase::Parse);
    assert_eq!(diagnostic.code, DiagnosticCode::SourceLoadFailure);
    assert!(diagnostic.message.contains("Duplicate component export 'MetricCard'"));
    assert_eq!(diagnostic.location.path.as_ref(), Some(&entry));
    assert!(
        document
            .last_rebuild_error
            .as_ref()
            .is_some_and(|message| message.contains("Duplicate component export 'MetricCard'"))
    );
    assert_eq!(document.duration_s, 0.1);
    assert_eq!(document.scene_dimensions, SceneDimensions::default());
    assert_eq!(document.file_path, entry);
}

#[test]
fn rebuild_records_parse_failure_diagnostic_for_invalid_source() {
    let dir = temp_project_dir("document_rebuild_parse_failure").unwrap();
    let entry = dir.join("scene.amx");

    write_file(
        &entry,
        r#"
scene: Rect, size: (100, 100)
"#,
    )
    .unwrap();

    let mut document = DocumentSession::load(entry.clone()).expect("valid document should load");
    document.set_source_text("scene: Rect {".to_string());

    let error = document.rebuild().expect_err("invalid source should fail rebuild");

    assert!(!error.to_string().is_empty());
    assert!(document.expanded_statements.is_none());
    assert!(document.timeline.is_none());
    assert_eq!(document.diagnostics.len(), 1);
    let diagnostic = &document.diagnostics[0];
    assert_eq!(diagnostic.severity, animatix_syntax::diagnostics::DiagnosticSeverity::Error);
    assert_eq!(diagnostic.phase, DiagnosticPhase::Parse);
    assert_eq!(diagnostic.code, DiagnosticCode::ParseError);
    assert!(!diagnostic.message.is_empty(), "parse error message should not be empty");
    assert!(diagnostic.location.line.is_some());
    assert!(diagnostic.location.column.is_some());
    assert_eq!(diagnostic.location.path.as_ref(), Some(&entry));
    assert!(document.last_rebuild_error.is_some());
    assert_eq!(document.duration_s, 0.1);
    assert_eq!(document.scene_dimensions, SceneDimensions::default());
}

#[test]
fn atomic_write_replaces_existing_file() {
    let dir = temp_project_dir("document_atomic_write").unwrap();
    let entry = dir.join("scene.amx");
    std::fs::write(&entry, "old").unwrap();

    atomic_write(&entry, "new").unwrap();

    assert_eq!(std::fs::read_to_string(&entry).unwrap(), "new");
    let temp_path = dir.join(format!(".scene.amx.{}.tmp", std::process::id()));
    assert!(!temp_path.exists());
}

#[test]
fn load_keeps_invalid_document_editable_with_parse_diagnostic() {
    let dir = temp_project_dir("document_load_parse_failure").unwrap();
    let entry = dir.join("scene.amx");

    write_file(&entry, "scene: Rect {").unwrap();

    let document =
        DocumentSession::load(entry.clone()).expect("source should still load into session");

    assert_eq!(document.file_path, entry);
    assert_eq!(document.source_text, "scene: Rect {");
    assert!(document.expanded_statements.is_none());
    assert!(document.timeline.is_none());
    assert_eq!(document.diagnostics.len(), 1);
    assert_eq!(document.diagnostics[0].phase, DiagnosticPhase::Parse);
    assert_eq!(document.diagnostics[0].code, DiagnosticCode::ParseError);
    assert!(document.diagnostics[0].location.line.is_some());
    assert!(document.diagnostics[0].location.column.is_some());
    assert!(document.last_rebuild_error.is_some());
}

#[test]
fn apply_rebuild_failure_keeps_last_good_ast_and_timeline() {
    let dir = temp_project_dir("document_apply_rebuild_failure").unwrap();
    let entry = dir.join("scene.amx");

    write_file(&entry, "#0s\nbox: Rect, size: (100, 100)\n").unwrap();

    let mut document = DocumentSession::load(entry.clone()).expect("valid document should load");
    assert!(document.raw_statements.is_some());
    assert!(document.timeline.is_some());

    document.apply_rebuild_failure(&crate::app::document::rebuild_output::RebuildFailure {
        error: "rejected source".to_string(),
        diagnostics: vec![animatix_syntax::diagnostics::Diagnostic::error(
            animatix_syntax::diagnostics::DiagnosticCode::ParseError,
            animatix_syntax::diagnostics::DiagnosticPhase::Parse,
            "rejected source",
        )],
        partial_source_index: None,
        transcript_paths: Default::default(),
    });

    assert_eq!(document.last_rebuild_error.as_deref(), Some("rejected source"));
    assert_eq!(document.diagnostics.len(), 1);
    assert!(document.raw_statements.is_some(), "raw AST should survive failure");
    assert!(document.timeline.is_some(), "last-known-good timeline should survive failure");
    assert!(document.source_index.is_some(), "last-known-good source index should survive");
}

#[test]
fn failed_rebuild_marker_forces_next_rebuild_retry() {
    let dir = temp_project_dir("document_failure_retry").unwrap();
    let entry = dir.join("scene.amx");

    write_file(&entry, "#0s\nbox: Rect, size: (100, 100)\n").unwrap();

    let mut document = DocumentSession::load(entry.clone()).expect("valid document should load");
    document.last_rebuild_error = Some("stale failure".to_string());

    document.rebuild().expect("rebuild should retry despite the failure marker");
    assert!(document.last_rebuild_error.is_none());
    assert!(document.timeline.is_some());
}

#[test]
fn document_session_loads_extension_manifest_from_directory() {
    let dir = temp_project_dir("document_extension_manifest").unwrap();
    let entry = dir.join("scene.amx");

    write_file(&entry, "#0s\n").unwrap();
    write_file(&dir.join("demo.amx-plugin.toml"), "[[primitives]]\ntype_name = \"Gauge\"\n")
        .unwrap();

    let manifest = extension_manifest_for_path(&entry);
    assert_eq!(manifest.primitives.len(), 1);
    assert_eq!(manifest.primitives[0].type_name, "Gauge");

    let document = DocumentSession::from_source(entry, "#0s\n".to_string()).unwrap();
    assert_eq!(document.extension_manifest.primitives.len(), 1);
}

#[test]
fn recovery_path_is_a_sibling_sidecar() {
    assert_eq!(
        recovery_path(Path::new("/tmp/demo/scene.amx")),
        PathBuf::from("/tmp/demo/scene.amx.autosave")
    );
    // A path with no file name still yields a usable sibling.
    assert_eq!(recovery_path(Path::new("/")), PathBuf::from("/animatix.amx.autosave"));
}

#[test]
fn recovery_is_newer_than_compares_mtimes_strictly() {
    let base = UNIX_EPOCH + Duration::from_secs(1_000);
    let newer = base + Duration::from_secs(1);

    assert!(recovery_is_newer_than(newer, base));
    assert!(!recovery_is_newer_than(base, base), "equal mtimes are not newer");
    assert!(!recovery_is_newer_than(base, newer));
}

#[test]
fn recovery_detection_reads_filesystem_mtimes() {
    let dir = temp_project_dir("recovery_detection").unwrap();
    let source = dir.join("scene.amx");
    write_file(&source, "#0s\n").unwrap();

    // Backdate the source so the recovery write is unambiguously newer.
    let old = SystemTime::now() - Duration::from_secs(600);
    fs::File::options()
        .write(true)
        .open(&source)
        .unwrap()
        .set_modified(old)
        .unwrap();

    assert!(!recovery_is_newer(&source), "no sidecar yet");
    assert!(!clear_recovery(&source), "clearing a missing sidecar is a no-op");

    write_recovery(&source, "#0s\nbox: Rect, size: (100, 100)\n").unwrap();
    assert!(recovery_is_newer(&source));
    assert_eq!(
        fs::read_to_string(recovery_path(&source)).unwrap(),
        "#0s\nbox: Rect, size: (100, 100)\n"
    );

    assert!(clear_recovery(&source));
    assert!(!recovery_path(&source).exists());
    assert!(!recovery_is_newer(&source));
}

#[test]
fn document_session_and_snapshot_expose_pause_points() {
    let source = "#0s\nb: Rect, size: (100, 100)\n#step\n\n#1s\nb.opacity = 0.5\n#pause\n";
    let mut session =
        DocumentSession::from_source(PathBuf::from("test.amx"), source.to_string()).unwrap();
    session.rebuild().unwrap();

    let pts = session.pause_points_s();
    assert_eq!(pts.len(), 2);
    assert_eq!(pts, vec![0.0, 1.0]);
}

#[test]
fn malformed_actor_cannot_replace_successful_preview() {
    let mut document = DocumentSession::from_source(
        std::path::PathBuf::from("test.amx"),
        "#0s\nbox: Rect, size: (100, 100)\n".into(),
    )
    .unwrap();
    document.rebuild().unwrap();
    document.set_source_text("#0s\nbox: ???\n".into());
    assert!(
        document.rebuild().is_err(),
        "invalid actor syntax cannot count as a successful build: {:?}",
        document.diagnostics
    );
}

#[test]
fn malformed_actor_worker_preserves_last_good_snapshot() {
    use crate::app::{handlers::file::handle_rebuild_response, test_support};
    let mut store = test_support::make_document_store("#0s\nbox: Rect, size: (100, 100)\n");
    store.publish_rebuild_result(true);
    let before = store.last_good_snapshot().unwrap();
    let mut preview = test_support::preview_store(1.0, store.source.document.scene_dimensions);
    let mut ui = test_support::ui_store();
    store.replace_text("#0s\nbox: ???\n".into());
    let mut worker = super::rebuild::RebuildWorker::start();
    worker.submit(&store.source).unwrap();
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
    let response = loop {
        if let Some(response) = worker.poll().pop() {
            break response;
        }
        assert!(std::time::Instant::now() < deadline, "worker did not return");
        std::thread::sleep(std::time::Duration::from_millis(10));
    };
    assert!(response.result.is_err(), "recovery output must be a failure");
    handle_rebuild_response(&mut store, &mut preview, &mut ui, response);
    assert!(store.showing_last_good());
    assert!(std::sync::Arc::ptr_eq(&before, &store.last_good_snapshot().unwrap()));
    assert!(store.source.document.last_rebuild_error.is_some());
    assert!(store.source.document.active_timeline().unwrap().has_actor("box"));
    assert!(preview.preview.error.is_some());
    // A caller accidentally publishing `true` still cannot bless error diagnostics.
    store.publish_rebuild_result(true);
    assert!(store.showing_last_good());
    assert!(std::sync::Arc::ptr_eq(&before, &store.last_good_snapshot().unwrap()));
}

#[test]
fn imported_function_edits_invalidate_the_expanded_function_context() {
    use animatix::timeline::TrackAccessor;
    let dir = temp_project_dir("expanded_function_cache").unwrap();
    let entry = dir.join("scene.amx");
    let library = dir.join("math.amx");
    write_file(&library, "pub fn width() { 20 }").unwrap();
    write_file(
        &entry,
        "import \"math.amx\" as math\n#0s\nr: Rect, size: (math::width(), 20), opacity: 1",
    )
    .unwrap();
    let mut document = DocumentSession::load(entry).unwrap();
    let authored_width = |document: &DocumentSession| {
        let timeline = document.timeline.as_ref().unwrap();
        let id = timeline.world().get_id("r").unwrap();
        timeline.world().geometry(id).size.get(0, [0.0; 2])[0] * 2.0
    };
    assert_eq!(authored_width(&document), 20.0);
    write_file(&library, "pub fn width() { 42 }").unwrap();
    // Trigger a source revision while retaining the same entry AST and
    // component definitions; only the imported function scope has changed.
    document.source_text.push('\n');
    document.rebuild().unwrap();
    assert_eq!(authored_width(&document), 42.0);
}

#[test]
fn expansion_failure_is_retained_on_gui_cache_hit() {
    let mut session = DocumentSession::from_source(
        PathBuf::from("component-depth-cache.amx"),
        "component Loop() { root: Loop }\ninstance: Loop\n".to_string(),
    )
    .unwrap();
    let first = session.load_program().unwrap();
    assert!(session.cached_expanded.is_some());
    let first_hash = session.last_expansion_hash;
    // Clear only the cached error message: if re-expansion occurs rather than
    // the cache hit, this marker would be replaced by the normal diagnostic.
    session.cached_expanded.as_mut().unwrap().as_mut().unwrap_err().diagnostics[0].message =
        "cached-depth-error".into();
    let second = session.load_program().unwrap();
    assert_eq!(session.last_expansion_hash, first_hash);
    assert!(
        first
            .expanded
            .unwrap_err()
            .diagnostics
            .iter()
            .any(|d| d.message.contains("guarded depth budget"))
    );
    assert_eq!(
        second
            .expanded
            .unwrap_err()
            .diagnostics
            .iter()
            .filter(|d| d.message == "cached-depth-error")
            .count(),
        1
    );
    assert!(session.rebuild().is_err());
    assert!(session.timeline.is_none());
}

#[test]
fn expansion_error_cache_preserves_last_good_scene_without_hiding_failure() {
    let good = "#0s\nkeep: Rect, size: (40, 30), opacity: 1\n";
    let mut session = DocumentSession::from_source(
        PathBuf::from("component-depth-recovery.amx"),
        good.to_string(),
    )
    .unwrap();
    session.rebuild().expect("initial valid build");
    assert!(session.timeline.as_ref().unwrap().has_actor("keep"));
    session.source_text = "component Loop() { root: Loop }\ninstance: Loop\n".into();
    assert!(session.rebuild().is_err());
    assert!(session.timeline.as_ref().unwrap().has_actor("keep"));
    assert!(session.last_rebuild_error.is_some());
    session.cached_expanded.as_mut().unwrap().as_mut().unwrap_err().diagnostics[0].message =
        "cached-failed-rebuild".into();
    assert!(session.rebuild().is_err());
    assert_eq!(
        session
            .diagnostics
            .iter()
            .filter(|d| d.message == "cached-failed-rebuild")
            .count(),
        1
    );
    session.source_text = good.to_string();
    session.rebuild().expect("returning to valid source must recover");
    assert!(session.last_rebuild_error.is_none());
    assert!(session.timeline.as_ref().unwrap().has_actor("keep"));
    assert!(session.cached_expanded.as_ref().unwrap().is_ok());
}

#[test]
fn imported_media_keep_their_source_directory_through_studio_rebuilds() {
    let root =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../animatix/tests/fixtures/resource-origin");
    let root = root.canonicalize().unwrap();
    let mut document = DocumentSession::load(root.join("main.amx")).unwrap();
    let assert_assets = |document: &DocumentSession| {
        let timeline = document.timeline.as_ref().expect("scene built");
        let cwd = root.join("icon.png").to_string_lossy().into_owned();
        let module = root.join("parts/icon.png").to_string_lossy().into_owned();
        let usage: std::collections::HashMap<_, _> =
            timeline.asset_usage().map(|(path, labels)| (path.as_str(), labels)).collect();
        assert_eq!(usage.len(), 2);
        let actors = |path: &str| {
            usage[path]
                .iter()
                .map(String::as_str)
                .collect::<std::collections::BTreeSet<_>>()
        };
        assert_eq!(
            actors(&cwd),
            ["direct", "first.art", "forwarded.deeper.art", "second.art"].into()
        );
        assert_eq!(actors(&module), ["defaulted.art", "internal.art"].into());
    };
    assert_assets(&document);
    document.source_text.push_str("\n// Rebuild from an in-memory editor buffer.\n");
    document.rebuild().unwrap();
    assert_assets(&document);
}
