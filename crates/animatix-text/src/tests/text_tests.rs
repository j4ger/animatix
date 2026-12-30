use super::*;

use crate::compiler::compile_text_cached;
use crate::request::{TextCompileRequest, TextStyle};

#[path = "font_overlays.rs"]
mod font_overlays;

fn compile_request_with_defaults(
    compiler: &mut TextCompiler,
    content: &str,
    kind: TextKind,
    language: &str,
    font_ctx: &FontContext,
) -> std::sync::Arc<[crate::TextPath]> {
    let request = TextCompileRequest {
        code: Default::default(),
        kind,
        content,
        language,
        palette: compiler.highlight_palette.as_ref(),
        style: TextStyle::new("Open Sans", 24.0),
        max_width: 0.0,
        max_lines: None,
        text_align: "left",
        overflow: "visible",
    };
    compiler
        .compile_request(&request, font_ctx)
        .expect("text compile should succeed")
}

#[test]
fn bundled_face_answers_a_weight_and_style_query() {
    let regular = bundled_face("Open Sans", 400.0, "normal").expect("Open Sans");
    assert_eq!((regular.weight, regular.style), (400.0, "normal"));

    // Style wins over weight: asking for bold-italic must not hand back a
    // roman face just because its weight is nearer.
    let bold_italic = bundled_face("Open Sans", 700.0, "italic").expect("Open Sans");
    assert_eq!((bold_italic.weight, bold_italic.style), (700.0, "italic"));
    let italic = bundled_face("Open Sans", 500.0, "italic").expect("Open Sans");
    assert_eq!((italic.weight, italic.style), (400.0, "italic"));

    // Static selection still clamps to its nearest shipped face. The rich
    // fast path separately instances the variable face through weight 800.
    assert_eq!(bundled_face("Open Sans", 900.0, "normal").unwrap().weight, 700.0);
    assert_eq!(bundled_face("Open Sans", 100.0, "normal").unwrap().weight, 400.0);

    // A one-face family answers every query — what a slim build has.
    assert_eq!(bundled_face("Noto Sans SC", 700.0, "italic").unwrap().weight, 400.0);
    assert!(bundled_face("Times New Roman", 700.0, "normal").is_none());
}

/// The same query, proven through the compiler: bold text is wider than
/// regular at the same size, and a weight the bundle has no face for lands
/// on the nearest one rather than silently on Regular.
#[test]
fn compile_text_fast_honours_weight_for_a_bundled_family() {
    let width_of = |weight: f32| {
        let compiled = compile_text_fast(
            "Weight makes the ink",
            "Open Sans",
            weight,
            "normal",
            64.0,
            [1.0, 1.0, 1.0, 1.0],
            0.0,
            0.0,
            &FontContext::new(),
        )
        .expect("compile");
        let mut box_: Option<kurbo::Rect> = None;
        for tp in &compiled.glyphs {
            let at_hand = tp.path.bounding_box();
            box_ = Some(match box_ {
                Some(acc) => acc.union(at_hand),
                None => at_hand,
            });
        }
        let width = box_.map(|r| r.width() as f32).unwrap_or(0.0_f32);
        assert!(width > 0.0, "the line has no extent");
        (width, compiled.glyphs.len())
    };
    let (regular, count): (f32, usize) = width_of(400.0);
    let (bold, bold_count): (f32, usize) = width_of(700.0);
    assert_eq!(count, bold_count, "the same text must shape the same glyph count");
    assert!(bold > regular + 1.0, "weight 700 must be wider than 400: {bold} vs {regular}");
    // Out-of-range requests clamp at the selected face's supported maximum.
    assert!(
        (width_of(900.0).0 - width_of(800.0).0).abs() < 0.01,
        "weight 900 should clamp to the variable face maximum"
    );
}

