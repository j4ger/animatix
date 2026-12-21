use kurbo::{Affine, Rect};

use crate::compiler::TextKind;
use crate::font_context::FontContext;
use crate::geometry::measure_text_paths;
use crate::math::ast::{MathClass, MathNode, MathVariant};
use crate::math::emit::{compile_math, compile_math_grouped};
use crate::math::layout::layout_math;
use crate::math::layout_extras::{MathKernCorner, eval_staircase_kern};
use crate::math::metrics::MathFontBundle;
use crate::math::parser::parse_asciimath;
use crate::plain_text::missing_text_glyphs;
use crate::request::{TextCompileRequest, TextStyle};
use crate::{CompiledText, TextPath};

fn math_font_ctx() -> FontContext {
    let mut ctx = FontContext::empty();
    ctx.load_fonts([
        crate::test_support::font_bytes("FiraMath-Regular.otf"),
        crate::test_support::font_bytes("OpenSans-Regular.ttf"),
        crate::test_support::font_bytes("NotoSansSC-Common.ttf"),
    ]);
    ctx
}

fn compile_expr(expr: &str, font_size: f32) -> CompiledText {
    let ctx = math_font_ctx();
    let req = TextCompileRequest::new(TextKind::Math, expr, TextStyle::new("Open Sans", font_size));
    compile_math(&req, &ctx).unwrap_or_else(|e| panic!("failed to compile '{expr}': {e}"))
}

fn is_horizontal_rule(tp: &TextPath) -> bool {
    let b = tp.bounds;
    b.height() > 0.0 && b.width() > 6.0 && b.width() > 4.0 * b.height()
}

fn union_bounds(paths: &[TextPath]) -> Rect {
    paths
        .iter()
        .map(|p| p.bounds)
        .reduce(|a, b| a.union(b))
        .expect("non-empty glyph slice")
}

#[test]
fn quadratic_euler_and_empty_expressions_compile_cleanly() {
    let ctx = math_font_ctx();
    let empty_req = TextCompileRequest::new(TextKind::Math, "   ", TextStyle::new("", 48.0));
    let empty = compile_math(&empty_req, &ctx).expect("empty math succeeds");
    assert!(empty.glyphs.is_empty());

    for expr in [
        "frac(-b +- sqrt(b^2 - 4 a c), 2 a)",
        "e^(i pi) + 1 = 0",
        "1 - frac(x^2, 2!)",
        "|x|^2 + |y|^2 =",
    ] {
        let compiled = compile_expr(expr, 48.0);
        assert!(!compiled.glyphs.is_empty(), "{expr} produced no glyphs");
        assert!(compiled.ascent > 0.0, "{expr} ascent must be positive");
        let bbox = union_bounds(&compiled.glyphs);
        assert!(bbox.width().is_finite() && bbox.height().is_finite());
        assert!(((bbox.x0 + bbox.x1) * 0.5).abs() < 0.05, "{expr} must be centered horizontally");
        assert!(((bbox.y0 + bbox.y1) * 0.5).abs() < 0.05, "{expr} must be centered vertically");
        for (i, g) in compiled.glyphs.iter().enumerate() {
            assert_eq!(g.char_idx as usize, i, "{expr} char_idx must be monotonic");
            assert_eq!(g.line_idx, 0);
        }
    }
}

#[cfg(feature = "bundled-fonts")]
#[test]
fn bundled_fira_math_resolves_without_explicit_overlay() {
    let ctx = FontContext::new();
    let req =
        TextCompileRequest::new(TextKind::Math, "frac(1, 2)", TextStyle::new("Open Sans", 48.0));
    let compiled = compile_math(&req, &ctx).expect("bundled Fira Math compiles");
    assert!(compiled.glyphs.len() >= 3);
}

#[test]
fn fraction_places_numerator_above_rule_above_denominator() {
    let compiled = compile_expr("frac(a, b)", 48.0);
    let rule_idx = compiled
        .glyphs
        .iter()
        .position(is_horizontal_rule)
        .expect("fraction emits a horizontal rule");
    assert!(rule_idx > 0 && rule_idx + 1 < compiled.glyphs.len());

    let num_box = union_bounds(&compiled.glyphs[..rule_idx]);
    let rule_box = compiled.glyphs[rule_idx].bounds;
    let den_box = union_bounds(&compiled.glyphs[rule_idx + 1..]);

    assert!(
        num_box.y1 < rule_box.y0,
        "numerator ({num_box:?}) must sit above rule ({rule_box:?})"
    );
    assert!(
        rule_box.y1 < den_box.y0,
        "rule ({rule_box:?}) must sit above denominator ({den_box:?})"
    );
    assert!(rule_box.width() > num_box.width() && rule_box.width() > den_box.width());
}

#[test]
fn binom_stacks_without_bar_and_stretches_parentheses() {
    let compiled = compile_expr("binom(n, k)", 48.0);
    assert!(
        !compiled.glyphs.iter().any(is_horizontal_rule),
        "binom must have no fraction bar"
    );
    // Left paren, numerator 'n', denominator 'k', right paren
    assert_eq!(compiled.glyphs.len(), 4);
    let lparen = compiled.glyphs[0].bounds;
    let top = compiled.glyphs[1].bounds;
    let bot = compiled.glyphs[2].bounds;
    let rparen = compiled.glyphs[3].bounds;

    assert!(top.y1 < bot.y0, "top ({top:?}) must sit above bottom ({bot:?})");
    assert!(lparen.height() > top.height() * 1.8, "parentheses must stretch around stack");
    assert!((lparen.height() - rparen.height()).abs() < 0.5);
}

