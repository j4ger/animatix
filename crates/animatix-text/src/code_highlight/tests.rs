use super::{HighlightPalette, HighlightRole, highlight_code_lines};

fn round_trip_assert(code: &str, lang: &str) -> Vec<Vec<(String, HighlightRole)>> {
    let lines = highlight_code_lines(code, lang)
        .unwrap_or_else(|| panic!("expected language {lang:?} to be recognized"));
    let expected: Vec<&str> = code.split('\n').collect();
    assert_eq!(lines.len(), expected.len(), "line count mismatch for {lang}");
    for (idx, (spans, orig)) in lines.iter().zip(expected.iter()).enumerate() {
        let joined: String = spans.iter().map(|(s, _)| s.as_str()).collect();
        assert_eq!(&joined, orig, "byte-for-byte mismatch on line {idx} for {lang}");
    }
    lines
}

fn has_token(lines: &[Vec<(String, HighlightRole)>], text: &str, role: HighlightRole) -> bool {
    lines.iter().flatten().any(|(t, r)| t == text && *r == role)
}

#[test]
fn palette_role_resolution_and_cache_bits() {
    let palette = HighlightPalette {
        keyword: [1.0, 0.0, 0.0, 1.0],
        function: [0.0, 1.0, 0.0, 1.0],
        string: [0.0, 0.0, 1.0, 1.0],
        number: [1.0, 1.0, 0.0, 1.0],
        comment: [0.5, 0.5, 0.5, 1.0],
        interpolation: [1.0, 0.0, 1.0, 1.0],
        escape: [0.0, 1.0, 1.0, 1.0],
        annotation: [0.2, 0.3, 0.4, 1.0],
    };

    assert_eq!(palette.resolve_role(HighlightRole::Base), None);
    assert_eq!(palette.resolve_role(HighlightRole::Keyword), Some(palette.keyword));
    assert_eq!(palette.resolve_role(HighlightRole::Function), Some(palette.function));
    assert_eq!(palette.resolve_role(HighlightRole::String), Some(palette.string));
    assert_eq!(palette.resolve_role(HighlightRole::Number), Some(palette.number));
    assert_eq!(palette.resolve_role(HighlightRole::Comment), Some(palette.comment));
    assert_eq!(palette.resolve_role(HighlightRole::Interpolation), Some(palette.interpolation));
    assert_eq!(palette.resolve_role(HighlightRole::Escape), Some(palette.escape));
    assert_eq!(palette.resolve_role(HighlightRole::Annotation), Some(palette.annotation));

    assert_eq!(HighlightPalette::default_role_color(HighlightRole::Base), None);
    let check_rgb = |role: HighlightRole, expected: [u8; 3]| {
        let c = HighlightPalette::default_role_color(role).expect("non-base role has default");
        let got = [
            (c[0] * 255.0).round() as u8,
            (c[1] * 255.0).round() as u8,
            (c[2] * 255.0).round() as u8,
        ];
        assert_eq!(got, expected, "default color mismatch for {role:?}");
        assert_eq!(c[3], 1.0);
    };
    check_rgb(HighlightRole::Keyword, [0xd7, 0x39, 0x48]);
    check_rgb(HighlightRole::Function, [0x4b, 0x69, 0xc6]);
    check_rgb(HighlightRole::String, [0x19, 0x88, 0x10]);
    check_rgb(HighlightRole::Number, [0xb6, 0x01, 0x57]);
    check_rgb(HighlightRole::Comment, [0x74, 0x74, 0x7c]);
    check_rgb(HighlightRole::Interpolation, [0x8b, 0x41, 0xb1]);
    check_rgb(HighlightRole::Escape, [0x1d, 0x6c, 0x76]);
    check_rgb(HighlightRole::Annotation, [0x30, 0x14, 0x14]);

    let bits = palette.cache_bits();
    assert_eq!(bits.len(), 32);
    let mut changed = palette;
    changed.escape[0] = 0.25;
    assert_ne!(bits, changed.cache_bits());
}

#[test]
fn empty_and_unknown_languages_return_none() {
    assert_eq!(highlight_code_lines("fn main() {}", ""), None);
    assert_eq!(highlight_code_lines("fn main() {}", "   "), None);
    assert_eq!(highlight_code_lines("fn main() {}", "not-a-language"), None);
}

#[test]
fn diff_and_patch_whole_line_roles() {
    let diff = "diff --git a/a.rs b/a.rs\nindex 111..222 100644\n--- a/a.rs\n+++ b/a.rs\n@@ -1,3 +1,3 @@ fn x()\n context\n-old\n+new\n";
    for lang in ["diff", "patch", " DIFF "] {
        let lines = round_trip_assert(diff, lang);
        assert_eq!(lines[0][0].1, HighlightRole::Comment);
        assert_eq!(lines[1][0].1, HighlightRole::Comment);
        assert_eq!(lines[2][0].1, HighlightRole::Comment);
        assert_eq!(lines[3][0].1, HighlightRole::Comment);
        assert_eq!(lines[4][0].1, HighlightRole::Interpolation);
        assert_eq!(lines[5][0].1, HighlightRole::Base);
        assert_eq!(lines[6][0].1, HighlightRole::Keyword);
        assert_eq!(lines[7][0].1, HighlightRole::String);
        assert!(lines[8].is_empty());
    }
}

