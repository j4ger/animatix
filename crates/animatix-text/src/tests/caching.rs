use super::*;

// Tests exercise the request-based entry point directly.
use crate::compiler::compile_text_cached;
use crate::request::{TextCompileRequest, TextStyle};

#[test]
fn non_latin_text_uses_literal_fast_path() {
    let font_ctx = test_font_ctx();
    let mut compiler = TextCompiler::new();

    // Plain Text is literal Unicode and stays on the lightweight shaper.
    let paths =
        compile_request_with_defaults(&mut compiler, "中文测试", TextKind::Text, "", &font_ctx);
    assert_eq!(paths.len(), 4, "bundled Noto Sans SC should shape every Han glyph");
}

#[test]
fn code_kind_compiles_via_fast_code_path() {
    let font_ctx = test_font_ctx();
    let mut compiler = TextCompiler::new();

    let paths =
        compile_request_with_defaults(&mut compiler, "fn main()", TextKind::Code, "", &font_ctx);

    assert!(!paths.is_empty(), "Should produce glyph paths");
}

#[test]
fn compile_cache_keys_on_wrapping_params() {
    let font_ctx = test_font_ctx();
    clear_text_compile_cache();

    let common = |max_width: f32| {
        let request = TextCompileRequest {
            max_width,
            ..TextCompileRequest::new(TextKind::Math, "x^2", TextStyle::new("Open Sans", 24.0))
        };
        compile_text_cached(&request, &font_ctx).expect("cached math compile should succeed")
    };

    let unwrapped = common(0.0);
    let wrapped = common(20.0);

    // Distinct max_width must not collide in the cache key.
    assert_ne!(
        unwrapped.paths.as_ptr(),
        wrapped.paths.as_ptr(),
        "different max_width must produce distinct cache entries"
    );
    // Same inputs hit the same entry.
    let again = common(0.0);
    assert_eq!(
        unwrapped.paths.as_ptr(),
        again.paths.as_ptr(),
        "identical inputs must reuse the memoized entry"
    );

    clear_text_compile_cache();
    assert_eq!(text_compile_cache_len(), 0, "clear must empty the cache");
}

/// The request-based cache and [`TextCompiler::compile_request`] must agree: a
/// compiler compile is a cache hit on the same complete request a caller builds.
#[test]
fn request_and_compiler_share_the_cache_entry() {
    let font_ctx = test_font_ctx();
    clear_text_compile_cache();

    let request = TextCompileRequest::new(
        TextKind::Text,
        "Shared Cache Entry",
        TextStyle::new("Open Sans", 24.0),
    );
    let via_request = compile_text_cached(&request, &font_ctx).expect("request compile");

    let mut compiler = TextCompiler::new();
    let via_compiler = compile_request_with_defaults(
        &mut compiler,
        "Shared Cache Entry",
        TextKind::Text,
        "",
        &font_ctx,
    );
    assert!(
        std::sync::Arc::ptr_eq(&via_request.paths, &via_compiler),
        "the TextCompiler adapter must hit the request-built cache entry"
    );

    clear_text_compile_cache();
}