#[test]
fn display_sum_and_lim_stack_limits_above_and_below() {
    let sum_compiled = compile_expr("sum_(i=1)^n i^2", 48.0);
    let sum_g = &sum_compiled.glyphs[0].bounds;
    let single_x = compile_expr("x", 48.0);
    assert!(
        sum_g.height() > single_x.glyphs[0].bounds.height() * 2.0,
        "display sum ({sum_g:?}) should select large display variant"
    );
    // Items emitted: sum, sub ('i','=','1'), sup ('n'), body ('i','2')
    let sub_box = union_bounds(&sum_compiled.glyphs[1..4]);
    let sup_box = sum_compiled.glyphs[4].bounds;
    assert!(
        sup_box.y1 < sum_g.y0,
        "upper limit ({sup_box:?}) must sit above sum ({sum_g:?})"
    );
    assert!(
        sub_box.y0 > sum_g.y1,
        "lower limit ({sub_box:?}) must sit below sum ({sum_g:?})"
    );
    assert!((sup_box.center().x - sum_g.center().x).abs() < 6.0);
    assert!((sub_box.center().x - sum_g.center().x).abs() < 6.0);

    let lim_compiled = compile_expr("lim_(x -> 0) x", 48.0);
    let lim_base = union_bounds(&lim_compiled.glyphs[0..3]);
    let lim_sub = union_bounds(&lim_compiled.glyphs[3..6]);
    assert!(lim_sub.y0 > lim_base.y1, "lim subscript must sit below 'lim'");
}

#[test]
fn integral_display_applies_italic_correction_to_superscript() {
    let compiled = compile_expr("int_0^1 x", 48.0);
    let int_g = compiled.glyphs[0].bounds;
    let sub_0 = compiled.glyphs[1].bounds;
    let sup_1 = compiled.glyphs[2].bounds;
    assert!(int_g.height() > 60.0, "display integral must use tall variant: {int_g:?}");
    assert!(
        sup_1.x0 > sub_0.x0,
        "superscript on integral must shift right via italic correction"
    );
}

#[test]
fn radical_overbar_sits_above_body_and_stretches_with_tall_content() {
    let simple = compile_expr("sqrt(x^2 + 1)", 48.0);
    let rad_g = simple.glyphs[0].bounds;
    let rule_idx = simple
        .glyphs
        .iter()
        .position(is_horizontal_rule)
        .expect("sqrt emits overbar rule");
    let rule_g = simple.glyphs[rule_idx].bounds;
    let body_g = union_bounds(&simple.glyphs[rule_idx + 1..]);

    assert!(rule_g.y1 < body_g.y0, "overbar ({rule_g:?}) must clear body ({body_g:?})");
    assert!(
        (rule_g.x0 - rad_g.x1).abs() <= rule_g.height() * 2.0 + 1.0,
        "overbar left edge ({}) should meet radical top-right ({})",
        rule_g.x0,
        rad_g.x1
    );
    assert!(rule_g.x1 > body_g.x1, "overbar must span full body width");

    let tall = compile_expr("root(3, frac(a, b))", 48.0);
    assert!(
        tall.glyphs.iter().any(|g| g.bounds.height() > 65.0),
        "tall radical must stretch past 1.35em"
    );
    let deg_g = tall.glyphs[0].bounds;
    let tall_body = union_bounds(&tall.glyphs[tall.glyphs.len() - 3..]);
    assert!(deg_g.x1 < tall_body.x0, "radical degree ({deg_g:?}) must sit left of body");
}

#[test]
fn delimiters_stretch_to_tall_fractions_and_matrices_align() {
    let small = compile_expr("(x)", 48.0);
    let tall = compile_expr("(frac(1, 2))", 48.0);
    let small_paren = small.glyphs[0].bounds;
    let tall_paren = tall.glyphs[0].bounds;
    assert!(
        tall_paren.height() > small_paren.height() * 1.5,
        "parentheses around fraction ({tall_paren:?}) must grow taller than '(x)' ({small_paren:?})"
    );

    let mat = compile_expr("mat(1, 2; 3, 4)", 48.0);
    assert_eq!(mat.glyphs.len(), 6);
    let r0 = union_bounds(&mat.glyphs[1..3]);
    let r1 = union_bounds(&mat.glyphs[3..5]);
    assert!(r0.y1 < r1.y0, "matrix row 0 ({r0:?}) must sit above row 1 ({r1:?})");
    assert!((mat.glyphs[1].bounds.center().x - mat.glyphs[3].bounds.center().x).abs() < 2.0);
    assert!((mat.glyphs[2].bounds.center().x - mat.glyphs[4].bounds.center().x).abs() < 2.0);

    let cases = compile_expr("cases(x, x > 0; -x, x < 0)", 48.0);
    assert!(cases.glyphs[0].bounds.height() > 55.0, "cases brace must stretch vertically");
}

