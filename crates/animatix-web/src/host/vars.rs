//! Build-time overrides for Web, using the CLI's `--set NAME=VALUE` path.
//!
//! Convert JS scalars to expression text; `animatix::timeline::build::defines`
//! parses and seeds the build environment, shadowing file defaults. The
//! conversion is target-independent so native tests need no browser.

/// Finite number as Animatix expression text; reject NaN and infinity.
/// `f64` Display round-trips without exponent notation (`320.0` → `320`,
/// `0.5` → `0.5`).
pub fn number_expr(value: f64) -> Option<String> {
    if !value.is_finite() {
        return None;
    }
    Some(format!("{value}"))
}

/// String literal text, or `None` (the caller logs and skips the value).
///
/// The lexer skips escape pairs without unescaping them, so choose a
/// delimiter the string lacks rather than adding a literal backslash.
/// Refuse controls (a newline terminates the literal), backslashes
/// (a trailing one swallows the delimiter), and strings with both quotes.
pub fn string_expr(value: &str) -> Option<String> {
    let double = value.contains('"');
    let single = value.contains('\'');
    if value.contains('\\') || (double && single) || value.chars().any(char::is_control) {
        return None;
    }
    let quote = if double { '\'' } else { '"' };
    Some(format!("{quote}{value}{quote}"))
}