/// Regression for the removed flat 15-argument adapter: requests with
/// non-default `font_size`, `letter_spacing`, and `max_width` used to be passed
/// positionally, where swapping adjacent values still compiled but changed the
/// layout. `compile_request` must hand every request field to the cache
/// unchanged; a pointer match against the directly compiled request proves the
/// effective cache keys (and therefore all layout inputs) are identical.
#[test]
fn compile_request_preserves_adjacent_typography_and_wrapping_fields() {
    let font_ctx = test_font_ctx();
    clear_text_compile_cache();

    let mut style = TextStyle::new("Open Sans", 30.0);
    style.letter_spacing = 3.0;
    let request = TextCompileRequest {
        max_width: 120.0,
        ..TextCompileRequest::new(TextKind::Text, "adjacent fields regression", style)
    };

    let direct = compile_text_cached(&request, &font_ctx).expect("direct request compile");
    let compiler = TextCompiler::new();
    let via_compiler =
        compiler.compile_request(&request, &font_ctx).expect("compiler request compile");

    assert!(
        std::sync::Arc::ptr_eq(&direct.paths, &via_compiler),
        "compile_request must preserve font_size=30, letter_spacing=3, max_width=120"
    );

    // A request with the same content but transposed font_size/letter_spacing
    // must not share the entry; otherwise the test above could pass even if the
    // request fields were ignored.
    let mut transposed_style = TextStyle::new("Open Sans", 3.0);
    transposed_style.letter_spacing = 30.0;
    let transposed = TextCompileRequest {
        max_width: 120.0,
        ..TextCompileRequest::new(TextKind::Text, "adjacent fields regression", transposed_style)
    };
    let transposed_paths = compile_text_cached(&transposed, &font_ctx).expect("transposed compile");
    assert!(
        !std::sync::Arc::ptr_eq(&direct.paths, &transposed_paths.paths),
        "transposed typography fields must not reuse the original cache entry"
    );

    clear_text_compile_cache();
}

#[test]
fn grouped_math_compile_is_memoized() {
    let mut font_ctx = FontContext::empty();
    font_ctx.load_fonts([
        include_bytes!("../../assets/fonts/OpenSans-Variable.ttf").to_vec(),
        include_bytes!("../../assets/fonts/FiraMath-Regular.otf").to_vec(),
    ]);
    clear_text_compile_cache();

    let compile = || {
        let request = TextCompileRequest::new(
            TextKind::Math,
            "@lhs{E} @eq{=} @mass{m} @c2{c^2}",
            TextStyle::new("", 48.0),
        );
        crate::compile_math_grouped_cached(&request, &font_ctx)
            .expect("grouped math compile should succeed")
    };

    let first = compile();
    assert_eq!(grouped_text_compile_cache_len(), 1, "first compile memoizes");
    let second = compile();
    assert_eq!(
        grouped_text_compile_cache_len(),
        1,
        "identical inputs must reuse the memoized entry, not add one"
    );
    assert!(
        std::sync::Arc::ptr_eq(&first, &second),
        "memo hit must hand back the same entry"
    );
    assert!(!first.glyphs.is_empty(), "compile should emit glyphs");
    assert_eq!(first.ranges.len(), 4, "one range per @term");
    assert_eq!(first.names.as_ref(), ["lhs", "eq", "mass", "c2"]);
    assert!(first.ranges.iter().all(|range| !range.is_empty()));

    clear_text_compile_cache();
    assert_eq!(grouped_text_compile_cache_len(), 0, "clear must empty the grouped cache");
}

#[test]
fn font_set_content_identity_separates_custom_overlays() {
    clear_text_compile_cache();
    let compile = |font_ctx: &FontContext| {
        let request = TextCompileRequest::new(
            TextKind::Text,
            "font overlay isolation",
            TextStyle::new("Open Sans", 24.0),
        );
        compile_text_cached(&request, font_ctx).expect("cached text compile should succeed")
    };

    let mut first_ctx = test_font_ctx();
    let mut second_ctx = test_font_ctx();
    first_ctx.load_font_bytes(BUNDLED_FONTS[0].data.to_vec());
    second_ctx.load_font_bytes(BUNDLED_FONTS[1].data.to_vec());
    assert_ne!(first_ctx.font_set_id(), second_ctx.font_set_id());
    let before = compile(&first_ctx);
    let after = compile(&second_ctx);
    assert_ne!(
        before.paths.as_ptr(),
        after.paths.as_ptr(),
        "different font content must not share a compiled entry"
    );
    let again = compile(&first_ctx);
    assert_eq!(before.paths.as_ptr(), again.paths.as_ptr());
    clear_text_compile_cache();
}