#[test]
fn accents_and_over_underbars_clear_body_cleanly() {
    let hat_x = compile_expr("hat(x)", 48.0);
    let hat_a = compile_expr("hat(A)", 48.0);
    assert_eq!(hat_x.glyphs.len(), 2);
    assert_eq!(hat_a.glyphs.len(), 2);
    let gap_x = hat_x.glyphs[0].bounds.y0 - hat_x.glyphs[1].bounds.y1;
    assert!(gap_x > 1.0 && gap_x < 12.0, "hat over x gap out of bounds: {gap_x}");
    assert!(
        hat_a.glyphs[1].bounds.height() > 0.0
            && (hat_a.glyphs[0].bounds.y0 - hat_a.glyphs[1].bounds.y1) > 1.0,
        "hat over tall A must clear A"
    );

    let wide = compile_expr("widehat(a + b)", 48.0);
    let wide_hat = wide.glyphs.last().expect("widehat glyph").bounds;
    assert!(
        wide_hat.width() > hat_x.glyphs[1].bounds.width() * 1.4,
        "widehat must widen across 'a + b'"
    );

    for cmd in ["bar(v)", "vec(v)", "dot(x)", "ddot(x)", "tilde(x)"] {
        let c = compile_expr(cmd, 48.0);
        assert_eq!(c.glyphs.len(), 2, "{cmd} must emit base + accent");
        assert!(
            c.glyphs[1].bounds.y1 < c.glyphs[0].bounds.y0,
            "{cmd} accent must sit above base"
        );
    }

    let over = compile_expr("overline(x + y)", 48.0);
    let under = compile_expr("underline(x + y)", 48.0);
    let over_rule = over.glyphs.iter().find(|g| is_horizontal_rule(g)).expect("overline rule");
    let under_rule = under.glyphs.iter().find(|g| is_horizontal_rule(g)).expect("underline rule");
    assert!(over_rule.bounds.y1 < over.glyphs[0].bounds.y0);
    assert!(under_rule.bounds.y0 > under.glyphs[0].bounds.y1);
}

#[test]
fn tex_spacing_reclassifies_unary_minus_and_tightens_sin_parens() {
    let unary = compile_expr("a + -b", 48.0);
    assert_eq!(unary.glyphs.len(), 4); // a, +, −, b
    let gap_plus_to_minus = unary.glyphs[2].bounds.x0 - unary.glyphs[1].bounds.x1;
    let gap_minus_to_b = unary.glyphs[3].bounds.x0 - unary.glyphs[2].bounds.x1;
    assert!(
        gap_plus_to_minus > gap_minus_to_b + 3.0,
        "unary minus should attach tightly to b ({gap_minus_to_b}) vs binary + ({gap_plus_to_minus})"
    );

    let sin_paren = compile_expr("sin(x)", 48.0);
    let sin_bare = compile_expr("sin x", 48.0);
    let gap_paren = sin_paren.glyphs[3].bounds.x0 - sin_paren.glyphs[2].bounds.x1;
    let gap_bare = sin_bare.glyphs[3].bounds.x0 - sin_bare.glyphs[2].bounds.x1;
    assert!(
        gap_bare > gap_paren + 2.0,
        "sin x ({gap_bare}) needs thin space vs sin(x) ({gap_paren})"
    );
}

#[test]
fn quoted_text_shares_exact_baseline_and_supports_cjk() {
    let compiled = compile_expr("\"y = \" x", 48.0);
    assert!(compiled.glyphs.len() >= 3);
    let text_y_baseline = compiled.glyphs[0].baseline_y;
    let math_x_baseline = compiled.glyphs.last().expect("math x").baseline_y;
    assert!(
        (text_y_baseline - math_x_baseline).abs() < 0.05,
        "text baseline ({text_y_baseline}) and math baseline ({math_x_baseline}) must align"
    );
    let eq_glyph = compiled.glyphs[1].bounds;
    let x_glyph = compiled.glyphs.last().unwrap().bounds;
    assert!(
        x_glyph.x0 - eq_glyph.x1 > 6.0,
        "trailing space in '\"y = \"' must create visible gap"
    );

    let cjk = compile_expr("text(\"面积 = \") r^2", 48.0);
    assert!(cjk.glyphs.len() >= 5, "CJK inside math should render via fallback body font");
}

