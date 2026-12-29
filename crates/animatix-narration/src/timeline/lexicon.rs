//! Text normalization, lexicon grouping, and alignment token matching.

use std::collections::HashSet;
use std::path::Path;

use unicode_normalization::UnicodeNormalization;

use crate::error::{NarrationError, Result};

use super::TimedWord;

/// NFKC + lowercase + alphanumeric-only normalization for script/ASR comparison.
pub fn normalized_text(text: &str) -> String {
    text.nfkc()
        .flat_map(char::to_lowercase)
        .filter(|c| c.is_alphanumeric())
        .collect()
}

/// Strip leading and trailing punctuation/whitespace (including CJK punctuation) and lowercase.
pub fn clean_word(word: &str) -> String {
    word.trim_matches(|c: char| !c.is_alphanumeric()).to_lowercase()
}

/// Authored lexicon mapping canonical terms to their allowed normalized recognition aliases.
/// Entries are ordered by descending canonical term length for greedy prefix matching.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Lexicon {
    entries: Vec<(String, HashSet<String>)>,
}

impl Lexicon {
    /// Load a lexicon JSON file (`{"照片": [], "它": ["他"]}`).
    pub fn load(path: &Path) -> Result<Self> {
        let content = std::fs::read_to_string(path)?;
        Self::parse(&content)
    }

    /// Parse a lexicon JSON string.
    pub fn parse(json_str: &str) -> Result<Self> {
        let source: serde_json::Value = serde_json::from_str(json_str)?;
        let obj = source.as_object().ok_or_else(|| {
            NarrationError::InvalidInput(
                "the lexicon must be an object mapping authored words to recognition aliases"
                    .into(),
            )
        })?;
        let mut entries = Vec::with_capacity(obj.len());
        for (word, aliases_val) in obj {
            let norm_word = normalized_text(word);
            let aliases = aliases_val.as_array().ok_or_else(|| {
                NarrationError::InvalidInput(format!("invalid recognition aliases for '{word}'"))
            })?;
            if norm_word.is_empty() {
                return Err(NarrationError::InvalidInput(format!(
                    "invalid recognition aliases for '{word}'"
                )));
            }
            let mut forms = HashSet::new();
            forms.insert(norm_word);
            for alias_val in aliases {
                let alias = alias_val.as_str().ok_or_else(|| {
                    NarrationError::InvalidInput(format!(
                        "invalid recognition aliases for '{word}'"
                    ))
                })?;
                let norm_alias = normalized_text(alias);
                if norm_alias.is_empty() {
                    return Err(NarrationError::InvalidInput(format!(
                        "invalid recognition aliases for '{word}'"
                    )));
                }
                forms.insert(norm_alias);
            }
            entries.push((word.clone(), forms));
        }
        // Sort longest canonical word first so greedy prefix matching prefers multi-char terms.
        entries.sort_by_key(|a| std::cmp::Reverse(a.0.chars().count()));
        Ok(Self { entries })
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    fn forms_for(&self, word: &str) -> Option<&HashSet<String>> {
        self.entries.iter().find(|(term, _)| term == word).map(|(_, forms)| forms)
    }

    fn match_prefix<'a>(&self, slice: &'a str) -> Option<&'a str> {
        for (term, _) in &self.entries {
            if slice.starts_with(term.as_str()) {
                return Some(&slice[..term.len()]);
            }
        }
        None
    }
}

/// Segment authored text into canonical words using lexicon grouping, Latin/digit runs,
/// and individual CJK/other characters.
pub fn authored_words(text: &str, lexicon: &Lexicon) -> Vec<String> {
    let mut words = Vec::new();
    let mut byte_idx = 0;
    while byte_idx < text.len() {
        let rest = &text[byte_idx..];
        let Some(ch) = rest.chars().next() else {
            break;
        };
        if normalized_text(&ch.to_string()).is_empty() {
            byte_idx += ch.len_utf8();
            continue;
        }
        if let Some(matched) = lexicon.match_prefix(rest) {
            words.push(matched.to_owned());
            byte_idx += matched.len();
            continue;
        }
        if is_latin_or_digit(ch) {
            let mut end = ch.len_utf8();
            for next_ch in rest[end..].chars() {
                if is_latin_or_digit(next_ch) {
                    end += next_ch.len_utf8();
                } else {
                    break;
                }
            }
            words.push(rest[..end].to_owned());
            byte_idx += end;
        } else {
            words.push(ch.to_string());
            byte_idx += ch.len_utf8();
        }
    }
    words
}