#[test]
fn compile_cache_survives_new_compiler_instances() {
    let font_ctx = test_font_ctx();
    clear_text_compile_cache();

    let compile_with = || {
        let mut compiler = TextCompiler::new();
        compile_request_with_defaults(
            &mut compiler,
            "Survives Rebuild",
            TextKind::Text,
            "",
            &font_ctx,
        )
    };

    let first = compile_with();
    let second = compile_with();
    // A fresh TextCompiler (as created by every Timeline rebuild) must see
    // the entries produced by earlier instances.
    assert_eq!(
        first.as_ptr(),
        second.as_ptr(),
        "memoized results must survive across compiler instances"
    );
    clear_text_compile_cache();
}

#[test]
fn fast_path_letter_spacing() {
    let font_ctx = test_font_ctx();

    let compiled_no_spacing =
        compile_text_fast("AB", "Open Sans", 400.0, "normal", 48.0, [1.0; 4], 0.0, 0.0, &font_ctx)
            .unwrap();
    let paths_no_spacing = compiled_no_spacing.glyphs;

    let compiled_with_spacing = compile_text_fast(
        "AB",
        "Open Sans",
        400.0,
        "normal",
        48.0,
        [1.0; 4],
        10.0,
        0.0,
        &font_ctx, // 10pt letter spacing
    )
    .unwrap();
    let paths_with_spacing = compiled_with_spacing.glyphs;

    let bbox_no = measure_text_paths(&paths_no_spacing);
    let bbox_with = measure_text_paths(&paths_with_spacing);

    assert!(
        bbox_with[0] > bbox_no[0],
        "Letter spacing should increase width: no_spacing={:.3}, with_spacing={:.3}",
        bbox_no[0],
        bbox_with[0]
    );
}

#[test]
fn fast_path_resolves_bundled_and_system_fonts() {
    let font_ctx = test_font_ctx();

    // Open Sans is bundled, should always work
    let face = font_ctx.load_face("Open Sans", 400.0, "normal");
    assert!(face.is_some(), "Open Sans should resolve");

    // Try system font (may or may not exist, but shouldn't crash)
    let _ = font_ctx.load_face("Arial", 400.0, "normal");
    let _ = font_ctx.load_face("sans-serif", 400.0, "normal");
}

#[test]
fn compile_text_fast_empty_string() {
    let font_ctx = test_font_ctx();
    let compiled =
        compile_text_fast("", "Open Sans", 400.0, "normal", 48.0, [1.0; 4], 0.0, 0.0, &font_ctx)
            .unwrap();

    assert!(compiled.glyphs.is_empty(), "Empty string should produce no paths");
    assert!(compiled.ascent == 0.0, "Empty string should have zero ascent");
}

#[test]
fn wrapped_fast_path_produces_multiple_lines() {
    let font_ctx = test_font_ctx();
    let text = "Hello world this is a long string that should wrap";
    let compiled_single =
        compile_text_fast(text, "Open Sans", 400.0, "normal", 24.0, [1.0; 4], 0.0, 0.0, &font_ctx)
            .unwrap();
    let paths_single = compiled_single.glyphs;

    let compiled_wrapped = compile_text_fast_wrapped(
        text,
        "Open Sans",
        400.0,
        "normal",
        24.0,
        1.2,
        [1.0; 4],
        0.0,
        0.0,
        &font_ctx,
        50.0,
        None,
        "left",
        "visible",
    )
    .unwrap();
    let paths_wrapped = compiled_wrapped.glyphs;

    assert!(!paths_wrapped.is_empty(), "Wrapped text should produce glyphs");

    let single_bbox = measure_text_paths(&paths_single);
    let wrapped_bbox = measure_text_paths(&paths_wrapped);

    assert!(
        wrapped_bbox[1] > single_bbox[1],
        "Wrapped text should be taller (multi-line): single_h={:.3}, wrapped_h={:.3}",
        single_bbox[1],
        wrapped_bbox[1]
    );
}

