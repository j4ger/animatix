//! Find / Replace dialog for the source editor.
//!
//! Supports case-sensitive, whole-word and regular-expression search. Literal
//! queries are escaped so a replacement never interprets `$`.

use eparts::{Checkbox, TextField};

use crate::app::GuiShell;
use crate::app::commands::Command;
use crate::app::components::dialog_title_row;
use crate::app::design_tokens::typography::TextRole;
use eparts::Button;
use eparts::widget::dialog;

/// Build the search regex for the current options.
pub(crate) fn build_pattern(
    query: &str,
    case_sensitive: bool,
    whole_word: bool,
    is_regex: bool,
) -> Result<regex::Regex, String> {
    let mut pattern = if is_regex {
        query.to_string()
    } else {
        regex::escape(query)
    };
    if whole_word {
        if is_regex {
            pattern = format!(r"\b(?:{pattern})\b");
        } else {
            let is_word = |c: char| c.is_alphanumeric() || c == '_';
            let left = if query.chars().next().is_some_and(is_word) {
                r"\b"
            } else {
                ""
            };
            let right = if query.chars().next_back().is_some_and(is_word) {
                r"\b"
            } else {
                ""
            };
            pattern = format!("{left}(?:{pattern}){right}");
        }
    }
    if !case_sensitive {
        pattern = format!("(?i){pattern}");
    }
    regex::Regex::new(&pattern).map_err(|err| err.to_string())
}