#[test]
fn grouped_terms_emit_contiguous_non_overlapping_ranges_in_order() {
    let ctx = math_font_ctx();
    let req = TextCompileRequest::new(
        TextKind::Math,
        "abs(x)^@px{2} + abs(y)^@py{2} =",
        TextStyle::new("Open Sans", 48.0),
    );
    let grouped = compile_math_grouped(&req, &ctx).expect("grouped math compiles");
    assert_eq!(grouped.names.as_ref(), &["px", "py"]);
    assert_eq!(grouped.ranges.len(), 2);
    assert!(!grouped.ranges[0].is_empty());
    assert!(!grouped.ranges[1].is_empty());
    assert!(
        grouped.ranges[0].end < grouped.ranges[1].start,
        "unmarked '+' separates px and py"
    );
    assert!(grouped.ranges[1].end < grouped.glyphs.len(), "trailing '=' stays unmarked");

    // Empty term keeps monotonic cursor range without panic
    let req_empty = TextCompileRequest::new(
        TextKind::Math,
        "@a{x} + @empty{} + @b{y}",
        TextStyle::new("Open Sans", 48.0),
    );
    let g_empty = compile_math_grouped(&req_empty, &ctx).expect("empty term compiles");
    assert_eq!(g_empty.names.as_ref(), &["a", "empty", "b"]);
    assert_eq!(g_empty.ranges.len(), 3);
    assert!(g_empty.ranges[0].end <= g_empty.ranges[1].start);
    assert_eq!(g_empty.ranges[1].start, g_empty.ranges[1].end);
    assert!(g_empty.ranges[1].end < g_empty.ranges[2].start);

    // Layout-level validation rejects duplicate and nested terms even on hand-built ASTs
    let ast = MathNode::Row(vec![
        MathNode::Term {
            name: "dup".into(),
            body: Box::new(MathNode::Number("1".into())),
        },
        MathNode::Term {
            name: "dup".into(),
            body: Box::new(MathNode::Number("2".into())),
        },
    ]);
    let bundle = MathFontBundle::resolve(&req.style, &ctx, &ast).unwrap();
    let faces = bundle.parse().unwrap();
    let err = layout_math(&ast, &bundle, &faces, &req, &ctx)
        .err()
        .expect("duplicate must fail");
    assert!(err.to_string().contains("duplicate"));

    let nested = MathNode::Term {
        name: "outer".into(),
        body: Box::new(MathNode::Term {
            name: "inner".into(),
            body: Box::new(MathNode::Symbol {
                text: "x".into(),
                class: MathClass::Ord,
                variant: MathVariant::Italic,
                is_big_op: false,
                limits: false,
            }),
        }),
    };
    let err = layout_math(&nested, &bundle, &faces, &req, &ctx)
        .err()
        .expect("nested must fail");
    assert!(err.to_string().contains("nested"));
}

#[test]
fn color_styled_scripts_and_max_width_scaling_work_correctly() {
    let colored = compile_expr("color(#ff0000, x) + color(blue, y)", 48.0);
    assert_eq!(colored.glyphs.len(), 3);
    assert_eq!(colored.glyphs[0].color, [255, 0, 0, 255]);
    assert_eq!(colored.glyphs[1].color, [255, 255, 255, 255]);
    assert_eq!(colored.glyphs[2].color, [0, 0, 255, 255]);

    let scripts = compile_expr("x_1^2", 48.0);
    assert_eq!(scripts.glyphs.len(), 3);
    let base_b = scripts.glyphs[0].bounds;
    let sub_b = scripts.glyphs[1].bounds;
    let sup_b = scripts.glyphs[2].bounds;
    assert!(sup_b.height() < base_b.height(), "superscript must scale down");
    assert!(
        sup_b.y1 < sub_b.y0,
        "superscript ({sup_b:?}) must sit above subscript ({sub_b:?})"
    );
    assert!(sup_b.x0 >= base_b.x1 - 2.0);

    let ctx = math_font_ctx();
    let wide_req = TextCompileRequest {
        max_width: 120.0,
        ..TextCompileRequest::new(
            TextKind::Math,
            "a + b + c + d + e + f = g + h",
            TextStyle::new("Open Sans", 48.0),
        )
    };
    let fitted = compile_math(&wide_req, &ctx).expect("max_width math compiles");
    let measured_w = measure_text_paths(&fitted.glyphs)[0] * 2.0;
    assert!(
        measured_w <= 120.1 && measured_w > 110.0,
        "expected width fitted to <= 120, got {measured_w}"
    );

    // Ensure AST direct node smoke with parse_asciimath works for styled runs
    let styled = compile_expr("bb(R) + bf(x) + tt(0)", 48.0);
    assert!(styled.glyphs.len() >= 5);
    assert!(parse_asciimath("bb(R)").is_ok());
}

fn compile_isolated_char(ch: char, font_size: f32) -> TextPath {
    let ctx = math_font_ctx();
    let ast = MathNode::Symbol {
        text: ch.to_string(),
        class: MathClass::Ord,
        variant: MathVariant::Normal,
        is_big_op: false,
        limits: false,
    };
    let req = TextCompileRequest::new(TextKind::Math, "", TextStyle::new("Open Sans", font_size));
    let bundle = MathFontBundle::resolve(&req.style, &ctx, &ast).unwrap();
    let faces = bundle.parse().unwrap();
    let (face_idx, gid) = faces.resolve_char(ch).expect("char resolves");
    let mut builder = crate::geometry::PathBuilder(kurbo::BezPath::new());
    faces.faces[face_idx].outline_glyph(gid, &mut builder).expect("outline");
    let scale = f64::from(font_size) / f64::from(faces.faces[face_idx].units_per_em().max(1));
    builder.0.apply_affine(Affine::scale_non_uniform(scale, -scale));
    TextPath::new(builder.0, [255; 4], 1.0)
}

