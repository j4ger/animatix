use super::*;

fn import_renderable_svg(svg: &str) -> Timeline {
    let root = tempfile::tempdir().unwrap();
    let path = root.path().join("editable.svg");
    std::fs::write(&path, svg).unwrap();
    let stmts = animatix::timeline::import_svg(&path).unwrap();
    let format = |stmts: &[_]| animatix_syntax::format_core::format_stmts_raw(stmts, 0, 2);
    let config_len =
        usize::from(matches!(stmts.first(), Some(animatix_syntax::ast::Stmt::Config { .. })));
    build_checked(&format!(
        "{}\n#0s\n{}",
        format(&stmts[..config_len]),
        format(&stmts[config_len..])
    ))
}

#[test]
fn editable_svg_rotation_matches_handwritten_amx() {
    let Some(mut renderer) = new_renderer() else {
        return;
    };
    let actual = import_renderable_svg(
        r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 320 220">
          <g transform="translate(160 100) rotate(90)">
            <rect x="16" y="-3" width="8" height="6" fill="#ff0000"/>
          </g>
        </svg>"##,
    );
    let expected = build_checked(
        r#"config { canvas_size: (320, 220) }
        #0s
        rig: Group, at: (160, 100), rotation: pi / 2 {
            mark: Rect, size: (8, 6), at: (20, 0), color: (1, 0, 0, 1)
        }"#,
    );
    let dims = SceneDimensions {
        width: 320,
        height: 220,
    };
    let control = render(&mut renderer, &expected, 0.0, dims);
    let sample = render(&mut renderer, &actual, 0.0, dims);
    assert_eq!(pixel(&control.rgba, 320, 160, 120), [255, 0, 0, 255]);
    assert_eq!(
        pixel(&sample.rgba, 320, 160, 120),
        [255, 0, 0, 255],
        "expected quarter-turn mark at (160,120); alternate 90-radian mark at (151,118) = {:?}",
        pixel(&sample.rgba, 320, 151, 118),
    );
    assert_eq!(sample.rgba, control.rgba);
}

#[test]
fn editable_svg_line_uses_transformed_endpoints() {
    let Some(mut renderer) = new_renderer() else {
        return;
    };
    let actual = import_renderable_svg(
        r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 320 220">
          <line x1="0" y1="0" x2="26" y2="0"
                transform="translate(80 150) rotate(90)"
                stroke="#00ff00" stroke-width="4"/>
        </svg>"##,
    );
    let expected = build_checked(
        r#"config { canvas_size: (320, 220) }
        #0s
        rule: Line, from: (80, 150), to: (80, 176),
            stroke: (0, 1, 0, 1), stroke_width: 4"#,
    );
    let dims = SceneDimensions {
        width: 320,
        height: 220,
    };
    let control = render(&mut renderer, &expected, 0.0, dims);
    let sample = render(&mut renderer, &actual, 0.0, dims);
    for y in [152, 174] {
        assert_eq!(pixel(&control.rgba, 320, 80, y), [0, 255, 0, 255]);
        assert_eq!(pixel(&sample.rgba, 320, 80, y), [0, 255, 0, 255]);
    }
    assert_eq!(sample.rgba, control.rgba);
}

#[test]
fn editable_svg_text_roundtrip_renders_fill_and_cubic_stroke_at_imported_size() {
    let Some(mut renderer) = new_renderer() else {
        return;
    };
    let timeline = import_renderable_svg(
        r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 96 64">
          <rect x="10" y="12" width="24" height="18" fill="#ff3020"/>
          <path d="M 50,42 C 60,18 78,18 88,42" fill="none" stroke="#34bd80" stroke-width="4"/>
        </svg>"##,
    );
    let (width, height) = timeline.configured_canvas_size().unwrap();
    assert_eq!((width, height), (96, 64));
    let frame = render(&mut renderer, &timeline, 0.0, SceneDimensions { width, height });
    assert_eq!(pixel(&frame.rgba, width, 20, 20), [255, 48, 32, 255]);
    assert_eq!(pixel(&frame.rgba, width, 69, 24), [52, 189, 128, 255]);
    assert_eq!(pixel(&frame.rgba, width, 69, 42), [0, 0, 0, 255]);
}
