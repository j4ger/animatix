use super::*;

#[test]
fn circle_alias_and_property_aliases_have_clean_diagnostics_and_completion() {
    let source = r#"
#0s
dot: Circle(18), color: #ff6b6b, at: center
img: Image("a.png"), at: (50%, 100)
pic: Image, src: "b.png", at: (center.x, center.y)
card: Rect, extent: (100, 40), anchor: center
dot.radius = 24 [0.5s]
let size_pair = (w, h)
"#;
    let analyzer = Analyzer::new(source);
    let diags: Vec<_> = analyzer
        .diagnostics()
        .into_iter()
        .filter(|d| d.code.as_deref() != Some("unused-label"))
        .collect();
    assert!(diags.is_empty(), "expected no analyzer diagnostics, got: {diags:?}");

    // `Circle` completion appears in type position.
    let type_source = "c: Cir";
    let type_analyzer = Analyzer::new(type_source);
    let type_completions = type_analyzer.completions_at(0, type_source.len());
    assert!(
        type_completions.iter().any(|item| item.label == "Circle"),
        "expected `Circle` in type completions: {type_completions:?}"
    );

    // `Circle` hover mentions `Ellipse` alias and `radius`.
    let hover = analyzer.hover_at(2, 6).expect("hover on Circle");
    assert!(
        hover.contents.contains("Ellipse") && hover.contents.contains("radius"),
        "unexpected Circle hover: {:?}",
        hover.contents
    );

    // Property completion on `Circle` offers `radius` and `extent`.
    let prop_source = "c: Circle, ";
    let prop_analyzer = Analyzer::new(prop_source);
    let prop_completions = prop_analyzer.completions_at(0, prop_source.len());
    assert!(
        prop_completions.iter().any(|item| item.label == "radius"),
        "expected `radius` completion on Circle: {prop_completions:?}"
    );

    // Property completion on `Image` offers `src`.
    let img_source = "i: Image, ";
    let img_analyzer = Analyzer::new(img_source);
    let img_completions = img_analyzer.completions_at(0, img_source.len());
    assert!(
        img_completions.iter().any(|item| item.label == "src"),
        "expected `src` completion on Image: {img_completions:?}"
    );
}

#[test]
fn pub_default_and_positional_component_hover_and_completion() {
    let source = r#"
pub component Cell(value: Str = "0", tint: Color = #ffffff) {
  pub default self.digit.text as label
  digit: Text(value), color: tint
}

#0s
cell: Cell("7")
cell.label = "9"
"#;
    let analyzer = Analyzer::new(source);
    let diags: Vec<_> = analyzer
        .diagnostics()
        .into_iter()
        .filter(|d| d.code.as_deref() != Some("unused-label"))
        .collect();
    assert!(diags.is_empty(), "expected no analyzer diagnostics, got: {diags:?}");

    // Component constructor signature / named completion inside parens.
    let call_source = format!("{source}\nother: Cell(\"1\", )");
    let last_line = call_source.lines().count() - 1;
    let last_col = call_source.lines().last().unwrap().len() - 1;
    let call_analyzer = Analyzer::new(&call_source);
    let completions = call_analyzer.completions_at(last_line, last_col);
    assert!(
        completions.iter().any(|item| item.label == "tint"),
        "expected component param `tint` completion inside Cell(...): {completions:?}"
    );

    // Built-in positional argument completion on Circle.
    let circle_call_source = "#0s\nc: Circle()";
    let circle_analyzer = Analyzer::new(circle_call_source);
    let circle_completions = circle_analyzer.completions_at(1, "c: Circle(".len());
    assert!(
        circle_completions.iter().any(|item| item.label == "radius"),
        "expected `radius` positional completion inside Circle(): {circle_completions:?}"
    );

    // Hover on component shows `Cell` and default target.
    let hover = analyzer.hover_at(1, 15).expect("hover on Cell def");
    assert!(
        hover.contents.contains("Cell")
            && hover.contents.contains("Default property")
            && hover.contents.contains("label"),
        "expected `Cell` default property in hover, got: {:?}",
        hover.contents
    );
}
