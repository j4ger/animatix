//! M3 array actor broadcast syntax: `arr[*]`, `arr[start..=end]`, formatter
//! round trips, and the `:` / `..` slice fix-it diagnostic.

mod common;

use animatix_syntax::ast::{Expr, Stmt, TargetSegment};
use animatix_syntax::diagnostics::ParsePresentation;
use animatix_syntax::format_core::format_stmts_raw;
use animatix_syntax::parser::parse_source;
use common::parse;

fn keyframe_assignments(stmts: &[Stmt]) -> Vec<(&[TargetSegment], &str)> {
    let Stmt::Keyframe { body, .. } = &stmts[0] else {
        panic!("expected a leading keyframe, got {:?}", stmts[0]);
    };
    body.iter()
        .filter_map(|stmt| match stmt {
            Stmt::Assignment {
                target, property, ..
            } => Some((target.as_slice(), property.as_str())),
            _ => None,
        })
        .collect()
}

#[test]
fn wildcard_and_slice_targets_parse() {
    let stmts = parse(
        "#0s\n  sorted: Rect((10, 10)), at: (0, 0)\n  \
         sorted[*].opacity = 1 [0.4s]\n  box[0..=mid].scale = 0.95 [0.3s]\n",
    );
    let assignments = keyframe_assignments(&stmts);
    assert_eq!(assignments.len(), 2, "expected two assignments, got {assignments:?}");
    assert_eq!(
        assignments[0].0,
        &[TargetSegment::Wildcard {
            base: "sorted".to_string()
        }],
        "`sorted[*]` must parse to a Wildcard target segment"
    );
    assert_eq!(assignments[0].1, "opacity");
    let [TargetSegment::Slice { base, start, end }] = assignments[1].0 else {
        panic!("`box[0..=mid]` must parse to a Slice target segment: {:?}", assignments[1]);
    };
    assert_eq!(base, "box");
    assert!(matches!(start.as_ref(), Expr::Num(n) if *n == 0.0));
    assert!(matches!(end.as_ref(), Expr::Ident(name) if name == "mid"));
    assert_eq!(assignments[1].1, "scale");
}

#[test]
fn wildcard_direct_assignment_parses_without_a_property() {
    let stmts = parse("#0s\n  box: Rect((10, 10))\n  box[*] = \"x\"\n");
    let assignments = keyframe_assignments(&stmts);
    assert_eq!(assignments.len(), 1);
    assert_eq!(
        assignments[0].0,
        &[TargetSegment::Wildcard {
            base: "box".to_string()
        }]
    );
    assert_eq!(assignments[0].1, "", "a direct `box[*] = value` has no property");
}

#[test]
fn formatter_round_trips_wildcard_and_inclusive_slice_targets() {
    let stmts = parse(
        "#0s\n  sorted: Rect((10, 10)), at: (0, 0)\n  \
         sorted[*].opacity = 1 [0.4s]\n  box[0..=mid].scale = 0.95 [0.3s]\n",
    );
    let formatted = format_stmts_raw(&stmts, 0, 2);
    assert!(
        formatted.contains("sorted[*].opacity"),
        "wildcard target must format as `base[*]`: {formatted}"
    );
    assert!(
        formatted.contains("box[0..=mid].scale"),
        "slice target must format as `base[start..=end]`: {formatted}"
    );
    let reparsed = parse(&formatted);
    assert_eq!(
        formatted,
        format_stmts_raw(&reparsed, 0, 2),
        "formatter must be idempotent over broadcast targets"
    );
}

#[test]
fn python_and_half_open_slices_report_the_fixit_diagnostic() {
    let source = "#0s\n  box: Rect((10, 10))\n  \
                  box[0:4].opacity = 1\n  box[0..4].opacity = 1\n\
                  let first = items[0:4]\nlet second = items[0..4]\n";
    let (stmts, errors) = parse_source(source);
    let fixits: Vec<_> = errors
        .iter()
        .filter(|error| {
            matches!(
                &error.presentation,
                Some(ParsePresentation::Rule { id, .. }) if id == "diagnostic-parse-array-slice"
            )
        })
        .collect();
    assert_eq!(
        fixits.len(),
        4,
        "target and expression positions must both report the slice fix-it: {errors:?}"
    );
    for error in &fixits {
        assert!(
            error.message.contains("..="),
            "the fix-it must suggest inclusive range syntax: {}",
            error.message
        );
    }

    let stmts = stmts.expect("recovery should still produce AST statements");
    let formatted = format_stmts_raw(&stmts, 0, 2);
    assert!(
        formatted.contains("box[0..=4].opacity"),
        "recovered slices format as inclusive ranges: {formatted}"
    );
}

#[test]
fn statement_modifier_lists_are_not_mistaken_for_slices() {
    let source = "#0s\n  for i in {0, 1, 2} [step: 0.1s] {\n    \
                  bar[i]: Rect((10, 10)), at: (i * 20, 100)\n  }\n  \
                  bar[0].opacity = 1 [ease: out]\n";
    let (_, errors) = parse_source(source);
    assert!(
        errors.is_empty(),
        "`[step: ...]` / `[ease: ...]` modifier lists are not slices: {errors:?}"
    );
}