#[test]
fn rust_tokens_multiline_raw_strings_escapes_and_comments() {
    let code = concat!(
        "#[derive(Debug)]\n",
        "/* outer /* nested */\n",
        "   still comment */\n",
        "pub async fn demo<'a>(n: u32, ok: bool, s: String) {\n",
        "    let x = 0xff_u32 + 3.14f64;\n",
        "    let msg = \"hi\\n{n}\";\n",
        "    let raw = r#\"line1\n",
        "    line2 \\n not escape\"#;\n",
        "    let simple = r\"C:\\tmp\";\n",
        "    let r#type = collect::<Vec<u8>>();\n",
        "    let rng = 1..10;\n",
        "    let ch = '\\n';\n",
        "    println!(\"{:?}\", x);\n",
        "}\n",
    );
    let lines = round_trip_assert(code, "RUST");
    assert!(has_token(&lines, "#[derive(Debug)]", HighlightRole::Annotation));
    assert!(has_token(&lines, "   still comment */", HighlightRole::Comment));
    assert!(has_token(&lines, "pub", HighlightRole::Keyword));
    assert!(has_token(&lines, "async", HighlightRole::Keyword));
    assert!(has_token(&lines, "fn", HighlightRole::Keyword));
    assert!(has_token(&lines, "demo", HighlightRole::Function));
    assert!(has_token(&lines, "'a", HighlightRole::Annotation));
    assert!(has_token(&lines, "u32", HighlightRole::Keyword));
    assert!(has_token(&lines, "bool", HighlightRole::Keyword));
    assert!(has_token(&lines, "String", HighlightRole::Interpolation));
    assert!(has_token(&lines, "0xff_u32", HighlightRole::Number));
    assert!(has_token(&lines, "3.14f64", HighlightRole::Number));
    assert!(has_token(&lines, "\\n", HighlightRole::Escape));
    assert!(has_token(&lines, "{n}", HighlightRole::Interpolation));
    assert!(has_token(&lines, "    line2 \\n not escape\"#", HighlightRole::String));
    assert!(has_token(&lines, "r\"C:\\tmp\"", HighlightRole::String));
    assert!(has_token(&lines, "type", HighlightRole::Keyword));
    assert!(has_token(&lines, "collect", HighlightRole::Function));
    assert!(has_token(&lines, "1", HighlightRole::Number));
    assert!(has_token(&lines, "10", HighlightRole::Number));
    assert!(has_token(&lines, "println", HighlightRole::Function));
    assert!(has_token(&lines, "{:?}", HighlightRole::Interpolation));
}

#[test]
fn brace_family_languages_and_amx_highlight() {
    let js = "import { x } from \"m\";\n@sealed\nexport async function go(v) {\n  const s = `hi ${v}\\n`;\n  return 0b1010;\n}";
    let js_lines = round_trip_assert(js, "tsx");
    assert!(has_token(&js_lines, "import", HighlightRole::Keyword));
    assert!(has_token(&js_lines, "@sealed", HighlightRole::Annotation));
    assert!(has_token(&js_lines, "go", HighlightRole::Function));
    assert!(has_token(&js_lines, "${v}", HighlightRole::Interpolation));
    assert!(has_token(&js_lines, "\\n", HighlightRole::Escape));
    assert!(has_token(&js_lines, "0b1010", HighlightRole::Number));

    let amx = "config { width: 1920 }\nscene intro {\n  box: Rect, color: #ff00aa\n  always { draw() }\n}";
    let amx_lines = round_trip_assert(amx, "amx");
    assert!(has_token(&amx_lines, "config", HighlightRole::Keyword));
    assert!(has_token(&amx_lines, "scene", HighlightRole::Keyword));
    assert!(has_token(&amx_lines, "Rect", HighlightRole::Interpolation));
    assert!(has_token(&amx_lines, "#ff00aa", HighlightRole::Number));
    assert!(has_token(&amx_lines, "always", HighlightRole::Keyword));
    assert!(has_token(&amx_lines, "draw", HighlightRole::Function));

    for (lang, snippet) in [
        ("c++", "#include <vector>\nint main() { return 0; }"),
        ("java", "@Override public void run() {}"),
        ("cs", "using System; var x = 1;"),
        ("go", "package main\nfunc main() { s := `raw\\n` }"),
        ("swift", "@MainActor func f(x: Int) { let s = \"\\(x)\" }"),
        ("kotlin", "fun greet(name: String) = \"hi ${name}\""),
        (
            "wgsl",
            "@vertex fn vs(@builtin(vertex_index) i: u32) -> vec4 { return vec4(0.0); }",
        ),
        ("glsl", "#version 450\nvoid main() { vec3 p = vec3(1.0); }"),
    ] {
        let lines = round_trip_assert(snippet, lang);
        assert!(lines.iter().flatten().any(|(_, r)| *r != HighlightRole::Base), "{lang}");
    }
}