#[test]
fn single_char_subscripts_share_baseline_across_descenders() {
    let row = compile_expr("x_i + y_i + g_i", 48.0);
    // Glyphs: x(0), i(1), +(2), y(3), i(4), +(5), g(6), i(7)
    assert_eq!(row.glyphs.len(), 8);
    let sub_x_y = row.glyphs[1].baseline_y;
    let sub_y_y = row.glyphs[4].baseline_y;
    let sub_g_y = row.glyphs[7].baseline_y;
    assert!(
        (sub_x_y - sub_y_y).abs() < 0.01 && (sub_x_y - sub_g_y).abs() < 0.01,
        "x_i ({sub_x_y}), y_i ({sub_y_y}), g_i ({sub_g_y}) must share identical subscript baseline"
    );

    let styled = compile_expr("bf(y)_i + color(red, g)_i + x_i", 48.0);
    assert_eq!(styled.glyphs.len(), 8);
    assert!(
        (styled.glyphs[1].baseline_y - styled.glyphs[4].baseline_y).abs() < 0.01
            && (styled.glyphs[1].baseline_y - styled.glyphs[7].baseline_y).abs() < 0.01,
        "styled/colored single-char bases must preserve subscript baseline"
    );

    // Tall compound boxes still trigger superscript/subscript baseline drop.
    let tall = compile_expr("(frac(a, b))_0^2", 48.0);
    let plain = compile_expr("x_0^2", 48.0);
    let tall_sub = &tall.glyphs[tall.glyphs.len() - 2];
    let tall_sup = &tall.glyphs[tall.glyphs.len() - 1];
    let plain_sub = &plain.glyphs[1];
    let plain_sup = &plain.glyphs[2];
    let tall_base_baseline = tall.glyphs[0].baseline_y;
    let plain_base_baseline = plain.glyphs[0].baseline_y;
    assert!(
        (tall_sup.baseline_y - tall_base_baseline)
            < (plain_sup.baseline_y - plain_base_baseline) - 4.0,
        "tall compound box must raise superscript relative to baseline"
    );
    assert!(
        (tall_sub.baseline_y - tall_base_baseline)
            > (plain_sub.baseline_y - plain_base_baseline) + 4.0,
        "tall compound box must drop subscript relative to baseline"
    );
}

#[test]
fn integral_side_scripts_tuck_subscript_and_kern_helper() {
    let compiled = compile_expr("int_0^oo f(x)", 48.0);
    let int_g = compiled.glyphs[0].bounds;
    let sub_0 = compiled.glyphs[1].bounds;
    let sup_oo = compiled.glyphs[2].bounds;
    let f_g = compiled.glyphs[3].bounds;

    assert!(int_g.height() > 60.0, "display integral must be tall: {int_g:?}");
    assert!(
        sub_0.x0 < sup_oo.x0 - 8.0,
        "integral subscript ({sub_0:?}) must tuck left relative to superscript ({sup_oo:?})"
    );
    assert!(
        sub_0.x0 > int_g.x0 + int_g.width() * 0.35,
        "integral subscript ({sub_0:?}) must sit right of lower stem ({int_g:?})"
    );
    let mut lower_stem_max_x = f64::NEG_INFINITY;
    kurbo::flatten(compiled.glyphs[0].path.iter(), 0.25, |el| match el {
        kurbo::PathEl::MoveTo(p) | kurbo::PathEl::LineTo(p) if p.y >= sub_0.y0 - 2.0 => {
            lower_stem_max_x = lower_stem_max_x.max(p.x);
        },
        _ => {},
    });
    assert!(
        lower_stem_max_x < sub_0.x0,
        "integral lower hook ({lower_stem_max_x}) must not collide with subscript ({sub_0:?})"
    );
    assert!(
        sup_oo.x0 < int_g.x1 + 8.0,
        "integral superscript ({sup_oo:?}) must attach at advance, not adv+ic ({int_g:?})"
    );
    assert!(f_g.x0 > sup_oo.x1, "integrand ({f_g:?}) must clear upper limit ({sup_oo:?})");

    let inline_int = compile_expr("inline(int_0^1 x)", 48.0);
    assert!(
        inline_int.glyphs[0].bounds.height() < int_g.height() * 0.8,
        "inline integral must be shorter than display integral"
    );
    assert!(inline_int.glyphs[1].bounds.x0 < inline_int.glyphs[2].bounds.x0);

    // Absent MATH.kern_info returns 0.0 cleanly; staircase helper matches OpenType spec.
    let ctx = math_font_ctx();
    let ast = parse_asciimath("x").unwrap();
    let bundle = MathFontBundle::resolve(&TextStyle::new("Open Sans", 48.0), &ctx, &ast).unwrap();
    let faces = bundle.parse().unwrap();
    let (_, gid) = faces.resolve_char('x').unwrap();
    assert_eq!(faces.math_kern_at(0, gid, 10.0, MathKernCorner::TopRight, 48.0), 0.0);

    let heights = [100_i16, 400];
    let kerns = [-80_i16, -30, 10];
    let eval = |h| {
        eval_staircase_kern(
            heights.len() as u16,
            |i| heights.get(i as usize).copied(),
            |i| kerns.get(i as usize).copied(),
            h,
        )
    };
    assert_eq!(eval(50.0), -80);
    assert_eq!(eval(100.0), -30);
    assert_eq!(eval(399.9), -30);
    assert_eq!(eval(400.0), 10);
}