impl GuiShell {
    pub(crate) fn find_replace_ui(&mut self, ui: &mut egui::Ui) {
        let theme = eparts::theme(ui);
        let sp = crate::app::design_tokens::spatial::spatial(ui);

        let spec =
            dialog::DialogSpec::new("find_replace", [460.0, 220.0]).with_min_size([400.0, 200.0]);

        let open = dialog::modal(ui, &spec, |ui, _dc| -> bool {
            let title = crate::app::i18n::text(ui, "gui-find-replace-title");
            let close = dialog_title_row(ui, &title);
            ui.add_space(sp.base.space_3);
            ui.separator();
            ui.add_space(sp.base.space_3);

            ui.label(
                egui::RichText::new(crate::app::i18n::text(ui, "gui-find-query"))
                    .size(TextRole::BodyS.size())
                    .color(theme.palette.text.secondary),
            );
            let find_resp = TextField::new(&mut self.ui_store.find_query)
                .desired_width(ui.available_width())
                .placeholder(&crate::app::i18n::text(ui, "gui-find-placeholder"))
                .cleanable(true)
                .show(ui);
            // Reset the cursor-relative position whenever the query changes.
            if find_resp.changed {
                self.ui_store.find_last_match = None;
            }

            // Options
            ui.add_space(sp.base.space_2);
            ui.horizontal(|ui| {
                let mut options_changed = false;
                options_changed |= ui
                    .add(
                        Checkbox::new(&mut self.ui_store.find_case_sensitive)
                            .label(&crate::app::i18n::text(ui, "gui-find-match-case")),
                    )
                    .changed();
                options_changed |= ui
                    .add(
                        Checkbox::new(&mut self.ui_store.find_whole_word)
                            .label(&crate::app::i18n::text(ui, "gui-find-match-word")),
                    )
                    .changed();
                options_changed |= ui
                    .add(
                        Checkbox::new(&mut self.ui_store.find_regex)
                            .label(&crate::app::i18n::text(ui, "gui-find-match-regex")),
                    )
                    .changed();
                if options_changed {
                    self.ui_store.find_last_match = None;
                }

                // Live match count / pattern error, right-aligned.
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if self.ui_store.find_query.is_empty() {
                        return;
                    }
                    match build_pattern(
                        &self.ui_store.find_query,
                        self.ui_store.find_case_sensitive,
                        self.ui_store.find_whole_word,
                        self.ui_store.find_regex,
                    ) {
                        Ok(re) => {
                            let text = self.document_store.source.editor.text();
                            let matches: Vec<_> = re.find_iter(text).collect();
                            let count = matches.len();
                            let current = self.ui_store.find_last_match.and_then(|end| {
                                matches.iter().position(|m| m.end() == end).map(|idx| idx + 1)
                            });
                            let label = match current {
                                Some(index) if count > 0 => crate::app::i18n::render(
                                    ui,
                                    "gui-find-match-position",
                                    &[("current", index.to_string()), ("total", count.to_string())],
                                ),
                                _ => crate::app::i18n::render(
                                    ui,
                                    "gui-find-match-count",
                                    &[("count", count.to_string())],
                                ),
                            };
                            ui.label(
                                egui::RichText::new(label).size(TextRole::Caption.size()).color(
                                    if count == 0 {
                                        theme.palette.status.warning
                                    } else {
                                        theme.palette.text.muted
                                    },
                                ),
                            );
                        },
                        Err(err) => {
                            ui.label(
                                egui::RichText::new(crate::app::i18n::render(
                                    ui,
                                    "gui-status-find-invalid",
                                    &[("detail", err.to_string())],
                                ))
                                .size(TextRole::Caption.size())
                                .color(theme.palette.status.error),
                            );
                        },
                    }
                });
            });
            ui.add_space(sp.base.space_2);

            ui.label(
                egui::RichText::new(crate::app::i18n::text(ui, "gui-find-replacement"))
                    .size(TextRole::BodyS.size())
                    .color(theme.palette.text.secondary),
            );
            TextField::new(&mut self.ui_store.replace_query)
                .desired_width(ui.available_width())
                .placeholder(&crate::app::i18n::text(ui, "gui-find-replacement-placeholder"))
                .cleanable(true)
                .show(ui);
            ui.add_space(sp.base.space_3);

            ui.horizontal(|ui| {
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let replace_all = ui.add_sized(
                        [100.0, sp.base.row_m],
                        Button::primary(crate::app::i18n::text(ui, "gui-find-replace-all")),
                    );
                    if replace_all.clicked() {
                        self.perform_find_replace_all();
                    }

                    let replace_one = ui.add_sized(
                        [84.0, sp.base.row_m],
                        Button::secondary(crate::app::i18n::text(ui, "gui-find-replace")),
                    );
                    if replace_one.clicked() {
                        self.perform_find_replace_one();
                    }

                    let find_next = ui.add_sized(
                        [90.0, sp.base.row_m],
                        Button::ghost(crate::app::i18n::text(ui, "gui-find-next")),
                    );
                    if find_next.clicked() {
                        self.find_next_in_editor();
                    }
                });
            });

            close
        });

        if !open {
            self.ui_store.view.find_replace_open = false;
        }
    }

    fn current_find_pattern(&self) -> Result<regex::Regex, String> {
        build_pattern(
            &self.ui_store.find_query,
            self.ui_store.find_case_sensitive,
            self.ui_store.find_whole_word,
            self.ui_store.find_regex,
        )
    }

    fn perform_find_replace_one(&mut self) {
        if self.ui_store.find_query.is_empty() {
            self.preview_store.preview.status =
                crate::app::i18n::StatusText::message("gui-status-find-empty", []);
            return;
        }
        let re = match self.current_find_pattern() {
            Ok(re) => re,
            Err(err) => {
                self.preview_store.preview.status = crate::app::i18n::StatusText::message(
                    "gui-status-find-invalid",
                    [("detail", err.to_string())],
                );
                return;
            },
        };

        let text = self.document_store.source.editor.text().to_string();
        let Some((new_text, next_offset)) = replace_one_match(
            &text,
            &re,
            &self.ui_store.replace_query,
            self.ui_store.find_regex,
            self.ui_store.find_last_match,
        ) else {
            self.ui_store.find_last_match = None;
            self.preview_store.preview.status =
                crate::app::i18n::StatusText::message("gui-status-find-no-matches", []);
            return;
        };

        let ui_before = self.ui_store.snapshot_with_preview(&self.preview_store);
        self.document_store.snapshot(Command::FindReplaceOne, ui_before);
        let ui_after = self.ui_store.snapshot_with_preview(&self.preview_store);
        self.document_store.replace_text_with_ui(new_text, ui_after);
        self.document_store.source.document.raw_statements = None;
        self.document_store.source.document.expanded_statements = None;
        self.preview_store.pending_rebuild_at = Some(
            std::time::Instant::now()
                + std::time::Duration::from_millis(self.ui_store.rebuild_debounce_ms),
        );
        self.ui_store.find_last_match = Some(next_offset);
        let updated = self.document_store.source.editor.text().to_string();
        if let Some(next) = find_next_match(&updated, &re, self.ui_store.find_last_match) {
            self.ui_store.find_last_match = Some(next.end());
            let (line, _col) = self.document_store.source.editor.byte_to_line_col(next.start());
            self.document_store.source.editor.scroll_to_line(line);
        } else {
            self.ui_store.find_last_match = None;
        }
        self.preview_store.preview.status = crate::app::i18n::StatusText::message(
            "gui-status-find-replaced",
            [("count", "1".to_string())],
        );
    }

    fn perform_find_replace_all(&mut self) {
        if self.ui_store.find_query.is_empty() {
            self.preview_store.preview.status =
                crate::app::i18n::StatusText::message("gui-status-find-empty", []);
            return;
        }
        let re = match self.current_find_pattern() {
            Ok(re) => re,
            Err(err) => {
                self.preview_store.preview.status = crate::app::i18n::StatusText::message(
                    "gui-status-find-invalid",
                    [("detail", err.to_string())],
                );
                return;
            },
        };

        let text = self.document_store.source.editor.text().to_string();
        let count = re.find_iter(&text).count();
        if count == 0 {
            self.preview_store.preview.status =
                crate::app::i18n::StatusText::message("gui-status-find-no-matches", []);
            return;
        }

        let replace = self.ui_store.replace_query.clone();
        let new_text = if self.ui_store.find_regex {
            re.replace_all(&text, replace.as_str()).to_string()
        } else {
            // Literal replacement: never interpret `$1` in the replacement text.
            re.replace_all(&text, regex::NoExpand(&replace)).to_string()
        };

        let ui_before = self.ui_store.snapshot_with_preview(&self.preview_store);
        self.document_store.snapshot(Command::FindReplaceAll, ui_before);
        let ui_after = self.ui_store.snapshot_with_preview(&self.preview_store);
        self.document_store.replace_text_with_ui(new_text, ui_after);
        self.document_store.source.document.raw_statements = None;
        self.document_store.source.document.expanded_statements = None;
        self.preview_store.pending_rebuild_at = Some(
            std::time::Instant::now()
                + std::time::Duration::from_millis(self.ui_store.rebuild_debounce_ms),
        );
        self.ui_store.find_last_match = None;
        self.preview_store.preview.status = crate::app::i18n::StatusText::message(
            "gui-status-find-replaced",
            [("count", count.to_string())],
        );
    }

    fn find_next_in_editor(&mut self) {
        if self.ui_store.find_query.is_empty() {
            self.preview_store.preview.status =
                crate::app::i18n::StatusText::message("gui-status-find-empty", []);
            return;
        }
        let re = match self.current_find_pattern() {
            Ok(re) => re,
            Err(err) => {
                self.preview_store.preview.status = crate::app::i18n::StatusText::message(
                    "gui-status-find-invalid",
                    [("detail", err.to_string())],
                );
                return;
            },
        };

        let text = self.document_store.source.editor.text().to_string();
        let found = find_next_match(&text, &re, self.ui_store.find_last_match);

        match found {
            Some(m) => {
                self.ui_store.find_last_match = Some(m.end());
                let (line, _col) = self.document_store.source.editor.byte_to_line_col(m.start());
                self.document_store.source.editor.scroll_to_line(line);
                self.preview_store.preview.status = crate::app::i18n::StatusText::message(
                    "gui-status-find-found",
                    [("line", (line + 1).to_string())],
                );
            },
            None => {
                self.ui_store.find_last_match = None;
                self.preview_store.preview.status =
                    crate::app::i18n::StatusText::message("gui-status-find-no-matches", []);
            },
        }
    }
}

