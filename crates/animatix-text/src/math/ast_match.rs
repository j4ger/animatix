//! Token-sequence window matching and `@tag{...}` injection for AsciiMath.
//!
//! Uses lightweight span tokenization (`tokenize_math_spans`) rather than raw
//! `str::find` so:
//! - `sub: $$ i $$` inside `sin(x) + i` matches only the standalone token `i`,
//!   never the `i` inside `sin`.
//! - `a+b` matches `a + b` whitespace-invariantly.
//! - Existing `@name{` prefixes are skipped so tagging does not match inside
//!   annotation names.

/// A non-whitespace math token paired with its byte range in the source string.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MathSpanToken<'a> {
    pub text: &'a str,
    pub start: usize,
    pub end: usize,
}

/// Tokenize AsciiMath source into identifier, number, and single-symbol spans,
/// skipping whitespace and `@term{` annotation header prefixes.
pub fn tokenize_math_spans(src: &str) -> Vec<MathSpanToken<'_>> {
    let bytes = src.as_bytes();
    let mut out = Vec::new();
    let mut i = 0;
    while i < bytes.len() {
        let b = bytes[i];
        if b.is_ascii_whitespace() {
            i += 1;
            continue;
        }
        // Skip `@term{` annotation header prefix, keeping its inner content tokens.
        if b == b'@' {
            let mut j = i + 1;
            while j < bytes.len()
                && (bytes[j].is_ascii_alphanumeric() || bytes[j] == b'_' || bytes[j] == b'-')
            {
                j += 1;
            }
            if j > i + 1 && j < bytes.len() && bytes[j] == b'{' {
                i = j + 1;
                continue;
            }
        }
        if b.is_ascii_alphabetic() || b == b'_' {
            let start = i;
            i += 1;
            while i < bytes.len() && bytes[i].is_ascii_alphabetic() {
                i += 1;
            }
            out.push(MathSpanToken {
                text: &src[start..i],
                start,
                end: i,
            });
            continue;
        }
        if b.is_ascii_digit() {
            let start = i;
            i += 1;
            while i < bytes.len() && (bytes[i].is_ascii_digit() || bytes[i] == b'.') {
                i += 1;
            }
            out.push(MathSpanToken {
                text: &src[start..i],
                start,
                end: i,
            });
            continue;
        }
        // Single UTF-8 character operator/punctuation/symbol.
        let ch_len = src[i..].chars().next().map_or(1, char::len_utf8);
        let start = i;
        let end = i + ch_len;
        out.push(MathSpanToken {
            text: &src[start..end],
            start,
            end,
        });
        i = end;
    }
    out
}

/// Find non-overlapping byte ranges in `src` where the token sequence of `sub`
/// matches a contiguous window of tokens in `src`.
pub fn find_sub_match_spans(src: &str, sub: &str) -> Vec<(usize, usize)> {
    let needle = tokenize_math_spans(sub);
    if needle.is_empty() {
        return Vec::new();
    }
    let hay = tokenize_math_spans(src);
    if needle.len() > hay.len() {
        return Vec::new();
    }
    let mut matches = Vec::new();
    let mut i = 0;
    while i + needle.len() <= hay.len() {
        let matched = needle.iter().zip(&hay[i..i + needle.len()]).all(|(n, h)| n.text == h.text);
        if matched {
            let start = hay[i].start;
            let end = hay[i + needle.len() - 1].end;
            matches.push((start, end));
            i += needle.len();
        } else {
            i += 1;
        }
    }
    matches
}

/// Count non-overlapping token-boundary matches of `sub` inside `src`.
pub fn count_sub_matches(src: &str, sub: &str) -> usize {
    find_sub_match_spans(src, sub).len()
}

/// Wrap matching occurrences of `sub` inside `src` with `@{tag}{...}`.
///
/// When `nth` is `Some(k)`, wraps only the 0-based `k`-th match.
/// When `nth` is `None`, wraps all non-overlapping matches.
/// Returns `(rewritten_source, number_of_matches_wrapped)`.
pub fn tag_sub_matches(src: &str, sub: &str, nth: Option<usize>, tag: &str) -> (String, usize) {
    let all = find_sub_match_spans(src, sub);
    if all.is_empty() {
        return (src.to_owned(), 0);
    }
    let selected: Vec<(usize, usize)> = match nth {
        Some(k) => all.get(k).copied().into_iter().collect(),
        None => all,
    };
    if selected.is_empty() {
        return (src.to_owned(), 0);
    }
    let mut out = String::with_capacity(src.len() + selected.len() * (tag.len() + 3));
    let mut cursor = 0;
    for &(start, end) in &selected {
        out.push_str(&src[cursor..start]);
        out.push('@');
        out.push_str(tag);
        out.push('{');
        out.push_str(&src[start..end]);
        out.push('}');
        cursor = end;
    }
    out.push_str(&src[cursor..]);
    (out, selected.len())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn token_boundary_avoids_substring_inside_ident() {
        assert_eq!(count_sub_matches("sin(x) + i", "i"), 1);
        let (tagged, count) = tag_sub_matches("sin(x) + i", "i", None, "sub0");
        assert_eq!(count, 1);
        assert_eq!(tagged, "sin(x) + @sub0{i}");
    }

    #[test]
    fn whitespace_invariant_matching() {
        assert_eq!(count_sub_matches("a + b + c", "a+b"), 1);
        let (tagged, count) = tag_sub_matches("a + b + c", "a+b", None, "t1");
        assert_eq!(count, 1);
        assert_eq!(tagged, "@t1{a + b} + c");
    }

    #[test]
    fn skips_existing_term_prefix() {
        assert_eq!(count_sub_matches("@alpha{x} + alpha", "alpha"), 1);
        let (tagged, count) = tag_sub_matches("@alpha{x} + alpha", "alpha", None, "hl");
        assert_eq!(count, 1);
        assert_eq!(tagged, "@alpha{x} + @hl{alpha}");
    }

    #[test]
    fn nth_selects_single_occurrence() {
        let (tagged, count) = tag_sub_matches("x + x + x", "x", Some(1), "mid");
        assert_eq!(count, 1);
        assert_eq!(tagged, "x + @mid{x} + x");
    }
}