#[test]
fn fast_path_instances_variable_weight_through_outline_and_hardware_runs() {
    let font_ctx = test_font_ctx();
    let compiled = |weight| {
        compile_text_fast(
            "Weight makes the ink",
            "Open Sans",
            weight,
            "normal",
            64.0,
            [1.0; 4],
            0.0,
            0.0,
            &font_ctx,
        )
        .expect("fast variable font should compile")
    };
    let widths: Vec<_> = [400.0, 450.0, 500.0, 550.0, 600.0, 650.0, 700.0]
        .into_iter()
        .map(|weight| {
            let result = compiled(weight);
            let bounds = result
                .glyphs
                .iter()
                .map(|glyph| glyph.bounds)
                .reduce(|a, b| a.union(b))
                .expect("glyph outlines");
            let run = &result.hardware_layout.as_ref().expect("hardware glyphs").runs[0];
            assert!(!run.normalized_coords.is_empty(), "variable axes reach Vello");
            (bounds.width(), std::sync::Arc::clone(&run.normalized_coords))
        })
        .collect();
    for pair in widths.windows(2) {
        assert!(pair[1].0 > pair[0].0 + 0.5, "ink width should follow wght: {widths:?}");
        assert_ne!(pair[0].1, pair[1].1, "hardware variation coordinates should follow wght");
    }
}

#[test]
fn bundled_fonts_include_sans_cjk_math_and_mono() {
    assert!(bundled_face("Open Sans", 400.0, "normal").is_some());
    assert!(bundled_face("Noto Sans SC", 400.0, "normal").is_some());
    assert!(bundled_face("Fira Math", 400.0, "normal").is_some());
    assert!(bundled_face(DEFAULT_CODE_FONT_FAMILY, 400.0, "normal").is_some());
    assert!(bundled_face(DEFAULT_CODE_FONT_FAMILY, 700.0, "italic").is_some());
}

/// `load_font_bytes` must grow the database: the embed's `add_font` path
/// depends on it (the web sandbox has no system fonts, so a runtime font is
/// the only way to extend coverage). Both text paths resolve families
/// through this database.
#[test]
fn load_font_bytes_grows_the_database() {
    let mut ctx = FontContext::new();
    let before = ctx.db().faces().count();

    ctx.load_font_bytes(BUNDLED_FONTS[0].data.to_vec());
    assert_eq!(
        ctx.db().faces().count(),
        before + 1,
        "the registered face must land in the database"
    );
    assert!(
        ctx.load_face("Open Sans", 400.0, "normal").is_some(),
        "the re-registered bundled family must stay resolvable"
    );
}

/// The embed registers all `data-fonts` in one batch before a build; that
/// path must grow the database by every face without requiring one clone per
/// font.
#[test]
fn load_fonts_loads_a_batch() {
    let mut ctx = FontContext::new();
    let before = ctx.db().faces().count();
    ctx.load_fonts(vec![
        BUNDLED_FONTS[0].data.to_vec(),
        BUNDLED_FONTS[1].data.to_vec(),
    ]);
    assert_eq!(ctx.db().faces().count(), before + 2);
}

/// CJK text must shape through the bundled Noto Sans SC face: the wasm
/// sandbox has no system fonts, so without this face every CJK character
/// was silently skipped and the text rendered empty.
#[test]
fn cjk_text_shapes_through_the_bundled_cjk_face() {
    let font_ctx = test_font_ctx();
    let compiled = compile_text_fast(
        "你好动画",
        "Open Sans",
        400.0,
        "normal",
        24.0,
        [1.0; 4],
        0.0,
        0.0,
        &font_ctx,
    )
    .unwrap();
    assert_eq!(compiled.glyphs.len(), 4, "every CJK character must shape to a glyph");
    for glyph in &compiled.glyphs {
        let bbox = glyph.path.bounding_box();
        assert!(bbox.width() > 0.0 && bbox.height() > 0.0, "CJK glyphs must have outlines");
    }
}

fn test_font_db() -> &'static std::sync::Arc<fontdb::Database> {
    use std::sync::OnceLock;
    static DB: OnceLock<std::sync::Arc<fontdb::Database>> = OnceLock::new();
    DB.get_or_init(|| {
        let mut db = (**system_fonts_db()).clone();
        for bf in BUNDLED_FONTS {
            if bf.family == "Open Sans" {
                db.load_font_data(bf.data.to_vec());
            }
        }
        std::sync::Arc::new(db)
    })
}

/// Helper: create a default FontContext (loads system fonts, may be slow on CI).
fn test_font_ctx() -> FontContext {
    static CONTEXT: std::sync::OnceLock<FontContext> = std::sync::OnceLock::new();
    CONTEXT
        .get_or_init(|| FontContext::with_database(std::sync::Arc::clone(test_font_db())))
        .clone()
}

