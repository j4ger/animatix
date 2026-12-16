#![allow(unused_imports, dead_code)]

pub(super) use std::path::{Path, PathBuf};

pub(super) use super::super::*;

/// The fixture almost every query test uses: one `Text` actor on line 2.
pub(super) const TITLE_SOURCE: &str = r#"
# 0s
title: Text {
    content: "Hello",
}
"#;

/// The same actor plus an `always` block that references it.
pub(super) const TITLE_WITH_ALWAYS_SOURCE: &str = r#"
# 0s
title: Text {
    content: "Hello",
}
always {
    title.content = "World"
}
"#;

pub(super) fn messages_for_code(analyzer: &Analyzer, code: &str) -> Vec<String> {
    analyzer
        .diagnostics()
        .into_iter()
        .filter(|d| d.code.as_deref() == Some(code))
        .map(|d| d.message)
        .collect()
}

pub(super) fn count_for_code(analyzer: &Analyzer, code: &str) -> usize {
    messages_for_code(analyzer, code).len()
}

pub(super) fn symbol_named<'a>(symbols: &'a [DocumentSymbol], name: &str) -> &'a DocumentSymbol {
    symbols
        .iter()
        .find(|s| s.name == name)
        .unwrap_or_else(|| panic!("missing document symbol {name}"))
}

pub(super) fn sorted_names<'a>(names: impl IntoIterator<Item = &'a str>) -> Vec<&'a str> {
    let mut names: Vec<&str> = names.into_iter().collect();
    names.sort();
    names
}

/// UTF-16 column of the character at `char_index` in `line`.
pub(super) fn utf16_col(line: &str, char_index: usize) -> usize {
    line.chars().take(char_index).map(char::len_utf16).sum()
}

/// Character index of the first byte of `needle` in `text`.
pub(super) fn char_index_of(text: &str, needle: &str) -> usize {
    let byte = text.find(needle).unwrap_or_else(|| panic!("missing {needle:?}"));
    text[..byte].chars().count()
}