#[test]
fn limits_and_style_overrides_control_size_and_stacking() {
    for expr in ["limits(int)_0^1", "limits int_0^1", "limits(int_0^1)"] {
        let c = compile_expr(expr, 48.0);
        assert_eq!(c.glyphs.len(), 3, "{expr} emits int, sub, sup");
        let int_g = c.glyphs[0].bounds;
        let sub_0 = c.glyphs[1].bounds;
        let sup_1 = c.glyphs[2].bounds;
        assert!(sup_1.y1 < int_g.y0, "{expr}: sup ({sup_1:?}) above int ({int_g:?})");
        assert!(sub_0.y0 > int_g.y1, "{expr}: sub ({sub_0:?}) below int ({int_g:?})");
        assert!((sup_1.center().x - int_g.center().x).abs() < 16.0);
    }

    for expr in ["nolimits(sum)_(k=1)^n", "scripts(sum)_(k=1)^n"] {
        let c = compile_expr(expr, 48.0);
        let sum_g = c.glyphs[0].bounds;
        let sub_g = union_bounds(&c.glyphs[1..4]);
        let sup_g = c.glyphs[4].bounds;
        assert!(
            sub_g.x0 >= sum_g.x1 - 4.0,
            "{expr}: sub ({sub_g:?}) to right of sum ({sum_g:?})"
        );
        assert!(
            sup_g.x0 >= sum_g.x1 - 4.0,
            "{expr}: sup ({sup_g:?}) to right of sum ({sum_g:?})"
        );
    }

    let disp_sum = compile_expr("sum_(k=1)^n k", 48.0);
    let inl_sum = compile_expr("inline(sum_(k=1)^n k)", 48.0);
    assert!(
        inl_sum.glyphs[0].bounds.height() < disp_sum.glyphs[0].bounds.height() * 0.75,
        "inline sum must be smaller than display sum"
    );
    assert!(
        inl_sum.glyphs[1].bounds.x0 >= inl_sum.glyphs[0].bounds.x1 - 4.0,
        "inline sum uses side scripts"
    );

    let inl_limits = compile_expr("inline(limits(sum)_(k=1)^n k)", 48.0);
    assert!(inl_limits.glyphs[0].bounds.height() < disp_sum.glyphs[0].bounds.height() * 0.75);
    assert!(inl_limits.glyphs[4].bounds.y1 < inl_limits.glyphs[0].bounds.y0);
    assert!(inl_limits.glyphs[1].bounds.y0 > inl_limits.glyphs[0].bounds.y1);

    let frac_plain = compile_expr("frac(sum_(k=1)^n k, 2)", 48.0);
    let frac_disp = compile_expr("frac(display(sum_(k=1)^n k), 2)", 48.0);
    assert!(
        frac_disp.glyphs[0].bounds.height() > frac_plain.glyphs[0].bounds.height() * 1.4,
        "display(...) inside fraction restores display operator size"
    );
}

#[test]
fn dotless_ij_under_top_accents_and_dtls_flac_helpers() {
    let dotless_it_i = compile_isolated_char('\u{1D6A4}', 48.0);
    let dotless_up_i = compile_isolated_char('\u{0131}', 48.0);
    let dotted_it_i = compile_isolated_char('\u{1D456}', 48.0);
    let hat_i = compile_expr("hat(i)", 48.0);
    let hat_rm_i = compile_expr("hat(rm(i))", 48.0);
    assert_eq!(hat_i.glyphs.len(), 2);
    assert!(
        hat_i.glyphs[0].bounds.height() < dotted_it_i.bounds.height() * 0.85,
        "hat(i) base ({:?}) must be shorter than dotted italic i ({:?})",
        hat_i.glyphs[0].bounds,
        dotted_it_i.bounds
    );
    assert!(
        (hat_i.glyphs[0].bounds.height() - dotless_it_i.bounds.height()).abs() < 0.2,
        "hat(i) base must match U+1D6A4 dotless italic i height"
    );
    assert!(
        (hat_rm_i.glyphs[0].bounds.height() - dotless_up_i.bounds.height()).abs() < 0.2,
        "hat(rm(i)) base must match U+0131 dotless upright i height"
    );
    assert!(hat_i.glyphs[1].bounds.y1 < hat_i.glyphs[0].bounds.y0);

    for cmd in [
        "hat(j)",
        "hat(rm(j))",
        "vec(i)",
        "bar(j)",
        "dot(i)",
        "tilde(j)",
    ] {
        let c = compile_expr(cmd, 48.0);
        assert_eq!(c.glyphs.len(), 2, "{cmd} emits dotless base + accent");
        assert!(c.glyphs[1].bounds.y1 < c.glyphs[0].bounds.y0, "{cmd} accent clears base");
    }

    // Underline does NOT drop the dot on i.
    let ul_i = compile_expr("underline(i)", 48.0);
    assert!(
        (ul_i.glyphs[0].bounds.height() - dotted_it_i.bounds.height()).abs() < 0.2,
        "underline(i) must keep dotted i"
    );

    // Subscripts inside widehat keep their dots.
    let wide_sub = compile_expr("widehat(a_i + b_j)", 48.0);
    assert!(
        (wide_sub.glyphs[1].bounds.height() - dotted_it_i.bounds.height() * 0.7).abs() < 3.0,
        "subscript i inside widehat keeps dotted i"
    );

    // Direct dtls/flac helper checks on FiraMath.
    let ctx = math_font_ctx();
    let ast = parse_asciimath("i").unwrap();
    let bundle = MathFontBundle::resolve(&TextStyle::new("Open Sans", 48.0), &ctx, &ast).unwrap();
    let faces = bundle.parse().unwrap();
    let (_, gid_i) = faces.resolve_char('\u{1D456}').unwrap();
    let (_, gid_dotless) = faces.resolve_char('\u{1D6A4}').unwrap();
    assert_eq!(faces.dtls_glyph(0, gid_i), gid_dotless);
    assert_eq!(faces.flac_glyph(0, gid_i), gid_i);
}