/// `max_lines` must cap the number of wrapped lines the fast text path
/// emits, and must be part of the cache key (so a capped compile is not
/// served the uncapped entry).
#[test]
fn max_lines_caps_wrapped_lines() {
    let font_ctx = test_font_ctx();
    let text = "the quick brown fox jumps over the lazy dog and keeps running";

    let line_count = |max_lines: Option<usize>| {
        let request = TextCompileRequest {
            max_width: 120.0,
            max_lines,
            ..TextCompileRequest::new(TextKind::Text, text, TextStyle::new("Open Sans", 24.0))
        };
        let compiled = compile_text_cached(&request, &font_ctx).expect("wrapped text compiles");
        let mut lines: Vec<u32> = compiled.paths.iter().map(|p| u32::from(p.line_idx)).collect();
        lines.sort_unstable();
        lines.dedup();
        lines.len()
    };

    let uncapped = line_count(None);
    assert!(uncapped > 1, "the fixture must wrap to several lines, got {uncapped}");
    assert_eq!(line_count(Some(1)), 1, "max_lines: 1 must keep exactly one line");
    assert_eq!(line_count(Some(2)), 2, "max_lines: 2 must keep exactly two lines");
    // The cache must not alias the capped and uncapped compiles.
    assert_eq!(line_count(None), uncapped);
}

#[test]
fn is_plain_text_basic() {
    assert!(is_plain_text("Hello World"));
    assert!(is_plain_text("abc123"));
    assert!(is_plain_text(""));
    assert!(!is_plain_text("Hello\nWorld"));
    assert!(!is_plain_text("Hello *World*"));
    assert!(!is_plain_text("$x^2$"));
    assert!(!is_plain_text("#emoji"));
    assert!(!is_plain_text("`code`"));
    assert!(!is_plain_text("Hello_World"));
    assert!(!is_plain_text("a/b"));
}

#[test]
fn bundled_default_font_covers_bold_and_italic() {
    let mut sigs = std::collections::HashSet::new();
    for bf in BUNDLED_FONTS.iter().filter(|bf| bf.family == "Open Sans") {
        let face = ttf_parser::Face::parse(bf.data, 0).expect("bundled face parses");
        let _ = face.weight();
        sigs.insert(format!("{}:{}", bf.weight.round() as i32, bf.style));
    }
    assert_eq!(sigs.len(), 4, "expected regular+bold+italic+bold-italic, got {sigs:?}");
}

/// Request for a `Code` compile at the tests' default monospace typography.
fn code_request<'a>(
    code: &'a str,
    language: &'a str,
    palette: Option<&'a HighlightPalette>,
) -> TextCompileRequest<'a> {
    TextCompileRequest {
        language,
        palette,
        ..TextCompileRequest::new(TextKind::Code, code, TextStyle::new("monospace", 24.0))
    }
}

#[test]
fn code_source_rows_survive_blank_lines_and_wrapping() {
    let code = "a\r\n\r\n\tlong row with many words\r\nz";
    let request = TextCompileRequest {
        max_width: 105.0,
        code: crate::CodeOptions {
            tab_width: 2,
            line_numbers: true,
            first_line: 8,
            track_lines: true,
        },
        ..code_request(code, "", None)
    };
    let compiled = compile_text_cached(&request, &test_font_ctx()).unwrap();
    let rows: std::collections::BTreeSet<_> =
        compiled.paths.iter().filter_map(|path| path.source_line).collect();
    assert_eq!(rows.into_iter().collect::<Vec<_>>(), [0, 1, 2, 3]);
    let wrapped_lines: std::collections::BTreeSet<_> = compiled
        .paths
        .iter()
        .filter(|path| path.source_line == Some(2))
        .map(|path| path.line_idx)
        .collect();
    assert!(wrapped_lines.len() > 1, "{wrapped_lines:?}");
}

/// Distinct glyph fill colors produced by a `Code` compilation of the same
/// snippet under `language` ("" = plain).
fn distinct_code_colors(language: &str) -> usize {
    let font_ctx = test_font_ctx();
    let cached =
        compile_text_cached(&code_request("fn main() { let x = 42; }", language, None), &font_ctx)
            .expect("Code compiles");
    let mut colors: Vec<String> = cached.paths.iter().map(|p| format!("{:?}", p.color)).collect();
    colors.sort();
    colors.dedup();
    colors.len()
}

#[test]
fn code_highlight_adds_glyph_colors() {
    assert_eq!(distinct_code_colors(""), 1, "plain Code draws in the actor color");
    assert!(
        distinct_code_colors("rust") > 1,
        "a recognized language must highlight tokens with distinct colors"
    );
}