/// Coverage diagnostics use exactly the same resolved faces as literal Text.
#[test]
fn missing_glyph_probe_reports_uncovered_chars() {
    let ctx = FontContext::with_database(std::sync::Arc::new(fontdb::Database::new()));
    let probe =
        |text: &str| missing_text_glyphs(TextKind::Text, text, "Open Sans", 400.0, "normal", &ctx);
    assert!(probe("softmax(QK / sqrt(d))").is_empty());
    assert!(probe("你好").is_empty(), "native bundle includes Chinese fallback");
    assert!(probe("multi\nline").is_empty());
    assert!(probe("e\u{301}\u{200d}").is_empty(), "shaping controls are not tofu");
    assert_eq!(probe("x\u{10ffff}"), vec!['\u{10ffff}']);
}

#[test]
fn opposite_order_font_databases_produce_identical_fingerprint_and_fallbacks() {
    let faces: &[&[u8]] = &[
        include_bytes!("../../assets/fonts/OpenSans-Regular.ttf"),
        include_bytes!("../../assets/fonts/NotoSansSC-Common.ttf"),
        include_bytes!("../../assets/fonts/FiraMath-Regular.otf"),
        include_bytes!("../../assets/fonts/DejaVuSansMono.ttf"),
    ];

    let mut db_forward = fontdb::Database::new();
    for bytes in faces {
        db_forward.load_font_data(bytes.to_vec());
    }

    let mut db_reverse = fontdb::Database::new();
    for bytes in faces.iter().rev() {
        db_reverse.load_font_data(bytes.to_vec());
    }

    let ctx_forward = FontContext::with_database(std::sync::Arc::new(db_forward));
    let ctx_reverse = FontContext::with_database(std::sync::Arc::new(db_reverse));

    assert_eq!(
        ctx_forward.font_set_id(),
        ctx_reverse.font_set_id(),
        "FontSetId fingerprint must not depend on fontdb insertion / readdir order"
    );
    assert_eq!(
        ctx_forward.font_for_glyphs(&['A', '中', '∑']),
        ctx_reverse.font_for_glyphs(&['A', '中', '∑']),
        "font_for_glyphs must select identical faces regardless of database insertion order"
    );

    for ch in ['A', '中', '∑'] {
        let fwd = ctx_forward.fallback_face_for_char(ch).expect("forward fallback");
        let rev = ctx_reverse.fallback_face_for_char(ch).expect("reverse fallback");
        assert_eq!(fwd.family, rev.family, "fallback family mismatch for {ch:?}");
        assert_eq!(fwd.face_index, rev.face_index, "fallback face_index mismatch for {ch:?}");
        assert_eq!(fwd.bytes.as_ref(), rev.bytes.as_ref(), "fallback bytes mismatch for {ch:?}");
    }
}