/// Find the next match starting from `last_match`, safely snapping stale byte
/// offsets to a UTF-8 char boundary and advancing past zero-width matches.
pub(crate) fn find_next_match<'a>(
    text: &'a str,
    re: &regex::Regex,
    last_match: Option<usize>,
) -> Option<regex::Match<'a>> {
    let start = text.floor_char_boundary(last_match.unwrap_or(0).min(text.len()));
    let mut found = re.find_at(text, start);
    if let Some(m) = found
        && m.start() == m.end()
        && last_match == Some(m.end())
    {
        found = text[start..]
            .chars()
            .next()
            .and_then(|ch| re.find_at(text, start + ch.len_utf8()))
            .or_else(|| re.find(text));
    }
    found.or_else(|| re.find(text))
}

/// Replace the current (or next) match and return the updated text plus the byte
/// offset right after the inserted replacement.
pub(crate) fn replace_one_match(
    text: &str,
    re: &regex::Regex,
    replacement: &str,
    is_regex: bool,
    last_match: Option<usize>,
) -> Option<(String, usize)> {
    let target = last_match
        .and_then(|end| re.find_iter(text).find(|m| m.end() == end))
        .or_else(|| find_next_match(text, re, last_match))?;
    let range = target.start()..target.end();
    let expanded = if is_regex {
        if let Some(caps) = re.captures_at(text, range.start) {
            let mut out = String::new();
            caps.expand(replacement, &mut out);
            out
        } else {
            replacement.to_owned()
        }
    } else {
        replacement.to_owned()
    };
    let mut updated = String::with_capacity(text.len() - range.len() + expanded.len());
    updated.push_str(&text[..range.start]);
    updated.push_str(&expanded);
    let next_offset = updated.len();
    updated.push_str(&text[range.end..]);
    Some((updated, next_offset))
}