#[test]
fn unknown_highlight_language_renders_plain() {
    // An unsupported `language` warns and falls back to the plain single-color render.
    assert_eq!(distinct_code_colors("not-a-language"), 1);
}

/// Highlighting recolors tokens but must not change layout: the plain and
/// highlighted renders of the same snippet have identical glyph counts and
/// total advance width.
#[test]
fn highlight_preserves_spacing() {
    let font_ctx = test_font_ctx();
    let code = "fn main() {\n    let x = 42;\n}";
    let measure = |language: &str| {
        let cached = compile_text_cached(&code_request(code, language, None), &font_ctx)
            .expect("Code compiles");
        let width = cached.paths.iter().map(|p| p.path.bounding_box().width()).sum::<f64>();
        (cached.paths.len(), width)
    };
    let (plain_n, plain_w) = measure("");
    let (hl_n, hl_w) = measure("rust");
    assert!(plain_n > 10, "plain render should have glyphs, got {plain_n}");
    assert!(hl_n > 10, "highlighted render should have glyphs, got {hl_n}");
    assert_eq!(plain_n, hl_n, "highlighting must not change the glyph count");
    assert!(
        (plain_w - hl_w).abs() < plain_w * 0.02 + 1.0,
        "highlighting must not change the total width: plain={plain_w} highlighted={hl_w}"
    );
}

#[test]
fn highlighted_and_plain_code_keep_the_same_literal_geometry() {
    let fonts = test_font_ctx();
    let source =
        "fn main() {\r\n\tlet win = \"C:\\tmp\";\r\n\r\n\t// ```` \\\\ not markup\r\n}\r\n";
    let measure = |language| {
        let mut request = code_request(source, language, None);
        request.style.font_family = DEFAULT_CODE_FONT_FAMILY;
        let compiled = compile_text_cached(&request, &fonts).unwrap();
        compiled.paths.iter().map(|p| (p.bounds, p.line_idx)).collect::<Vec<_>>()
    };
    let plain = measure("");
    assert!(!plain.is_empty());
    let highlighted = measure("RUST");
    assert_eq!(highlighted.len(), plain.len());
    for (index, ((a, a_line), (b, b_line))) in plain.iter().zip(&highlighted).enumerate() {
        assert_eq!(a_line, b_line, "source line for glyph {index}");
        assert!(
            (a.x0 - b.x0).abs() < 0.01
                && (a.y0 - b.y0).abs() < 0.01
                && (a.x1 - b.x1).abs() < 0.01
                && (a.y1 - b.y1).abs() < 0.01,
            "glyph {index} moved when recolored: {a:?} vs {b:?}"
        );
    }
}

#[test]
fn language_is_part_of_text_cache_key() {
    let font_ctx = test_font_ctx();
    let compile = |lang: &str| {
        compile_text_cached(&code_request("def f(x): return x", lang, None), &font_ctx)
            .expect("Code compiles")
    };
    let python = compile("python");
    let rust = compile("rust");
    let python_again = compile("python");
    assert!(
        std::sync::Arc::ptr_eq(&python, &python_again),
        "the same (content, language) pair is a cache hit"
    );
    assert!(
        !std::sync::Arc::ptr_eq(&python, &rust),
        "different languages of the same content must not share a cache entry"
    );
}

/// A palette with distinct sentinel colours per role, for assertions.
fn sentinel_palette() -> HighlightPalette {
    HighlightPalette {
        keyword: [0.0, 1.0, 0.0, 1.0],
        function: [1.0, 1.0, 0.0, 1.0],
        string: [0.0, 1.0, 1.0, 1.0],
        number: [1.0, 0.0, 1.0, 1.0],
        comment: [0.5, 0.5, 0.5, 1.0],
        interpolation: [0.0, 0.0, 1.0, 1.0],
        escape: [1.0, 0.0, 0.0, 1.0],
        annotation: [0.0, 1.0, 0.5, 1.0],
    }
}

fn compile_code_with(
    font_ctx: &FontContext,
    code: &str,
    palette: Option<&HighlightPalette>,
) -> std::sync::Arc<CachedText> {
    compile_text_cached(&code_request(code, "rust", palette), font_ctx).expect("Code compiles")
}

fn glyph_hexes(cached: &CachedText) -> Vec<String> {
    cached
        .paths
        .iter()
        .map(|p| {
            let [r, g, b, _a] = p.color;
            format!("#{r:02x}{g:02x}{b:02x}")
        })
        .collect()
}