#[test]
fn cross_process_text_compilation_digest_is_deterministic() {
    use sha2::{Digest, Sha256};

    if std::env::var_os("ANIMATIX_TEXT_SUBPROCESS_PROBE").is_some() {
        clear_text_compile_cache();
        let font_ctx = FontContext::new();
        let mut hasher = Sha256::new();
        hasher.update(font_ctx.font_set_id().0);

        // Compile Latin, CJK fallback, wrapped text, Code, and Math, then push
        // past TEXT_COMPILE_CACHE_CAP (1000) to exercise deterministic eviction.
        let samples = [
            (TextKind::Text, "Deterministic Pixel A/B", "Open Sans", 0.0),
            (TextKind::Text, "跨进程字体回退与缓存确定性验证", "Open Sans", 0.0),
            (
                TextKind::Text,
                "Wrapped deterministic layout across multiple lines",
                "Open Sans",
                96.0,
            ),
            (TextKind::Code, "fn main() -> u32 { 42 }", "DejaVu Sans Mono", 0.0),
            (TextKind::Math, "sum_(i=1)^n x_i^2 = alpha / beta", "Open Sans", 0.0),
        ];
        for (kind, content, family, max_width) in samples {
            let req = TextCompileRequest {
                max_width,
                language: if kind == TextKind::Code { "rust" } else { "" },
                ..TextCompileRequest::new(kind, content, TextStyle::new(family, 28.0))
            };
            let compiled = compile_text_cached(&req, &font_ctx).expect("subprocess compile");
            hasher.update(compiled.ascent.to_bits().to_le_bytes());
            hasher.update(compiled.descent.to_bits().to_le_bytes());
            hasher.update(compiled.baseline_offset.to_bits().to_le_bytes());
            hasher.update(compiled.half_size[0].to_bits().to_le_bytes());
            hasher.update(compiled.half_size[1].to_bits().to_le_bytes());
            hasher.update((compiled.paths.len() as u64).to_le_bytes());
            for path in compiled.paths.iter() {
                hasher.update(path.color);
                for el in path.path.elements() {
                    let tag_and_coords: [f64; 7] = match *el {
                        kurbo::PathEl::MoveTo(p) => [1.0, p.x, p.y, 0.0, 0.0, 0.0, 0.0],
                        kurbo::PathEl::LineTo(p) => [2.0, p.x, p.y, 0.0, 0.0, 0.0, 0.0],
                        kurbo::PathEl::QuadTo(p1, p2) => [3.0, p1.x, p1.y, p2.x, p2.y, 0.0, 0.0],
                        kurbo::PathEl::CurveTo(p1, p2, p3) => {
                            [4.0, p1.x, p1.y, p2.x, p2.y, p3.x, p3.y]
                        },
                        kurbo::PathEl::ClosePath => [5.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0],
                    };
                    for v in tag_and_coords {
                        hasher.update(v.to_bits().to_le_bytes());
                    }
                }
            }
        }

        // Trigger cache eviction past TEXT_COMPILE_CACHE_CAP (1000) and hash
        // which probes remain resident so RandomState eviction cannot diverge.
        let mut keys = Vec::with_capacity(1005);
        for i in 0..1005 {
            let label = format!("probe_item_{i:04}");
            keys.push(label);
        }
        for label in &keys {
            let req = TextCompileRequest::new(
                TextKind::Text,
                label.as_str(),
                TextStyle::new("Open Sans", 18.0),
            );
            let _ = compile_text_cached(&req, &font_ctx).expect("eviction probe compile");
        }
        hasher.update((text_compile_cache_len() as u64).to_le_bytes());

        let digest: [u8; 32] = hasher.finalize().into();
        let hex: String = digest.iter().map(|b| format!("{b:02x}")).collect();
        println!("ANIMATIX_DETERMINISM_DIGEST:{hex}");
        return;
    }

    let exe = std::env::current_exe().expect("current test binary");
    let run_child = || {
        let out = std::process::Command::new(&exe)
            .env("ANIMATIX_TEXT_SUBPROCESS_PROBE", "1")
            .args([
                "cross_process_text_compilation_digest_is_deterministic",
                "--nocapture",
            ])
            .output()
            .expect("spawn child test process");
        assert!(
            out.status.success(),
            "child test failed: stdout={}\nstderr={}",
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        );
        let stdout = String::from_utf8_lossy(&out.stdout);
        stdout
            .lines()
            .find_map(|line| line.strip_prefix("ANIMATIX_DETERMINISM_DIGEST:"))
            .unwrap_or_else(|| panic!("missing digest line in child output: {stdout}"))
            .to_string()
    };

    let digest_a = run_child();
    let digest_b = run_child();
    assert_eq!(digest_a.len(), 64);
    assert_eq!(
        digest_a, digest_b,
        "fresh OS processes must produce identical FontSetId, glyph outlines, and cache eviction state"
    );
}