#[test]
fn wide_accents_and_cancel_render_vector_geometry() {
    for expr in [
        "widehat(a + b)",
        "widetilde(x + y)",
        "overrightarrow(AB)",
        "vec(AB)",
    ] {
        let c = compile_expr(expr, 48.0);
        let body = union_bounds(&c.glyphs[..c.glyphs.len() - 1]);
        let acc = c.glyphs.last().expect("accent path").bounds;
        assert!(
            acc.y1 < body.y0,
            "{expr}: wide accent ({acc:?}) must sit strictly above body ({body:?})"
        );
        assert!(
            acc.width() >= body.width() * 0.85,
            "{expr}: wide accent ({acc:?}) must span body width ({body:?})"
        );
    }

    // Single-char vec(v) keeps glyph accent.
    assert_eq!(compile_expr("vec(v)", 48.0).glyphs.len(), 2);

    let canceled = compile_expr("cancel(x + y)", 48.0);
    assert_eq!(canceled.glyphs.len(), 4); // x, +, y, slash
    let body = union_bounds(&canceled.glyphs[..3]);
    let slash = canceled.glyphs[3].bounds;
    assert!(slash.x0 < body.x0 && slash.x1 > body.x1, "cancel slash spans body width");
    assert!(slash.y0 < body.y0 && slash.y1 > body.y1, "cancel slash crosses body height");
}

#[test]
fn braces_and_stacks_align_and_preserve_classes() {
    let ob = compile_expr("overbrace(a + b, n)", 48.0);
    assert_eq!(ob.glyphs.len(), 5); // a, +, b, brace, n
    let ob_body = union_bounds(&ob.glyphs[..3]);
    let ob_brace = ob.glyphs[3].bounds;
    let ob_lbl = ob.glyphs[4].bounds;
    assert!(ob_lbl.y1 < ob_brace.y0 && ob_brace.y1 < ob_body.y0);
    assert!(
        ob_brace.width() >= ob_body.width() && (ob_brace.width() - ob_body.width()) < 10.0,
        "overbrace ({ob_brace:?}) should match body box width ({ob_body:?})"
    );
    assert!((ob_lbl.center().x - ob_body.center().x).abs() < 2.5);
    assert_eq!(ob.glyphs.len(), compile_expr("overbrace(a + b)^n", 48.0).glyphs.len());

    let ub = compile_expr("underbrace(x, \"long label\")", 48.0);
    let x_b = ub.glyphs[0].bounds;
    let ub_brace = ub.glyphs[1].bounds;
    let lbl_b = union_bounds(&ub.glyphs[2..]);
    assert!(x_b.y1 < ub_brace.y0 && ub_brace.y1 < lbl_b.y0);
    assert!((x_b.center().x - lbl_b.center().x).abs() < 1.5);
    assert!((ub_brace.center().x - lbl_b.center().x).abs() < 1.5);

    let os = compile_expr("overset(?, =)", 48.0);
    assert_eq!(os.glyphs.len(), 2); // ?, =
    assert!(os.glyphs[0].bounds.y1 < os.glyphs[1].bounds.y0);
    assert!((os.glyphs[0].bounds.center().x - os.glyphs[1].bounds.center().x).abs() < 1.5);

    let us = compile_expr("underset(n -> oo, lim)", 48.0);
    let lim_b = union_bounds(&us.glyphs[..3]);
    let under_b = union_bounds(&us.glyphs[3..]);
    assert!(under_b.y0 > lim_b.y1);
    assert!((under_b.center().x - lim_b.center().x).abs() < 1.5);

    // Stack preserves Rel spacing around '='!
    let plain_eq = compile_expr("a = b", 48.0);
    let stacked_eq = compile_expr("a overset(?, =) b", 48.0);
    let plain_gap = plain_eq.glyphs[1].bounds.x0 - plain_eq.glyphs[0].bounds.x1;
    let stack_gap = stacked_eq.glyphs[2].bounds.x0 - stacked_eq.glyphs[0].bounds.x1;
    assert!((plain_gap - stack_gap).abs() < 0.5, "overset preserves Rel spacing");

    // Term grouping inside Brace and Stack works cleanly.
    let ctx = math_font_ctx();
    let req = TextCompileRequest::new(
        TextKind::Math,
        "overbrace(@b{a + b}, @l{n}) + overset(@t{?}, @e{=})",
        TextStyle::new("Open Sans", 48.0),
    );
    let grouped = compile_math_grouped(&req, &ctx).expect("grouped braces & stacks");
    assert_eq!(grouped.names.as_ref(), &["b", "l", "t", "e"]);
    assert!(grouped.ranges.iter().all(|r| !r.is_empty()));
}