fn is_latin_or_digit(ch: char) -> bool {
    ch.is_ascii_alphanumeric()
        || ('Ａ'..='Ｚ').contains(&ch)
        || ('ａ'..='ｚ').contains(&ch)
        || ('０'..='９').contains(&ch)
}

/// Align recognizer tokens and onset timestamps to authored words using the lexicon.
pub fn match_tokens_to_words(
    text: &str,
    tokens: &[String],
    timestamps: &[f64],
    duration: f64,
    lexicon: &Lexicon,
) -> Result<Vec<TimedWord>> {
    if !duration.is_finite() || duration <= 0.0 {
        return Err(NarrationError::AlignmentMismatch(format!(
            "invalid audio duration: {duration}"
        )));
    }
    if tokens.len() != timestamps.len() {
        return Err(NarrationError::AlignmentMismatch(
            "recognition returned different counts of tokens and timestamps".into(),
        ));
    }
    let words = authored_words(text, lexicon);
    let mut recognized = String::new();
    let mut times: Vec<f64> = Vec::new();
    let mut previous = 0.0_f64;

    for (token, &start) in tokens.iter().zip(timestamps.iter()) {
        if !start.is_finite() || start < previous || start >= duration {
            return Err(NarrationError::AlignmentMismatch(format!(
                "recognition returned an invalid timestamp for '{token}'"
            )));
        }
        previous = start;
        if token
            .strip_prefix("<|")
            .and_then(|rest| rest.strip_suffix("|>"))
            .is_some_and(|inner| !inner.contains('|'))
        {
            continue;
        }
        let value = normalized_text(token);
        for ch in value.chars() {
            recognized.push(ch);
            times.push(start);
        }
    }

    if words.is_empty() || recognized.is_empty() {
        return Err(NarrationError::AlignmentMismatch(
            "the authored sentence and recognition output must both contain spoken text".into(),
        ));
    }

    let rec_chars: Vec<char> = recognized.chars().collect();
    let mut boundaries = Vec::with_capacity(words.len() + 1);
    let mut char_pos = 0usize;

    for word in &words {
        let plain = normalized_text(word);
        let fallback_set;
        let forms: &HashSet<String> = match lexicon.forms_for(word) {
            Some(set) => set,
            None => {
                fallback_set = HashSet::from([plain.clone()]);
                &fallback_set
            },
        };

        let mut matched_forms: Vec<&str> = Vec::new();
        for form in forms {
            let form_chars: Vec<char> = form.chars().collect();
            if char_pos + form_chars.len() <= rec_chars.len()
                && rec_chars[char_pos..char_pos + form_chars.len()] == form_chars[..]
            {
                matched_forms.push(form.as_str());
            }
        }
        if matched_forms.len() != 1 {
            return Err(NarrationError::AlignmentMismatch(format!(
                "could not align '{word}' at character {}; recognized {:?}",
                char_pos + 1,
                recognized
            )));
        }
        let form = matched_forms[0];
        if form != plain {
            tracing::debug!(alias = form, word = word.as_str(), "Accepted recognition alias");
        }
        boundaries.push(times[char_pos]);
        char_pos += form.chars().count();
    }

    if char_pos != rec_chars.len() {
        let extra: String = rec_chars[char_pos..].iter().collect();
        return Err(NarrationError::AlignmentMismatch(format!(
            "recognition includes additional spoken text: {extra:?}"
        )));
    }
    boundaries.push(duration);

    let mut aligned = Vec::with_capacity(words.len());
    for (idx, word) in words.into_iter().enumerate() {
        let start = boundaries[idx];
        let end = boundaries[idx + 1];
        if end <= start {
            return Err(NarrationError::AlignmentMismatch(format!(
                "recognition did not distinguish the boundary after '{word}'"
            )));
        }
        aligned.push(TimedWord {
            word,
            start,
            end,
            confidence: None,
        });
    }
    Ok(aligned)
}
