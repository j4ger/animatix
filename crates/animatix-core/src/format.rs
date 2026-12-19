//! Single-source-of-truth format specifier parser and zero-allocation number formatter.
//!
//! Shared across `animatix-syntax` (string interpolation splitting),
//! `animatix` build-time validation & evaluation, HIR lowering, and the
//! frame-time register VM so every layer agrees bit-for-bit.
//!
//! Supported mini-language (after `:` inside `{...}`):
//!
//! ```text
//! [[fill]align][sign][0][width][,][.precision][type]
//! ```
//!
//! - `align`: `<` (left), `>` (right), `^` (center), with optional ASCII `fill`
//! - `sign`: `+` (always show sign), `-` (negative only, default), ` ` (leading space for non-negative)
//! - `0`: zero-pad between sign and digits
//! - `width`: minimum field width (max 64)
//! - `,`: thousands grouping separator
//! - `.precision`: fractional digits (max 16)
//! - `type`: `f` (fixed), `d` (rounded integer), `%` (percentage ×100 + `%`),
//!   `e`/`E` (scientific), `x`/`X` (hexadecimal)
//!
//! Rust-style suffixless shorthands are accepted seamlessly:
//! - `{:.2}` is equivalent to `{:.2f}`
//! - `{:02}` is equivalent to `{:02d}`
//! - `{:,}` formats with default precision and thousands grouping

use std::fmt::{self, Write as _};

/// Maximum allowed field width in a format specifier.
pub const MAX_FORMAT_WIDTH: u8 = 64;

/// Maximum allowed fractional precision in a format specifier.
pub const MAX_FORMAT_PRECISION: u8 = 16;

/// Sign display policy for numeric formatting.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum FormatSign {
    /// Emit `-` only for negative numbers (default).
    #[default]
    MinusOnly,
    /// Emit `+` for non-negative numbers and `-` for negative numbers.
    Plus,
    /// Emit a leading space for non-negative numbers and `-` for negative numbers.
    Space,
}

/// Alignment within a minimum field width.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum FormatAlign {
    /// Default alignment (right for numbers, left for strings).
    #[default]
    Default,
    /// Left-align (`<`).
    Left,
    /// Right-align (`>`).
    Right,
    /// Center-align (`^`).
    Center,
}

/// Numeric presentation kind.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum FormatKind {
    /// Default presentation (`{}`): whole numbers omit `.0`, decimals use shortest repr.
    #[default]
    Default,
    /// Fixed-point decimal (`f`, or implied by `.precision` with no type).
    Fixed,
    /// Rounded integer (`d`, or implied by `0width` with no `.precision`/type).
    Int,
    /// Percentage (`%`): multiplies by 100, formats fixed-point, appends `%`.
    Percent,
    /// Lowercase scientific notation (`e`).
    ExpLower,
    /// Uppercase scientific notation (`E`).
    ExpUpper,
    /// Lowercase hexadecimal integer (`x`).
    HexLower,
    /// Uppercase hexadecimal integer (`X`).
    HexUpper,
}

/// Compact, compile-time-parsed format specifier for a single placeholder slot.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct FormatArgSpec {
    /// Minimum field width (`0` means no minimum width).
    pub width: u8,
    /// Optional fractional precision (`None` means type default).
    pub precision: Option<u8>,
    /// Sign display rule.
    pub sign: FormatSign,
    /// Alignment rule.
    pub align: FormatAlign,
    /// Optional ASCII fill byte (`0` means default space).
    pub fill: u8,
    /// Whether `0` zero-padding was requested.
    pub zero_pad: bool,
    /// Whether `,` thousands grouping was requested.
    pub grouping: bool,
    /// Numeric presentation kind.
    pub kind: FormatKind,
}

impl FormatArgSpec {
    /// Parse the specifier slice that appears *after* `:` (e.g. `".2f"`, `"02d"`, `"+.1f"`).
    ///
    /// Returns `Err` for empty strings or any invalid/unsupported syntax.
    pub fn parse(spec: &str) -> Result<Self, &'static str> {
        if spec.is_empty() {
            return Err("empty format specifier");
        }
        let bytes = spec.as_bytes();
        let mut i = 0usize;
        let mut out = Self::default();