#[test]
fn highlight_palette_recolours_tokens() {
    let font_ctx = test_font_ctx();
    let with =
        glyph_hexes(&compile_code_with(&font_ctx, "fn main() {}", Some(&sentinel_palette())));
    assert!(
        with.iter().any(|h| h.eq_ignore_ascii_case("#00ff00")),
        "a token should take its palette role colour, got {with:?}"
    );
    let without = glyph_hexes(&compile_code_with(&font_ctx, "fn main() {}", None));
    assert!(
        !without.iter().any(|h| h.eq_ignore_ascii_case("#00ff00")),
        "no palette must keep the built-in theme colours, got {without:?}"
    );
}

#[test]
fn palette_is_part_of_text_cache_key() {
    let font_ctx = test_font_ctx();
    let code = "fn main() {}";
    let a = sentinel_palette();
    let mut b = sentinel_palette();
    b.keyword = [0.2, 0.3, 0.4, 1.0];
    let ca = compile_code_with(&font_ctx, code, Some(&a));
    let cb = compile_code_with(&font_ctx, code, Some(&b));
    let ca_again = compile_code_with(&font_ctx, code, Some(&a));
    assert!(std::sync::Arc::ptr_eq(&ca, &ca_again), "same palette + content is a cache hit");
    assert!(
        !std::sync::Arc::ptr_eq(&ca, &cb),
        "different palettes must not share a cache entry"
    );
}

#[test]
fn is_latin_text_basic() {
    assert!(is_latin_text("Hello World"));
    assert!(is_latin_text("Café")); // Latin-1 Supplement
    assert!(is_latin_text("Âmbit")); // Latin Extended-A
    assert!(is_latin_text(""));
    assert!(!is_latin_text("中文"));
    assert!(!is_latin_text("Привет"));
    assert!(!is_latin_text("مرحبا"));
}

/// Owned face handles share their font bytes without leaking them.
#[test]
fn load_face_reuses_shared_owned_bytes() {
    let font_ctx = test_font_ctx();
    let first = font_ctx.load_face("Open Sans", 400.0, "normal").expect("face data");
    let second = font_ctx.load_face("Open Sans", 400.0, "normal").expect("face data");
    assert!(std::sync::Arc::ptr_eq(&first.bytes, &second.bytes));
    assert!(ttf_parser::Face::parse(&first.bytes, first.face_index).is_ok());
}

#[test]
fn fast_path_produces_glyphs() {
    let font_ctx = test_font_ctx();
    let family = "Open Sans";

    assert!(
        font_ctx.load_face(family, 400.0, "normal").is_some(),
        "Open Sans font should be loadable"
    );

    let compiled = compile_text_fast(
        "Hello",
        family,
        400.0,                // weight
        "normal",             // style
        48.0,                 // size
        [1.0, 1.0, 1.0, 1.0], // white
        0.0,                  // letter_spacing
        0.0,                  // word_spacing
        &font_ctx,
    )
    .expect("fast path should succeed");

    assert!(!compiled.glyphs.is_empty(), "Should produce glyph paths");

    assert!(compiled.ascent > 0.0);
    assert!(compiled.descent < 0.0);
}

#[test]
fn fast_path_with_bold_weight() {
    let font_ctx = test_font_ctx();
    let family = "Open Sans";

    assert!(
        font_ctx.load_face(family, 700.0, "normal").is_some(),
        "Open Sans bold should be loadable"
    );

    let compiled = compile_text_fast(
        "Bold Text",
        family,
        700.0, // bold
        "normal",
        48.0,
        [1.0, 1.0, 1.0, 1.0],
        0.0,
        0.0,
        &font_ctx,
    )
    .expect("bold fast path should succeed");

    assert!(!compiled.glyphs.is_empty(), "Bold text should produce glyph paths");
}

mod caching;
mod layout;
mod unicode;

#[test]
fn load_font_bytes_ignores_empty_and_corrupt_data_without_materializing() {
    let baseline_id = FontContext::new().font_set_id();
    let mut ctx = FontContext::new();
    ctx.load_font_bytes(Vec::new());
    ctx.load_font_bytes(b"not a valid font file".to_vec());
    assert_eq!(ctx.registered_face_count(), 0);
    assert_eq!(ctx.font_set_id(), baseline_id);
}
