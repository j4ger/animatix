#![cfg(feature = "svg")]
//! Integration sanity tests for the SVG import pipeline from disk.

use std::path::PathBuf;

use animatix::timeline::import_svg;
use animatix_syntax::ast::Stmt;

fn test_svg_path(name: &str) -> PathBuf {
    let mut path = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    path.push("tests/svg");
    path.push(name);
    path
}

#[test]
fn import_svg_from_disk_pipeline() {
    let path = test_svg_path("test_basic.svg");
    let stmts = import_svg(&path).expect("Failed to import SVG fixture from disk");

    // Verify scene configuration was parsed from the SVG root
    assert!(
        stmts.iter().any(|s| matches!(s, Stmt::Config { .. })),
        "Expected scene config from SVG viewBox"
    );

    // Verify actor declarations for the shapes present in the fixture
    let actor_types: Vec<&str> = stmts
        .iter()
        .filter_map(|s| match s {
            Stmt::ActorDecl { ty, .. } => Some(ty.as_str()),
            _ => None,
        })
        .collect();

    for expected in ["Rect", "Ellipse", "Path", "Text"] {
        assert!(
            actor_types.contains(&expected),
            "Missing {expected} actor declaration in imported SVG"
        );
    }
}

#[test]
fn import_nonexistent_file_fails() {
    let path = PathBuf::from("/nonexistent/file.svg");
    assert!(import_svg(&path).is_err(), "Importing nonexistent file should fail");
}

#[test]
fn editable_svg_text_roundtrip_preserves_canvas_dimensions() {
    let temp = tempfile::tempdir().unwrap();
    let svg = temp.path().join("canvas.svg");
    for attributes in [
        r#"viewBox="0 0 96 64" width="192" height="128""#,
        r#"width="96" height="64""#,
    ] {
        let source = format!(
            r##"<svg xmlns="http://www.w3.org/2000/svg" {attributes}>
              <rect x="10" y="12" width="24" height="18" fill="#ff3020"
                    stroke="#34bd80" stroke-width="2"/>
            </svg>"##,
        );
        std::fs::write(&svg, source).unwrap();
        let stmts = import_svg(&svg).unwrap();
        let text = animatix_syntax::format_core::format_stmts_raw(&stmts, 0, 2);
        assert!(text.contains("stroke: hex_color"), "{text}");
        let (reparsed, errors) = animatix_syntax::parser::parse_source(&text);
        assert!(errors.is_empty(), "failed to reparse {text:?}: {errors:?}");
        let timeline = animatix::timeline::Timeline::build(&reparsed.unwrap());
        assert_eq!(timeline.configured_canvas_size(), Some((96, 64)), "{text}");
    }
}