        // 1. Optional [[fill]align]
        if i + 1 < bytes.len() && bytes[i].is_ascii() && matches!(bytes[i + 1], b'<' | b'>' | b'^')
        {
            out.fill = bytes[i];
            out.align = parse_align(bytes[i + 1]);
            i += 2;
        } else if i < bytes.len() && matches!(bytes[i], b'<' | b'>' | b'^') {
            out.align = parse_align(bytes[i]);
            i += 1;
        }

        // 2. Optional sign
        if i < bytes.len() {
            match bytes[i] {
                b'+' => {
                    out.sign = FormatSign::Plus;
                    i += 1;
                },
                b'-' => {
                    out.sign = FormatSign::MinusOnly;
                    i += 1;
                },
                b' ' => {
                    out.sign = FormatSign::Space;
                    i += 1;
                },
                _ => {},
            }
        }

        // 3. Optional zero-pad flag
        if i < bytes.len() && bytes[i] == b'0' {
            out.zero_pad = true;
            i += 1;
        }

        // 4. Optional width
        let width_start = i;
        while i < bytes.len() && bytes[i].is_ascii_digit() {
            i += 1;
        }
        if i > width_start {
            let w: usize = spec[width_start..i].parse().map_err(|_| "format width out of range")?;
            if w > usize::from(MAX_FORMAT_WIDTH) {
                return Err("format width exceeds maximum (64)");
            }
            out.width = w as u8;
        }

        // 5. Optional grouping ','
        if i < bytes.len() && bytes[i] == b',' {
            out.grouping = true;
            i += 1;
        }

        // 6. Optional '.precision'
        if i < bytes.len() && bytes[i] == b'.' {
            i += 1;
            let prec_start = i;
            while i < bytes.len() && bytes[i].is_ascii_digit() {
                i += 1;
            }
            if i == prec_start {
                return Err("expected digits after '.' in format specifier");
            }
            let p: usize =
                spec[prec_start..i].parse().map_err(|_| "format precision out of range")?;
            if p > usize::from(MAX_FORMAT_PRECISION) {
                return Err("format precision exceeds maximum (16)");
            }
            out.precision = Some(p as u8);
        }

        // 7. Optional type
        if i == bytes.len() {
            out.kind = if out.precision.is_some() {
                FormatKind::Fixed
            } else if out.zero_pad && out.width > 0 {
                FormatKind::Int
            } else {
                FormatKind::Default
            };
        } else if i + 1 == bytes.len() {
            out.kind = match bytes[i] {
                b'f' => FormatKind::Fixed,
                b'd' => FormatKind::Int,
                b'%' => FormatKind::Percent,
                b'e' => FormatKind::ExpLower,
                b'E' => FormatKind::ExpUpper,
                b'x' => FormatKind::HexLower,
                b'X' => FormatKind::HexUpper,
                _ => return Err("unknown format type"),
            };
        } else {
            return Err("unexpected trailing characters in format specifier");
        }

        // Reject degenerate or incompatible combinations.
        if out.zero_pad
            && out.width == 0
            && !out.grouping
            && out.precision.is_none()
            && out.kind == FormatKind::Default
        {
            return Err("zero-padding requires a width");
        }
        if out.precision.is_some()
            && matches!(out.kind, FormatKind::Int | FormatKind::HexLower | FormatKind::HexUpper)
        {
            return Err("precision is not allowed with integer or hexadecimal format types");
        }
        if out.grouping && matches!(out.kind, FormatKind::HexLower | FormatKind::HexUpper) {
            return Err("thousands grouping is not allowed with hexadecimal format types");
        }

        Ok(out)
    }

    /// Parse the inner text of a `{...}` placeholder inside a `format()` template.
    ///
    /// `""` parses to [`FormatArgSpec::default()`]; `":spec"` delegates to [`Self::parse`].
    pub fn parse_placeholder(inner: &str) -> Result<Self, &'static str> {
        if inner.is_empty() {
            return Ok(Self::default());
        }
        let Some(rest) = inner.strip_prefix(':') else {
            return Err("format specifier must start with ':'");
        };
        Self::parse(rest)
    }
}

fn parse_align(byte: u8) -> FormatAlign {
    match byte {
        b'<' => FormatAlign::Left,
        b'>' => FormatAlign::Right,
        b'^' => FormatAlign::Center,
        _ => FormatAlign::Default,
    }
}

