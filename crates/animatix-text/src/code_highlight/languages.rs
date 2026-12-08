//! Language registry, family classification, keyword tables, and per-family
//! token rules for lightweight syntax highlighting.

use super::lexer::{
    InterpMode, LexerState, LineBuilder, QuoteSpec, can_start_dot_number, find_balanced_delimiter,
    is_call_ahead, is_ident_start, next_char_end, scan_dashed_ident, scan_escape, scan_ident,
    scan_number, scan_quoted_string, scan_raw_string_body, scan_shell_dollar,
    scan_triple_string_body, skip_hspace, start_block_comment,
};
use super::palette::HighlightRole;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum LangKind {
    Diff,
    Brace(BraceLang),
    Hash(HashLang),
    Json,
    Markup,
    Css,
    Sql,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum BraceLang {
    Rust,
    CFamily,
    Java,
    CSharp,
    Go,
    JsTs,
    Swift,
    Kotlin,
    Wgsl,
    Glsl,
    Amx,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum HashLang {
    Python,
    Shell,
    Toml,
    Yaml,
    Ruby,
}

/// Resolve a language identifier or common alias to its highlighter family.
pub(super) fn parse_language(language: &str) -> Option<LangKind> {
    match language.trim().to_ascii_lowercase().as_str() {
        "diff" | "patch" => Some(LangKind::Diff),
        "rust" | "rs" => Some(LangKind::Brace(BraceLang::Rust)),
        "c" | "cpp" | "c++" | "cc" | "cxx" | "h" | "hpp" => {
            Some(LangKind::Brace(BraceLang::CFamily))
        },
        "java" => Some(LangKind::Brace(BraceLang::Java)),
        "cs" | "csharp" => Some(LangKind::Brace(BraceLang::CSharp)),
        "go" => Some(LangKind::Brace(BraceLang::Go)),
        "js" | "javascript" | "ts" | "typescript" | "jsx" | "tsx" => {
            Some(LangKind::Brace(BraceLang::JsTs))
        },
        "swift" => Some(LangKind::Brace(BraceLang::Swift)),
        "kotlin" | "kt" => Some(LangKind::Brace(BraceLang::Kotlin)),
        "wgsl" => Some(LangKind::Brace(BraceLang::Wgsl)),
        "glsl" => Some(LangKind::Brace(BraceLang::Glsl)),
        "amx" | "animatix" => Some(LangKind::Brace(BraceLang::Amx)),
        "python" | "py" => Some(LangKind::Hash(HashLang::Python)),
        "sh" | "bash" | "zsh" | "shell" => Some(LangKind::Hash(HashLang::Shell)),
        "toml" => Some(LangKind::Hash(HashLang::Toml)),
        "yaml" | "yml" => Some(LangKind::Hash(HashLang::Yaml)),
        "ruby" | "rb" => Some(LangKind::Hash(HashLang::Ruby)),
        "json" => Some(LangKind::Json),
        "html" | "xml" => Some(LangKind::Markup),
        "css" => Some(LangKind::Css),
        "sql" => Some(LangKind::Sql),
        _ => None,
    }
}

pub(super) fn backtick_quote_spec(kind: LangKind) -> QuoteSpec {
    match kind {
        LangKind::Brace(lang) => brace_quote_spec(lang, b'`'),
        _ => QuoteSpec::new(b'`', true, InterpMode::None, true),
    }
}

pub(super) fn lex_language_token(
    line: &str,
    i: usize,
    kind: LangKind,
    state: &mut LexerState,
    out: &mut LineBuilder,
) -> usize {
    match kind {
        LangKind::Brace(lang) => lex_brace_token(line, i, lang, state, out),
        LangKind::Hash(lang) => lex_hash_token(line, i, lang, state, out),
        LangKind::Json => lex_json_token(line, i, out),
        LangKind::Markup => lex_markup_token(line, i, state, out),
        LangKind::Css => lex_css_token(line, i, state, out),
        LangKind::Sql => lex_sql_token(line, i, state, out),
        LangKind::Diff => line.len(),
    }
}

fn has_word(table: &str, ident: &str) -> bool {
    table.split(' ').any(|kw| kw == ident)
}

fn is_pascal_type(ident: &str) -> bool {
    let mut bytes = ident.bytes();
    bytes.next().is_some_and(|b| b.is_ascii_uppercase()) && bytes.any(|b| b.is_ascii_lowercase())
}

// ── Diff / Patch ─────────────────────────────────────────────────────────────

pub(super) fn highlight_diff_line(line: &str) -> Vec<(String, HighlightRole)> {
    if line.is_empty() {
        return Vec::new();
    }
    let role = if line.starts_with("+++")
        || line.starts_with("---")
        || line.starts_with("diff ")
        || line.starts_with("index ")
    {
        HighlightRole::Comment
    } else if line.starts_with('+') {
        HighlightRole::String
    } else if line.starts_with('-') {
        HighlightRole::Keyword
    } else if line.starts_with("@@") && line[2..].contains("@@") {
        HighlightRole::Interpolation
    } else {
        HighlightRole::Base
    };
    vec![(line.to_string(), role)]
}

// ── Brace / Slash family ─────────────────────────────────────────────────────

fn brace_quote_spec(lang: BraceLang, quote: u8) -> QuoteSpec {
    let is_bt = quote == b'`';
    let interp = match (lang, is_bt) {
        (BraceLang::JsTs, true) | (BraceLang::Kotlin, false) => InterpMode::DollarBrace,
        (BraceLang::Rust, false) => InterpMode::RustFormat,
        (BraceLang::Swift, false) => InterpMode::SwiftParen,
        _ => InterpMode::None,
    };
    QuoteSpec::new(
        quote,
        !(is_bt && lang == BraceLang::Go),
        interp,
        is_bt && matches!(lang, BraceLang::JsTs | BraceLang::Go),
    )
}

fn lex_brace_token(
    line: &str,
    i: usize,
    lang: BraceLang,
    state: &mut LexerState,
    out: &mut LineBuilder,
) -> usize {
    let bytes = line.as_bytes();
    if bytes[i..].starts_with(b"//") {
        return out.emit(line, i, line.len(), HighlightRole::Comment);
    }
    if bytes[i..].starts_with(b"/*") {
        let nested = matches!(lang, BraceLang::Rust | BraceLang::Swift);
        return start_block_comment(line, i, nested, state, out);
    }
    if let Some((open_end, hashes)) = try_rust_raw_prefix(bytes, i, lang) {
        out.push(&line[i..open_end], HighlightRole::String);
        let (ni, ns) = scan_raw_string_body(line, open_end, hashes, out);
        *state = ns;
        return ni;
    }
    if lang == BraceLang::Rust && matches!(bytes[i], b'b' | b'c') && bytes.get(i + 1) == Some(&b'"')
    {
        return scan_quoted_string(
            line,
            i,
            2,
            QuoteSpec::simple(b'"', true),
            HighlightRole::String,
            out,
        )
        .0;
    }
    if matches!(bytes[i], b'"' | b'`') {
        let spec = brace_quote_spec(lang, bytes[i]);
        let (ni, ns) = scan_quoted_string(line, i, 1, spec, HighlightRole::String, out);
        *state = ns;
        return ni;
    }
    if bytes[i] == b'\'' {
        return if lang == BraceLang::Rust {
            lex_rust_char_or_lifetime(line, i, out)
        } else {
            scan_quoted_string(
                line,
                i,
                1,
                QuoteSpec::simple(b'\'', true),
                HighlightRole::String,
                out,
            )
            .0
        };
    }
    if bytes[i] == b'#' {
        return lex_brace_hash(line, i, lang, out);
    }
    if bytes[i] == b'@' && bytes.get(i + 1).copied().is_some_and(is_ident_start) {
        return out.emit(line, i, scan_ident(line, i + 1), HighlightRole::Annotation);
    }
    if bytes[i].is_ascii_digit() || can_start_dot_number(bytes, i) {
        return out.emit(line, i, scan_number(line, i, true, false), HighlightRole::Number);
    }
    if is_ident_start(bytes[i]) {
        let end = scan_ident(line, i);
        let is_call = is_call_ahead(bytes, end, lang == BraceLang::Rust);
        return out.emit(line, i, end, brace_ident_role(&line[i..end], lang, is_call));
    }
    out.emit(line, i, next_char_end(line, i), HighlightRole::Base)
}

fn try_rust_raw_prefix(bytes: &[u8], i: usize, lang: BraceLang) -> Option<(usize, usize)> {
    if !matches!(lang, BraceLang::Rust | BraceLang::Amx) {
        return None;
    }
    let mut k = i + usize::from(matches!(bytes[i], b'b' | b'c') && bytes.get(i + 1) == Some(&b'r'));
    if bytes.get(k) != Some(&b'r') {
        return None;
    }
    k += 1;
    let hash_start = k;
    while bytes.get(k) == Some(&b'#') {
        k += 1;
    }
    (bytes.get(k) == Some(&b'"')).then_some((k + 1, k - hash_start))
}

fn lex_rust_char_or_lifetime(line: &str, i: usize, out: &mut LineBuilder) -> usize {
    let bytes = line.as_bytes();
    if bytes.get(i + 1) == Some(&b'\\') {
        let esc_end = scan_escape(line, i + 1);
        if bytes.get(esc_end) == Some(&b'\'') {
            out.push("'", HighlightRole::String);
            out.push(&line[i + 1..esc_end], HighlightRole::Escape);
            out.push("'", HighlightRole::String);
            return esc_end + 1;
        }
    } else if i + 1 < bytes.len() && bytes[i + 1] != b'\'' {
        let char_end = next_char_end(line, i + 1);
        if bytes.get(char_end) == Some(&b'\'') {
            return out.emit(line, i, char_end + 1, HighlightRole::String);
        }
    }
    if bytes.get(i + 1).copied().is_some_and(is_ident_start) {
        return out.emit(line, i, scan_ident(line, i + 1), HighlightRole::Annotation);
    }
    out.emit(line, i, i + 1, HighlightRole::Base)
}

fn lex_brace_hash(line: &str, i: usize, lang: BraceLang, out: &mut LineBuilder) -> usize {
    let bytes = line.as_bytes();
    if matches!(lang, BraceLang::Rust | BraceLang::Amx) {
        let bracket = i + 1 + usize::from(bytes.get(i + 1) == Some(&b'!'));
        if bytes.get(bracket) == Some(&b'[') {
            let end =
                find_balanced_delimiter(line, bracket, b'[', b']').map_or(line.len(), |c| c + 1);
            return out.emit(line, i, end, HighlightRole::Annotation);
        }
    }
    if lang == BraceLang::Amx {
        let mut k = i + 1;
        while k < bytes.len() && bytes[k].is_ascii_hexdigit() {
            k += 1;
        }
        if matches!(k - i - 1, 3 | 4 | 6 | 8)
            && !bytes.get(k).is_some_and(|b| b.is_ascii_alphanumeric() || *b == b'_')
        {
            return out.emit(line, i, k, HighlightRole::Number);
        }
    }
    if matches!(lang, BraceLang::CFamily | BraceLang::CSharp | BraceLang::Glsl)
        && bytes.get(i + 1).copied().is_some_and(is_ident_start)
    {
        return out.emit(line, i, scan_ident(line, i + 1), HighlightRole::Annotation);
    }
    out.emit(line, i, i + 1, HighlightRole::Base)
}

const COMMON_BRACE_KW: &str = "if else for while return break continue switch case default";
const RUST_KW: &str = "as async await const crate dyn enum extern fn impl in let loop match mod move mut pub ref self Self static struct super trait type unsafe use where yield try macro_rules union";
const AMX_KW: &str = "config always every scene sequence stagger import from as let pub type component fn in match play loop yield stop pause resume hex_color struct enum impl with over ease";
const JSTS_KW: &str = "async await class const debugger delete do enum export extends finally from function implements import in instanceof interface let new of private protected public readonly static super this throw try catch type typeof var yield as declare";
const GO_KW: &str = "chan const defer fallthrough func go goto import interface map package range select struct type var";
const C_JAVA_CS_KW: &str = "abstract async await catch class const constexpr do enum explicit extends final finally friend goto implements import inline interface namespace new noexcept operator override package private protected public readonly record sealed sizeof static struct super template this throw throws try typedef typename union using var virtual volatile where yield";
const SWIFT_KT_KW: &str = "actor as async await catch class companion data defer do enum extension fileprivate final fun func guard import in init inner interface internal is let mutating object open override private protocol public sealed self Self static struct super suspend this throw throws try typealias val var when where";
const SHADER_KW: &str = "alias const discard do enable fn in inout layout let out override precision ptr struct uniform var workgroup private storage read write read_write";
const RUST_AMX_PRIM: &str = "bool char str u8 u16 u32 u64 u128 usize i8 i16 i32 i64 i128 isize f16 f32 f64 vec2 vec3 vec4 mat2x2 mat3x3 mat4x4 array sampler";
const JSTS_PRIM: &str = "any boolean never number object string symbol unknown void";
const OTHER_PRIM: &str = "bool boolean byte char double float float32 float64 int int8 int16 int32 int64 long short string uint uint8 uint16 uint32 uint64 rune void vec2 vec3 vec4 mat2 mat3 mat4 ivec2 ivec3 ivec4 uvec2 uvec3 uvec4 sampler2D";

fn brace_ident_role(ident: &str, lang: BraceLang, is_call: bool) -> HighlightRole {
    let kw_table = match lang {
        BraceLang::Rust => RUST_KW,
        BraceLang::Amx => AMX_KW,
        BraceLang::JsTs => JSTS_KW,
        BraceLang::Go => GO_KW,
        BraceLang::CFamily | BraceLang::Java | BraceLang::CSharp => C_JAVA_CS_KW,
        BraceLang::Swift | BraceLang::Kotlin => SWIFT_KT_KW,
        BraceLang::Wgsl | BraceLang::Glsl => SHADER_KW,
    };
    let prim_table = match lang {
        BraceLang::Rust | BraceLang::Amx | BraceLang::Wgsl => RUST_AMX_PRIM,
        BraceLang::JsTs => JSTS_PRIM,
        _ => OTHER_PRIM,
    };
    if has_word(COMMON_BRACE_KW, ident) || has_word(kw_table, ident) || has_word(prim_table, ident)
    {
        HighlightRole::Keyword
    } else if matches!(
        ident,
        "true" | "false" | "null" | "nil" | "undefined" | "None" | "NaN" | "Infinity"
    ) {
        HighlightRole::Number
    } else if is_call {
        HighlightRole::Function
    } else if is_pascal_type(ident) {
        HighlightRole::Interpolation
    } else {
        HighlightRole::Base
    }
}

// ── Hash-comment family ──────────────────────────────────────────────────────

fn lex_hash_token(
    line: &str,
    i: usize,
    lang: HashLang,
    state: &mut LexerState,
    out: &mut LineBuilder,
) -> usize {
    let bytes = line.as_bytes();
    if bytes[i] == b'#' && is_hash_comment(bytes, i, lang) {
        return out.emit(line, i, line.len(), HighlightRole::Comment);
    }
    if lang == HashLang::Python
        && let Some((open_end, quote, triple, allow_escapes, interp)) = try_python_string(bytes, i)
    {
        out.push(&line[i..open_end], HighlightRole::String);
        if triple {
            let (ni, ns) =
                scan_triple_string_body(line, open_end, quote, allow_escapes, interp, out);
            *state = ns;
            return ni;
        }
        let mode = if interp {
            InterpMode::PythonFormat
        } else {
            InterpMode::None
        };
        let spec = QuoteSpec::new(quote, allow_escapes, mode, false);
        return scan_quoted_string(line, open_end, 0, spec, HighlightRole::String, out).0;
    }
    if lang == HashLang::Toml
        && (bytes[i..].starts_with(b"\"\"\"") || bytes[i..].starts_with(b"'''"))
    {
        let quote = bytes[i];
        out.push(&line[i..i + 3], HighlightRole::String);
        let (ni, ns) = scan_triple_string_body(line, i + 3, quote, quote == b'"', false, out);
        *state = ns;
        return ni;
    }
    if matches!(bytes[i], b'"' | b'\'') {
        let quote = bytes[i];
        let spec = QuoteSpec::new(
            quote,
            !(quote == b'\'' && matches!(lang, HashLang::Shell | HashLang::Toml)),
            match (lang, quote) {
                (HashLang::Shell, b'"') => InterpMode::ShellDouble,
                (HashLang::Ruby, b'"') => InterpMode::RubyHashBrace,
                _ => InterpMode::None,
            },
            false,
        );
        return scan_quoted_string(line, i, 1, spec, HighlightRole::String, out).0;
    }
    if lang == HashLang::Toml
        && bytes[i] == b'['
        && line[..i].trim().is_empty()
        && let Some(close) = line[i..].rfind(']')
    {
        return out.emit(line, i, i + close + 1, HighlightRole::Annotation);
    }
    if bytes[i] == b'@' && bytes.get(i + 1).copied().is_some_and(is_ident_start) {
        return out.emit(line, i, scan_ident(line, i + 1), HighlightRole::Annotation);
    }
    if lang == HashLang::Shell && bytes[i] == b'$' {
        if bytes.get(i + 1) == Some(&b'{')
            && let Some(c) = find_balanced_delimiter(line, i + 1, b'{', b'}')
        {
            return out.emit(line, i, c + 1, HighlightRole::Interpolation);
        }
        if let Some(end) = scan_shell_dollar(line, i) {
            return out.emit(line, i, end, HighlightRole::Interpolation);
        }
    }
    if bytes[i].is_ascii_digit() || can_start_dot_number(bytes, i) {
        return out.emit(
            line,
            i,
            scan_number(line, i, lang == HashLang::Python, false),
            HighlightRole::Number,
        );
    }
    if is_ident_start(bytes[i]) {
        let end = scan_ident(line, i);
        let is_call = is_call_ahead(bytes, end, false);
        let is_key = match lang {
            HashLang::Toml => bytes.get(skip_hspace(bytes, end)) == Some(&b'='),
            HashLang::Yaml => {
                bytes.get(end) == Some(&b':')
                    && bytes.get(end + 1).is_none_or(u8::is_ascii_whitespace)
            },
            _ => false,
        };
        return out.emit(line, i, end, hash_ident_role(&line[i..end], lang, is_call, is_key));
    }
    out.emit(line, i, next_char_end(line, i), HighlightRole::Base)
}

fn is_hash_comment(bytes: &[u8], i: usize, lang: HashLang) -> bool {
    match lang {
        HashLang::Shell | HashLang::Yaml => {
            i == 0
                || bytes[i - 1].is_ascii_whitespace()
                || (lang == HashLang::Shell
                    && matches!(bytes[i - 1], b';' | b'(' | b'{' | b'&' | b'|'))
        },
        _ => true,
    }
}

fn try_python_string(bytes: &[u8], i: usize) -> Option<(usize, u8, bool, bool, bool)> {
    let (mut k, mut is_raw, mut is_f) = (i, false, false);
    while k < bytes.len() && k < i + 2 {
        match bytes[k].to_ascii_lowercase() {
            b'r' => is_raw = true,
            b'f' => is_f = true,
            b'b' | b'u' => {},
            _ => break,
        }
        k += 1;
    }
    let quote = *bytes.get(k)?;
    if !matches!(quote, b'"' | b'\'') {
        return None;
    }
    let triple = bytes.get(k + 1) == Some(&quote) && bytes.get(k + 2) == Some(&quote);
    Some((k + if triple { 3 } else { 1 }, quote, triple, !is_raw, is_f))
}

const PY_KW: &str = "and as assert async await break class continue def del elif else except finally for from global if import in is lambda nonlocal not or pass raise return try while with yield match case type self cls";
const SH_KW: &str = "if then else elif fi case esac for select while until do done in function time local export readonly declare unset return exit break continue source eval exec";
const RB_KW: &str = "alias and begin break case class def do else elsif end ensure for if in module next not or redo rescue retry return self super then undef unless until when while yield require require_relative include extend";

fn hash_ident_role(ident: &str, lang: HashLang, is_call: bool, is_key: bool) -> HighlightRole {
    let is_const = match lang {
        HashLang::Python => matches!(ident, "True" | "False" | "None"),
        HashLang::Ruby => matches!(ident, "true" | "false" | "nil"),
        HashLang::Toml | HashLang::Shell => matches!(ident, "true" | "false"),
        HashLang::Yaml => {
            matches!(ident, "true" | "false" | "null" | "True" | "False" | "Null")
        },
    };
    if is_const && !is_key {
        return HighlightRole::Number;
    }
    let kw_table = match lang {
        HashLang::Python => PY_KW,
        HashLang::Shell => SH_KW,
        HashLang::Ruby => RB_KW,
        HashLang::Toml | HashLang::Yaml => "",
    };
    if !kw_table.is_empty() && has_word(kw_table, ident) {
        HighlightRole::Keyword
    } else if is_key || is_call {
        HighlightRole::Function
    } else if lang == HashLang::Python && is_pascal_type(ident) {
        HighlightRole::Interpolation
    } else {
        HighlightRole::Base
    }
}

// ── Data / Web / Query ───────────────────────────────────────────────────────

fn lex_json_token(line: &str, i: usize, out: &mut LineBuilder) -> usize {
    let bytes = line.as_bytes();
    if bytes[i] == b'"' {
        let mut p = i + 1;
        while p < bytes.len() && bytes[p] != b'"' {
            p = next_char_end(line, p + usize::from(bytes[p] == b'\\'));
        }
        let after = if p < bytes.len() {
            skip_hspace(bytes, p + 1)
        } else {
            bytes.len()
        };
        let role = if bytes.get(after) == Some(&b':') {
            HighlightRole::Function
        } else {
            HighlightRole::String
        };
        scan_quoted_string(line, i, 1, QuoteSpec::simple(b'"', true), role, out).0
    } else if bytes[i].is_ascii_digit()
        || (bytes[i] == b'-' && bytes.get(i + 1).is_some_and(u8::is_ascii_digit))
    {
        out.emit(
            line,
            i,
            scan_number(line, i + usize::from(bytes[i] == b'-'), false, false),
            HighlightRole::Number,
        )
    } else if bytes[i].is_ascii_alphabetic() {
        let end = scan_ident(line, i);
        let role = if matches!(&line[i..end], "true" | "false" | "null") {
            HighlightRole::Keyword
        } else {
            HighlightRole::Base
        };
        out.emit(line, i, end, role)
    } else {
        out.emit(line, i, next_char_end(line, i), HighlightRole::Base)
    }
}

fn lex_markup_token(line: &str, i: usize, state: &mut LexerState, out: &mut LineBuilder) -> usize {
    let bytes = line.as_bytes();
    if bytes[i..].starts_with(b"<!--") {
        out.push("<!--", HighlightRole::Comment);
        let (ni, ns) = super::lexer::scan_html_comment(line, i + 4, out);
        *state = ns;
        ni
    } else if bytes[i..].starts_with(b"<!") || bytes[i..].starts_with(b"<?") {
        let end = line[i..].find('>').map_or(line.len(), |off| i + off + 1);
        out.emit(line, i, end, HighlightRole::Annotation)
    } else if bytes[i] == b'<' && bytes.get(i + 1).is_some_and(|b| is_ident_start(*b) || *b == b'/')
    {
        scan_html_tag(line, i, out)
    } else if bytes[i] == b'&'
        && let Some(semi) = line[i..].find(';')
        && (2..12).contains(&semi)
    {
        out.emit(line, i, i + semi + 1, HighlightRole::Escape)
    } else {
        out.emit(line, i, next_char_end(line, i), HighlightRole::Base)
    }
}

fn scan_html_tag(line: &str, start: usize, out: &mut LineBuilder) -> usize {
    let bytes = line.as_bytes();
    let mut i = out.emit(
        line,
        start,
        start + 1 + usize::from(bytes.get(start + 1) == Some(&b'/')),
        HighlightRole::Base,
    );
    if bytes.get(i).copied().is_some_and(is_ident_start) {
        i = out.emit(line, i, scan_dashed_ident(bytes, i + 1, true), HighlightRole::Keyword);
    }
    while i < bytes.len() {
        if bytes[i] == b'>' {
            return out.emit(line, i, i + 1, HighlightRole::Base);
        }
        i = if matches!(bytes[i], b'"' | b'\'') {
            scan_quoted_string(
                line,
                i,
                1,
                QuoteSpec::simple(bytes[i], false),
                HighlightRole::String,
                out,
            )
            .0
        } else if is_ident_start(bytes[i]) {
            out.emit(line, i, scan_dashed_ident(bytes, i + 1, true), HighlightRole::Function)
        } else {
            out.emit(line, i, next_char_end(line, i), HighlightRole::Base)
        };
    }
    line.len()
}

const CSS_KW: &str =
    "important from to none auto inherit initial solid flex grid block inline relative absolute";

fn lex_css_token(line: &str, i: usize, state: &mut LexerState, out: &mut LineBuilder) -> usize {
    let bytes = line.as_bytes();
    if bytes[i..].starts_with(b"/*") {
        start_block_comment(line, i, false, state, out)
    } else if matches!(bytes[i], b'"' | b'\'') {
        scan_quoted_string(
            line,
            i,
            1,
            QuoteSpec::simple(bytes[i], true),
            HighlightRole::String,
            out,
        )
        .0
    } else if bytes[i] == b'@'
        && bytes.get(i + 1).is_some_and(|b| b.is_ascii_alphabetic() || *b == b'-')
    {
        out.emit(line, i, scan_dashed_ident(bytes, i + 2, false), HighlightRole::Annotation)
    } else if bytes[i] == b'#'
        && bytes
            .get(i + 1)
            .is_some_and(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
    {
        let end = scan_dashed_ident(bytes, i + 1, false);
        let is_hex = matches!(end - i - 1, 3 | 4 | 6 | 8)
            && bytes[i + 1..end].iter().all(u8::is_ascii_hexdigit);
        let role = if is_hex {
            HighlightRole::Number
        } else {
            HighlightRole::Interpolation
        };
        out.emit(line, i, end, role)
    } else if bytes[i].is_ascii_digit() || can_start_dot_number(bytes, i) {
        out.emit(line, i, scan_number(line, i, true, true), HighlightRole::Number)
    } else if bytes[i] == b'.'
        && bytes
            .get(i + 1)
            .is_some_and(|b| b.is_ascii_alphabetic() || matches!(b, b'-' | b'_'))
    {
        out.emit(line, i, scan_dashed_ident(bytes, i + 2, false), HighlightRole::Function)
    } else if is_ident_start(bytes[i]) {
        let end = scan_dashed_ident(bytes, i + 1, false);
        let role = if is_call_ahead(bytes, end, false) {
            HighlightRole::Function
        } else if bytes.get(end) == Some(&b':') || has_word(CSS_KW, &line[i..end]) {
            HighlightRole::Keyword
        } else {
            HighlightRole::Base
        };
        out.emit(line, i, end, role)
    } else {
        out.emit(line, i, next_char_end(line, i), HighlightRole::Base)
    }
}

fn lex_sql_token(line: &str, i: usize, state: &mut LexerState, out: &mut LineBuilder) -> usize {
    let bytes = line.as_bytes();
    if bytes[i..].starts_with(b"--") {
        out.emit(line, i, line.len(), HighlightRole::Comment)
    } else if bytes[i..].starts_with(b"/*") {
        start_block_comment(line, i, false, state, out)
    } else if bytes[i] == b'\'' {
        out.push("'", HighlightRole::String);
        scan_sql_string(line, i + 1, out)
    } else if matches!(bytes[i], b'"' | b'`') {
        scan_quoted_string(
            line,
            i,
            1,
            QuoteSpec::simple(bytes[i], false),
            HighlightRole::Interpolation,
            out,
        )
        .0
    } else if bytes[i].is_ascii_digit() || can_start_dot_number(bytes, i) {
        out.emit(line, i, scan_number(line, i, false, false), HighlightRole::Number)
    } else if is_ident_start(bytes[i]) {
        let end = scan_ident(line, i);
        let ident = &line[i..end];
        let mut buf = [0u8; 24];
        let role = match upper_ascii(ident, &mut buf) {
            Some("TRUE" | "FALSE" | "NULL") => HighlightRole::Number,
            Some(u) if has_word(SQL_KW, u) => HighlightRole::Keyword,
            _ if is_call_ahead(bytes, end, false) => HighlightRole::Function,
            _ => HighlightRole::Base,
        };
        out.emit(line, i, end, role)
    } else {
        out.emit(line, i, next_char_end(line, i), HighlightRole::Base)
    }
}

fn scan_sql_string(line: &str, start: usize, out: &mut LineBuilder) -> usize {
    let bytes = line.as_bytes();
    let (mut i, mut seg) = (start, start);
    while i < bytes.len() {
        if bytes[i] == b'\'' {
            if bytes.get(i + 1) == Some(&b'\'') {
                out.push(&line[seg..i], HighlightRole::String);
                seg = out.emit(line, i, i + 2, HighlightRole::Escape);
                i = seg;
                continue;
            }
            return out.emit(line, seg, i + 1, HighlightRole::String);
        }
        i = next_char_end(line, i);
    }
    out.emit(line, seg, line.len(), HighlightRole::String)
}

const SQL_KW: &str = "SELECT FROM WHERE AND OR NOT IN IS AS ON JOIN INNER LEFT RIGHT FULL OUTER CROSS GROUP BY HAVING ORDER ASC DESC LIMIT OFFSET INSERT INTO VALUES UPDATE SET DELETE CREATE ALTER DROP TABLE INDEX VIEW DATABASE SCHEMA IF EXISTS PRIMARY KEY FOREIGN REFERENCES UNIQUE CHECK DEFAULT CONSTRAINT UNION ALL DISTINCT CASE WHEN THEN ELSE END CAST LIKE ILIKE BETWEEN BEGIN COMMIT ROLLBACK TRANSACTION WITH RECURSIVE RETURNING INT INTEGER BIGINT SMALLINT FLOAT DOUBLE NUMERIC DECIMAL BOOLEAN BOOL TEXT VARCHAR CHAR DATE TIMESTAMP JSON JSONB UUID";

fn upper_ascii<'a>(ident: &str, buf: &'a mut [u8]) -> Option<&'a str> {
    if ident.len() > buf.len() || !ident.is_ascii() {
        return None;
    }
    for (dst, src) in buf[..ident.len()].iter_mut().zip(ident.as_bytes()) {
        *dst = src.to_ascii_uppercase();
    }
    std::str::from_utf8(&buf[..ident.len()]).ok()
}