#[test]
fn hash_family_languages_highlight_cleanly() {
    let py = "@dataclass\nasync def fetch(url: str):\n    msg = f\"get {url}\\n\"\n    doc = \"\"\"line 1\n    line 2\"\"\"\n    # done\n    return True";
    let py_lines = round_trip_assert(py, "python");
    assert!(has_token(&py_lines, "@dataclass", HighlightRole::Annotation));
    assert!(has_token(&py_lines, "async", HighlightRole::Keyword));
    assert!(has_token(&py_lines, "def", HighlightRole::Keyword));
    assert!(has_token(&py_lines, "fetch", HighlightRole::Function));
    assert!(has_token(&py_lines, "{url}", HighlightRole::Interpolation));
    assert!(has_token(&py_lines, "\\n", HighlightRole::Escape));
    assert!(has_token(&py_lines, "    line 2\"\"\"", HighlightRole::String));
    assert!(has_token(&py_lines, "# done", HighlightRole::Comment));
    assert!(has_token(&py_lines, "True", HighlightRole::Number));

    let sh = "#!/usr/bin/env bash\nif [ $# -gt 0 ]; then\n  echo \"hi ${USER}\\n\"\nfi # end";
    let sh_lines = round_trip_assert(sh, "bash");
    assert!(has_token(&sh_lines, "#!/usr/bin/env bash", HighlightRole::Comment));
    assert!(has_token(&sh_lines, "$#", HighlightRole::Interpolation));
    assert!(has_token(&sh_lines, "${USER}", HighlightRole::Interpolation));
    assert!(has_token(&sh_lines, "# end", HighlightRole::Comment));

    for (lang, snippet) in [
        ("toml", "[package]\nname = \"animatix\"\nenabled = true # ok"),
        ("yaml", "name: animatix\nenabled: true # ok"),
        ("ruby", "def hi(x)\n  \"#{x}\\n\"\nend"),
    ] {
        let lines = round_trip_assert(snippet, lang);
        assert!(lines.iter().flatten().any(|(_, r)| *r != HighlightRole::Base), "{lang}");
    }
}

#[test]
fn data_web_and_sql_languages_plus_utf8_safety() {
    let json = "{\"key\\n\": 12.5, \"ok\": true}";
    let json_lines = round_trip_assert(json, "json");
    assert!(has_token(&json_lines, "12.5", HighlightRole::Number));
    assert!(has_token(&json_lines, "true", HighlightRole::Keyword));
    assert!(has_token(&json_lines, "\\n", HighlightRole::Escape));

    let html = "<!-- a\nb -->\n<div class=\"box\">&amp;</div>";
    let html_lines = round_trip_assert(html, "html");
    assert!(has_token(&html_lines, "b -->", HighlightRole::Comment));
    assert!(has_token(&html_lines, "div", HighlightRole::Keyword));
    assert!(has_token(&html_lines, "class", HighlightRole::Function));
    assert!(has_token(&html_lines, "\"box\"", HighlightRole::String));
    assert!(has_token(&html_lines, "&amp;", HighlightRole::Escape));

    let css = "@media screen { .btn { color: #1a2b3c; width: 10px; } }";
    let css_lines = round_trip_assert(css, "css");
    assert!(has_token(&css_lines, "@media", HighlightRole::Annotation));
    assert!(has_token(&css_lines, ".btn", HighlightRole::Function));
    assert!(has_token(&css_lines, "#1a2b3c", HighlightRole::Number));
    assert!(has_token(&css_lines, "10px", HighlightRole::Number));

    let sql = "select count(*) FrOm users -- note\n/* multi\nline */ WhErE name = 'it''s' And active = TRUE;";
    let sql_lines = round_trip_assert(sql, "sql");
    assert!(has_token(&sql_lines, "select", HighlightRole::Keyword));
    assert!(has_token(&sql_lines, "count", HighlightRole::Function));
    assert!(has_token(&sql_lines, "FrOm", HighlightRole::Keyword));
    assert!(has_token(&sql_lines, "-- note", HighlightRole::Comment));
    assert!(has_token(&sql_lines, "''", HighlightRole::Escape));
    assert!(has_token(&sql_lines, "TRUE", HighlightRole::Number));

    // Malformed / UTF-8 / emoji / CJK stress test: never panics and stays byte-identical.
    let nasty = "let 🦀 = \"unclosed 🚀 中文\\";
    for lang in ["rust", "python", "json", "html", "css", "sql", "diff"] {
        round_trip_assert(nasty, lang);
    }
}