/// Collect all unsupported `{...}` specifier texts in a `format()` template, in source order.
pub fn unsupported_specifiers(template: &str) -> Vec<String> {
    let mut issues = Vec::new();
    let mut byte_pos = 0;
    let bytes = template.as_bytes();
    while let Some(offset) = template[byte_pos..].find(['{', '}']) {
        let brace = byte_pos + offset;
        if bytes[brace] == b'{' {
            if bytes.get(brace + 1) == Some(&b'{') {
                byte_pos = brace + 2;
                continue;
            }
            let Some(close_off) = template[brace..].find('}') else {
                break;
            };
            let close = brace + close_off;
            let inner = &template[brace + 1..close];
            if FormatArgSpec::parse_placeholder(inner).is_err() {
                issues.push(inner.to_string());
            }
            byte_pos = close + 1;
        } else if bytes.get(brace + 1) == Some(&b'}') {
            byte_pos = brace + 2;
        } else {
            byte_pos = brace + 1;
        }
    }
    issues
}

/// Fixed-capacity stack buffer implementing [`fmt::Write`] for zero-allocation formatting.
struct StackBuf<const N: usize> {
    buf: [u8; N],
    len: usize,
}

impl<const N: usize> StackBuf<N> {
    fn new() -> Self {
        Self {
            buf: [0u8; N],
            len: 0,
        }
    }

    fn as_str(&self) -> &str {
        // Safety: all bytes come from UTF-8 `&str` or ASCII digits/punctuation.
        std::str::from_utf8(&self.buf[..self.len]).unwrap_or("")
    }

    fn push_byte(&mut self, b: u8) {
        if self.len < N {
            self.buf[self.len] = b;
            self.len += 1;
        }
    }
}

impl<const N: usize> fmt::Write for StackBuf<N> {
    fn write_str(&mut self, s: &str) -> fmt::Result {
        let bytes = s.as_bytes();
        let avail = N.saturating_sub(self.len);
        let take = bytes.len().min(avail);
        self.buf[self.len..self.len + take].copy_from_slice(&bytes[..take]);
        self.len += take;
        Ok(())
    }
}

/// Format an `f64` directly into `out` according to `spec` with zero intermediate heap allocations.
pub fn write_formatted_num(out: &mut String, n: f64, spec: FormatArgSpec) {
    // Fast path for plain `{}`.
    if spec == FormatArgSpec::default() {
        let v = if n == 0.0 { 0.0 } else { n };
        if v.is_finite() && v.fract() == 0.0 && v >= (i64::MIN as f64) && v <= (i64::MAX as f64) {
            let _ = write!(out, "{}", v as i64);
        } else {
            let _ = write!(out, "{v}");
        }
        return;
    }

    // Handle NaN / ±inf cleanly.
    if !n.is_finite() {
        let mut body = StackBuf::<16>::new();
        let sign = if n.is_nan() {
            let _ = body.write_str("NaN");
            None
        } else {
            let _ = body.write_str("inf");
            sign_char(n.is_sign_negative(), spec.sign)
        };
        write_padded(out, sign, body.as_str(), spec, false);
        return;
    }

    let scaled = if spec.kind == FormatKind::Percent {
        n * 100.0
    } else {
        n
    };
    let mut neg = scaled.is_sign_negative();
    let abs = scaled.abs();

    let mut mag = StackBuf::<96>::new();
    match spec.kind {
        FormatKind::Default => {
            if abs.fract() == 0.0 && abs <= (u64::MAX as f64) {
                let _ = write!(mag, "{}", abs as u64);
            } else {
                let _ = write!(mag, "{abs}");
            }
        },
        FormatKind::Fixed | FormatKind::Percent => {
            let p = usize::from(spec.precision.unwrap_or(6));
            let _ = write!(mag, "{:.*}", p, abs);
        },
        FormatKind::Int => {
            let rounded = abs.round().clamp(0.0, u64::MAX as f64) as u64;
            let _ = write!(mag, "{rounded}");
        },
        FormatKind::ExpLower => {
            let p = usize::from(spec.precision.unwrap_or(6));
            let _ = write!(mag, "{:.*e}", p, abs);
        },
        FormatKind::ExpUpper => {
            let p = usize::from(spec.precision.unwrap_or(6));
            let _ = write!(mag, "{:.*E}", p, abs);
        },
        FormatKind::HexLower => {
            let rounded = abs.round().clamp(0.0, u64::MAX as f64) as u64;
            let _ = write!(mag, "{rounded:x}");
        },
        FormatKind::HexUpper => {
            let rounded = abs.round().clamp(0.0, u64::MAX as f64) as u64;
            let _ = write!(mag, "{rounded:X}");
        },
    }

    // Normalize negative zero after rounding (e.g. -0.001 with `:.1f` -> "0.0").
    if neg && is_formatted_zero(mag.as_str()) {
        neg = false;
    }

    let mut body = StackBuf::<128>::new();
    if spec.grouping {
        write_with_grouping(&mut body, mag.as_str());
    } else {
        let _ = body.write_str(mag.as_str());
    }
    if spec.kind == FormatKind::Percent {
        body.push_byte(b'%');
    }

    let sign = sign_char(neg, spec.sign);
    write_padded(out, sign, body.as_str(), spec, spec.zero_pad);
}