#[test]
fn aligned_rows_and_explicit_spacing_work_correctly() {
    let aligned = compile_expr("a &= b + c \\\\ d + e &= f", 48.0);
    let cmd_aligned = compile_expr("aligned(a &= b + c; d + e &= f)", 48.0);
    assert_eq!(aligned.glyphs.len(), cmd_aligned.glyphs.len());
    for (g0, g1) in aligned.glyphs.iter().zip(cmd_aligned.glyphs.iter()) {
        assert!((g0.bounds.x0 - g1.bounds.x0).abs() < 0.01);
        assert!((g0.bounds.y0 - g1.bounds.y0).abs() < 0.01);
    }
    // Row 0: a(0), =(1), b(2), +(3), c(4); Row 1: d(5), +(6), e(7), =(8), f(9)
    let r0 = union_bounds(&aligned.glyphs[0..5]);
    let r1 = union_bounds(&aligned.glyphs[5..10]);
    assert!(r0.y1 < r1.y0, "aligned rows must stack vertically");
    assert!(
        (aligned.glyphs[1].bounds.x0 - aligned.glyphs[8].bounds.x0).abs() < 0.05,
        "'=' signs must align vertically"
    );
    assert!(
        aligned.glyphs[0].bounds.x0 > aligned.glyphs[5].bounds.x0 + 20.0,
        "col 0 must right-align 'a' against 'd + e'"
    );

    // Multi-pair alignment: pair 1 & pair 2 separated cleanly.
    let multi = compile_expr("a &= b & c &= d \\\\ xx &= y & z &= ww", 48.0);
    let b_g = multi.glyphs[2].bounds;
    let c_g = multi.glyphs[3].bounds;
    assert!(c_g.x0 - b_g.x1 > 48.0, "pair separator gap must exceed 1em");

    // Explicit spacing commands.
    let gap = |expr: &str| {
        let c = compile_expr(expr, 48.0);
        c.glyphs[1].bounds.x0 - c.glyphs[0].bounds.x1
    };
    let g_neg = gap(r"a \! b");
    let g_base = gap("a b");
    let g_thin = gap(r"a \, b");
    let g_med = gap(r"a \: b");
    let g_thick = gap(r"a \; b");
    let g_quad = gap("a quad b");
    let g_qquad = gap("a qquad b");
    assert!(g_neg < g_base - 4.0);
    assert!(
        g_base < g_thin
            && g_thin < g_med
            && g_med < g_thick
            && g_thick < g_quad
            && g_quad < g_qquad
    );

    let int_plain = compile_expr("int int", 48.0);
    let int_tight = compile_expr(r"int \! int", 48.0);
    let int_gap_plain = int_plain.glyphs[1].bounds.x0 - int_plain.glyphs[0].bounds.x1;
    let int_gap_tight = int_tight.glyphs[1].bounds.x0 - int_tight.glyphs[0].bounds.x1;
    assert!((int_gap_plain - int_gap_tight - 8.0).abs() < 0.2);

    let unary_after_space = compile_expr(r"\, - x", 48.0);
    assert_eq!(unary_after_space.glyphs.len(), 2);
}

#[test]
fn fallback_probing_visits_new_composite_ast_nodes() {
    let ctx = math_font_ctx();
    for expr in [
        "overbrace(a + b, \u{10FFFF})",
        "overset(\u{10FFFF}, =)",
        "display(\u{10FFFF})",
        "aligned(a &= \u{10FFFF})",
    ] {
        let missing = missing_text_glyphs(TextKind::Math, expr, "Open Sans", 400.0, "normal", &ctx);
        assert_eq!(missing, vec!['\u{10FFFF}'], "expected missing glyph inside '{expr}'");
    }
    assert!(
        missing_text_glyphs(
            TextKind::Math,
            "overbrace(a + b, n) + overset(?, =) + aligned(x &= 1 \\\\ y &= 2)",
            "Open Sans",
            400.0,
            "normal",
            &ctx,
        )
        .is_empty()
    );
}

#[test]
fn colored_and_styled_display_sum_stacks_limits_above_and_below() {
    for expr in ["color(red, sum)_(i=1)^n", "bf(sum)_(i=1)^n"] {
        let compiled = compile_expr(expr, 48.0);
        let sum_g = compiled.glyphs[0].bounds;
        let sub_box = union_bounds(&compiled.glyphs[1..4]);
        let sup_box = compiled.glyphs[4].bounds;
        assert!(
            sup_box.y1 < sum_g.y0,
            "{expr}: upper limit ({sup_box:?}) must sit above sum ({sum_g:?})"
        );
        assert!(
            sub_box.y0 > sum_g.y1,
            "{expr}: lower limit ({sub_box:?}) must sit below sum ({sum_g:?})"
        );
    }
}

#[test]
fn limits_override_flows_through_color_and_term_wrappers() {
    let stacked = compile_expr("limits(color(red, int_0^1))", 48.0);
    assert_eq!(stacked.glyphs.len(), 3);
    let int_g = stacked.glyphs[0].bounds;
    let sub_0 = stacked.glyphs[1].bounds;
    let sup_1 = stacked.glyphs[2].bounds;
    assert!(sup_1.y1 < int_g.y0, "limits(color(red, int_0^1)): sup above int");
    assert!(sub_0.y0 > int_g.y1, "limits(color(red, int_0^1)): sub below int");

    let side = compile_expr("nolimits(@s{sum_(k=1)^n})", 48.0);
    let sum_g = side.glyphs[0].bounds;
    let sub_g = union_bounds(&side.glyphs[1..4]);
    let sup_g = side.glyphs[4].bounds;
    assert!(sub_g.x0 >= sum_g.x1 - 4.0, "nolimits(@s{{sum_(k=1)^n}}): sub to right");
    assert!(sup_g.x0 >= sum_g.x1 - 4.0, "nolimits(@s{{sum_(k=1)^n}}): sup to right");
}