#[cfg(test)]
mod tests {
    use super::{build_pattern, find_next_match, replace_one_match};

    #[test]
    fn literal_query_is_escaped() {
        let re = build_pattern("a.b", true, false, false).expect("valid");
        assert!(re.is_match("a.b"));
        assert!(!re.is_match("axb"), "literal '.' must not act as a wildcard");
    }

    #[test]
    fn case_insensitive_by_default() {
        let re = build_pattern("Hello", false, false, false).expect("valid");
        assert!(re.is_match("hello"));
        let sensitive = build_pattern("Hello", true, false, false).expect("valid");
        assert!(!sensitive.is_match("hello"));
    }

    #[test]
    fn whole_word_bounds_matches() {
        let re = build_pattern("cat", true, true, false).expect("valid");
        assert!(re.is_match("a cat here"));
        assert!(!re.is_match("concatenate"));
    }

    #[test]
    fn regex_mode_enables_pattern_syntax() {
        let re = build_pattern(r"a\d+", true, false, true).expect("valid");
        assert!(re.is_match("a123"));
        assert!(!re.is_match("abc"));
    }

    #[test]
    fn invalid_regex_reports_error() {
        assert!(build_pattern("(", true, false, true).is_err());
    }

    #[test]
    fn find_next_handles_stale_mid_utf8_offset_without_panicking() {
        let text = "// 开场介绍
box: Rect
";
        let re = build_pattern("Rect", true, false, false).expect("valid");
        // Byte 4 lands inside the multi-byte UTF-8 character '开' (bytes 3..6).
        assert!(!text.is_char_boundary(4));
        let found = find_next_match(text, &re, Some(4)).expect("match");
        assert_eq!(found.as_str(), "Rect");
    }

    #[test]
    fn find_next_advances_past_zero_width_regex_matches() {
        let text = "a
b
";
        let re = build_pattern("(?m)^", true, false, true).expect("valid");
        let first = find_next_match(text, &re, None).expect("first");
        assert_eq!(first.start(), 0);
        let second = find_next_match(text, &re, Some(first.end())).expect("second");
        assert_eq!(second.start(), 2);
    }

    #[test]
    fn replace_one_replaces_only_the_active_match_literally() {
        let text = "foo bar foo";
        let re = build_pattern("foo", true, false, false).expect("valid");
        let (updated, next_offset) =
            replace_one_match(text, &re, "$1", false, None).expect("replaced");
        assert_eq!(updated, "$1 bar foo");
        assert_eq!(next_offset, 2);
    }

    #[test]
    fn replace_one_replaces_highlighted_match_at_last_match_end() {
        let text = "foo bar foo";
        let re = build_pattern("foo", true, false, false).expect("valid");
        let second = re.find_iter(text).nth(1).expect("second");
        let (updated, _) =
            replace_one_match(text, &re, "baz", false, Some(second.end())).expect("replaced");
        assert_eq!(updated, "foo bar baz");
    }

    #[test]
    fn replace_one_preserves_boundary_context_for_regex_capture_expansion() {
        let text = "a+b";
        let re = build_pattern(r"(\+)", true, true, true).expect("valid");
        let (updated, next_offset) =
            replace_one_match(text, &re, "[$1]", true, None).expect("replaced");
        assert_eq!(updated, "a[+]b");
        assert_eq!(next_offset, 4);
    }
}