/// Format a string value directly into `out`, honoring width and alignment if specified.
pub fn write_formatted_str(out: &mut String, s: &str, spec: FormatArgSpec) {
    let width = usize::from(spec.width);
    let char_len = s.chars().count();
    if width <= char_len {
        out.push_str(s);
        return;
    }
    let pad = width - char_len;
    let fill = if spec.fill != 0 {
        spec.fill as char
    } else {
        ' '
    };
    match spec.align {
        FormatAlign::Right => {
            for _ in 0..pad {
                out.push(fill);
            }
            out.push_str(s);
        },
        FormatAlign::Center => {
            let left = pad / 2;
            let right = pad - left;
            for _ in 0..left {
                out.push(fill);
            }
            out.push_str(s);
            for _ in 0..right {
                out.push(fill);
            }
        },
        FormatAlign::Left | FormatAlign::Default => {
            out.push_str(s);
            for _ in 0..pad {
                out.push(fill);
            }
        },
    }
}

fn sign_char(neg: bool, policy: FormatSign) -> Option<char> {
    if neg {
        Some('-')
    } else {
        match policy {
            FormatSign::MinusOnly => None,
            FormatSign::Plus => Some('+'),
            FormatSign::Space => Some(' '),
        }
    }
}

fn is_formatted_zero(mag: &str) -> bool {
    let mantissa = mag.split(['e', 'E']).next().unwrap_or(mag);
    mantissa.bytes().all(|b| b == b'0' || b == b'.')
}

fn write_with_grouping<const N: usize>(dst: &mut StackBuf<N>, mag: &str) {
    let int_end = mag.find(['.', 'e', 'E']).unwrap_or(mag.len());
    let int_part = &mag.as_bytes()[..int_end];
    let rest = &mag[int_end..];
    let len = int_part.len();
    for (idx, &b) in int_part.iter().enumerate() {
        if idx > 0 && (len - idx).is_multiple_of(3) {
            dst.push_byte(b',');
        }
        dst.push_byte(b);
    }
    let _ = dst.write_str(rest);
}

fn write_padded(
    out: &mut String,
    sign: Option<char>,
    body: &str,
    spec: FormatArgSpec,
    allow_zero_pad: bool,
) {
    let sign_len = usize::from(sign.is_some());
    let total_len = sign_len + body.len();
    let width = usize::from(spec.width);
    if width <= total_len {
        if let Some(s) = sign {
            out.push(s);
        }
        out.push_str(body);
        return;
    }

    let pad = width - total_len;
    if allow_zero_pad && spec.align == FormatAlign::Default {
        if let Some(s) = sign {
            out.push(s);
        }
        for _ in 0..pad {
            out.push('0');
        }
        out.push_str(body);
        return;
    }

    let fill = if spec.fill != 0 {
        spec.fill as char
    } else {
        ' '
    };
    match spec.align {
        FormatAlign::Left => {
            if let Some(s) = sign {
                out.push(s);
            }
            out.push_str(body);
            for _ in 0..pad {
                out.push(fill);
            }
        },
        FormatAlign::Center => {
            let left = pad / 2;
            let right = pad - left;
            for _ in 0..left {
                out.push(fill);
            }
            if let Some(s) = sign {
                out.push(s);
            }
            out.push_str(body);
            for _ in 0..right {
                out.push(fill);
            }
        },
        FormatAlign::Right | FormatAlign::Default => {
            for _ in 0..pad {
                out.push(fill);
            }
            if let Some(s) = sign {
                out.push(s);
            }
            out.push_str(body);
        },
    }
}

#[cfg(test)]
#[allow(clippy::approx_constant)]
mod tests {
    use super::*;

    fn fmt(n: f64, spec: &str) -> String {
        let parsed = if spec.is_empty() {
            FormatArgSpec::default()
        } else {
            FormatArgSpec::parse(spec).unwrap_or_else(|e| panic!("failed to parse `{spec}`: {e}"))
        };
        let mut out = String::new();
        write_formatted_num(&mut out, n, parsed);
        out
    }

    #[test]
    fn parses_and_formats_fixed_and_default() {
        assert_eq!(fmt(42.0, ""), "42");
        assert_eq!(fmt(-0.0, ""), "0");
        assert_eq!(fmt(3.14159, ".2f"), "3.14");
        assert_eq!(fmt(3.14159, ".2"), "3.14");
        assert_eq!(fmt(2.6, ".0"), "3");
        assert_eq!(fmt(-0.001, ".1f"), "0.0");
        assert_eq!(fmt(-0.001, "+.1f"), "+0.0");
    }

    #[test]
    fn formats_zero_pad_and_int_rounding() {
        assert_eq!(fmt(5.0, "02d"), "05");
        assert_eq!(fmt(5.0, "02"), "05");
        assert_eq!(fmt(28.999999999999996, "d"), "29");
        assert_eq!(fmt(-5.0, "04d"), "-005");
        assert_eq!(fmt(5.0, "+04d"), "+005");
        assert_eq!(fmt(3.5, "+06.1f"), "+003.5");
    }

    #[test]
    fn formats_signs_percent_grouping_exp_and_hex() {
        assert_eq!(fmt(1.25, "+.2f"), "+1.25");
        assert_eq!(fmt(-0.5, "+.2f"), "-0.50");
        assert_eq!(fmt(1.25, " .2f"), " 1.25");
        assert_eq!(fmt(0.75, ".0%"), "75%");
        assert_eq!(fmt(0.125, ".1%"), "12.5%");
        assert_eq!(fmt(1234567.89, ",.2f"), "1,234,567.89");
        assert_eq!(fmt(1234567.0, ",d"), "1,234,567");
        assert_eq!(fmt(1000.0, ","), "1,000");
        assert_eq!(fmt(0.0001, ".1e"), "1.0e-4");
        assert_eq!(fmt(1234.0, ".2E"), "1.23E3");
        assert_eq!(fmt(255.0, "02X"), "FF");
        assert_eq!(fmt(10.0, "x"), "a");
    }

    #[test]
    fn formats_alignment_and_strings() {
        assert_eq!(fmt(7.0, ">5d"), "    7");
        assert_eq!(fmt(7.0, "<5d"), "7    ");
        assert_eq!(fmt(7.0, "^5d"), "  7  ");
        assert_eq!(fmt(7.0, "_>5d"), "____7");
        let mut s = String::new();
        write_formatted_str(&mut s, "hi", FormatArgSpec::parse(">5").unwrap());
        assert_eq!(s, "   hi");
    }

    #[test]
    fn rejects_invalid_and_oversized_specifiers() {
        assert!(FormatArgSpec::parse("").is_err());
        assert!(FormatArgSpec::parse("z").is_err());
        assert!(FormatArgSpec::parse("0").is_err());
        assert!(FormatArgSpec::parse(".").is_err());
        assert!(FormatArgSpec::parse(".2d").is_err());
        assert!(FormatArgSpec::parse(",x").is_err());
        assert!(FormatArgSpec::parse("999d").is_err());
        assert!(FormatArgSpec::parse(".99f").is_err());
        assert_eq!(
            unsupported_specifiers("ok {:.2f} {:02d} bad {:q} {{:ignored}}"),
            vec![":q".to_string()]
        );
    }
}
