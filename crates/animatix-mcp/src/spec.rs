//! Embedded Animatix DSL specification documents synchronized by `cargo xtask sync-docs`.
//!
//! All files live under `crates/animatix-mcp/spec/` so `cargo package` is
//! completely self-contained without reaching outside the crate root.

/// Maximum byte length returned by `lookup_spec` to prevent LLM context flooding.
pub const MAX_SPEC_RESPONSE_BYTES: usize = 12 * 1024;

/// A single embedded specification topic.
#[derive(Debug, Clone, Copy)]
pub struct SpecTopic {
    pub slug: &'static str,
    pub title: &'static str,
    pub description: &'static str,
    pub content: &'static str,
}

/// All specification topics embedded into `animatix-mcp` at compile time.
pub const SPEC_TOPICS: &[SpecTopic] = &[
    SpecTopic {
        slug: "syntax-card",
        title: "Animatix DSL Syntax Card (SSOT)",
        description: "Compact (~1.5K tokens) quick-reference card covering Animatix syntax, cues, animations, layouts, themes, and narration safety.",
        content: include_str!("../spec/syntax-card.md"),
    },
    SpecTopic {
        slug: "actors",
        title: "Animatix Actors Cheatsheet",
        description: "Catalog of all built-in actor types, positional shorthands, and actor-exclusive properties.",
        content: include_str!("../spec/actors.md"),
    },
    SpecTopic {
        slug: "properties",
        title: "Animatix Properties Cheatsheet",
        description: "Shared and actor-specific property names, authored types, animatability, and defaults.",
        content: include_str!("../spec/properties.md"),
    },
    SpecTopic {
        slug: "stdlib",
        title: "Animatix Standard Library Cheatsheet",
        description: "Built-in `std/*` modules (layout, diagram, media, fx, charts, math, code) and component signatures.",
        content: include_str!("../spec/stdlib.md"),
    },
    SpecTopic {
        slug: "effects",
        title: "Animatix Effects & Transitions Cheatsheet",
        description: "Visual effects, filters, shaders, and scene transition options.",
        content: include_str!("../spec/effects.md"),
    },
    SpecTopic {
        slug: "components",
        title: "Animatix Components Cheatsheet",
        description: "Reusable component definitions, slots, props, and composition patterns.",
        content: include_str!("../spec/components.md"),
    },
    SpecTopic {
        slug: "engine",
        title: "Animatix Engine Essentials",
        description: "Timeline, layout engine, camera, coordinate system, and rendering semantics.",
        content: include_str!("../spec/engine.md"),
    },
    SpecTopic {
        slug: "colors",
        title: "Animatix Colors & Themes Reference",
        description: "Built-in themes, semantic color tokens, palettes, and color expressions.",
        content: include_str!("../spec/colors.md"),
    },
];

/// Return the list of valid topic slugs.
pub fn topic_slugs() -> Vec<&'static str> {
    SPEC_TOPICS.iter().map(|t| t.slug).collect()
}

/// Find an embedded spec topic by slug (case-insensitive, accepts `syntax_card` alias).
pub fn find_topic(slug: &str) -> Option<&'static SpecTopic> {
    let normalized = slug.trim().to_ascii_lowercase().replace('_', "-");
    SPEC_TOPICS.iter().find(|t| t.slug == normalized)
}

/// Query an embedded spec topic with an optional case-insensitive keyword filter
/// and enforce [`MAX_SPEC_RESPONSE_BYTES`].
///
/// Multi-keyword filters (separated by whitespace or commas) automatically fall
/// back from exact phrase match to all-term line match and any-term match. When
/// a keyword filter finds no matches in the requested topic, falls back to
/// searching the remaining embedded spec topics so agents do not stall on topic
/// boundaries.
pub fn query_spec(topic: &str, filter: Option<&str>) -> Result<String, String> {
    let entry = find_topic(topic).ok_or_else(|| {
        format!("unknown spec topic '{topic}'; available topics: {}", topic_slugs().join(", "))
    })?;

    let filtered = match filter.map(str::trim).filter(|f| !f.is_empty()) {
        Some(needle) => match filter_markdown(entry.content, needle) {
            Some(hit) => hit,
            None => fallback_cross_topic_search(entry.slug, needle),
        },
        None => entry.content.to_string(),
    };

    Ok(cap_bytes(filtered, MAX_SPEC_RESPONSE_BYTES, entry.slug, entry.content))
}

fn fallback_cross_topic_search(requested_slug: &str, needle: &str) -> String {
    let mut hits: Vec<(&SpecTopic, String)> = Vec::new();
    for other in SPEC_TOPICS {
        if other.slug == requested_slug {
            continue;
        }
        if let Some(matched) = filter_markdown(other.content, needle) {
            hits.push((other, matched));
        }
    }

    if hits.is_empty() {
        return format!(
            "No matches for '{needle}' in topic '{requested_slug}' or any other spec topic (available topics: {}).",
            topic_slugs().join(", ")
        );
    }

    let mut out = format!(
        "No matches for '{needle}' in topic '{requested_slug}'. Found matches in other spec topics:\n"
    );
    for (other, matched) in hits {
        out.push_str(&format!("\n## [topic: {}] {}\n{}", other.slug, other.title, matched));
    }
    out
}

fn tokenize_filter(needle: &str) -> Vec<String> {
    let mut tokens = Vec::new();
    for part in needle.split(|c: char| c.is_whitespace() || c == ',' || c == ';') {
        let trimmed = part.trim().to_ascii_lowercase();
        if !trimmed.is_empty() && !tokens.contains(&trimmed) {
            tokens.push(trimmed);
        }
    }
    tokens
}

fn filter_markdown(content: &str, needle: &str) -> Option<String> {
    let needle_lower = needle.to_ascii_lowercase();
    if let Some(exact) =
        filter_markdown_by(content, |line_lower| line_lower.contains(&needle_lower))
    {
        return Some(exact);
    }

    let tokens = tokenize_filter(needle);
    if tokens.len() <= 1 {
        return None;
    }

    // Prefer lines containing all requested keywords before broadening to any-keyword matches.
    if let Some(all_hit) = filter_markdown_by(content, |line_lower| {
        tokens.iter().all(|tok| line_matches_token(line_lower, tok))
    }) {
        return Some(all_hit);
    }

    filter_markdown_ranked_by_section(content, &tokens)
}

fn filter_markdown_ranked_by_section(content: &str, tokens: &[String]) -> Option<String> {
    // Split into `## ` sections (plus optional preamble) and rank sections by how many
    // distinct query tokens they cover so high-relevance sections (e.g. `## Plotting & Graphs`
    // for `x_domain y_domain tick plot`) surface before incidental single-token matches.
    let lines: Vec<&str> = content.lines().collect();
    let mut section_bounds: Vec<(usize, usize)> = Vec::new();
    let mut start = 0usize;
    for (idx, line) in lines.iter().enumerate() {
        if idx > 0 && line.starts_with("## ") {
            section_bounds.push((start, idx));
            start = idx;
        }
    }
    if start < lines.len() {
        section_bounds.push((start, lines.len()));
    }

    let mut ranked: Vec<(usize, usize, usize, String)> = Vec::new();
    for (order, (sec_start, sec_end)) in section_bounds.into_iter().enumerate() {
        let slice = &lines[sec_start..sec_end];
        let mut distinct_hits = vec![false; tokens.len()];
        let mut matched_lines: Vec<usize> = Vec::new();
        let mut total_line_hits = 0usize;
        let heading_idx = if slice.first().is_some_and(|l| l.starts_with('#')) {
            Some(0usize)
        } else {
            None
        };

        for (rel_idx, line) in slice.iter().enumerate() {
            let lower = line.to_ascii_lowercase();
            let mut line_hit = false;
            for (ti, tok) in tokens.iter().enumerate() {
                if line_matches_token(&lower, tok) {
                    distinct_hits[ti] = true;
                    line_hit = true;
                }
            }
            if line_hit {
                total_line_hits += 1;
                if let Some(h) = heading_idx
                    && !matched_lines.contains(&h)
                {
                    matched_lines.push(h);
                }
                if line.starts_with('#') {
                    let body_end = (rel_idx + 41).min(slice.len());
                    for i in rel_idx..body_end {
                        if !matched_lines.contains(&i) {
                            matched_lines.push(i);
                        }
                    }
                } else {
                    let ctx_start = rel_idx.saturating_sub(1);
                    let ctx_end = (rel_idx + 2).min(slice.len());
                    for i in ctx_start..ctx_end {
                        if !matched_lines.contains(&i) {
                            matched_lines.push(i);
                        }
                    }
                }
            }
        }

        let distinct_count = distinct_hits.into_iter().filter(|&b| b).count();
        if distinct_count == 0 || matched_lines.is_empty() {
            continue;
        }
        matched_lines.sort_unstable();
        let mut sec_out = String::new();
        let mut prev: Option<usize> = None;
        for idx in matched_lines {
            if let Some(p) = prev
                && idx > p + 1
            {
                sec_out.push_str("\n...\n");
            }
            sec_out.push_str(slice[idx]);
            sec_out.push('\n');
            prev = Some(idx);
        }
        ranked.push((distinct_count, total_line_hits, order, sec_out));
    }

    if ranked.is_empty() {
        return None;
    }
    ranked.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| b.1.cmp(&a.1)).then_with(|| a.2.cmp(&b.2)));

    let mut out = String::new();
    for (idx, (_, _, _, sec_out)) in ranked.into_iter().enumerate() {
        if idx > 0 {
            out.push('\n');
        }
        out.push_str(&sec_out);
    }
    Some(out)
}

/// Match a normalized lowercase token against a lowercase line.
/// Short tokens (<= 3 ASCII chars like `at`, `to`, `bg`) require identifier boundaries
/// so they do not falsely match substrings inside words like `animated` or `format`.
fn line_matches_token(line_lower: &str, token: &str) -> bool {
    if token.len() > 3 || !token.is_ascii() {
        return line_lower.contains(token);
    }
    let bytes = line_lower.as_bytes();
    let tlen = token.len();
    let mut start = 0;
    while let Some(rel) = line_lower[start..].find(token) {
        let pos = start + rel;
        let before_ok = pos == 0 || !is_ident_byte(bytes[pos - 1]);
        let after_idx = pos + tlen;
        let after_ok = after_idx == bytes.len() || !is_ident_byte(bytes[after_idx]);
        if before_ok && after_ok {
            return true;
        }
        start = pos + 1;
    }
    false
}

fn is_ident_byte(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'_'
}

fn filter_markdown_by<F>(content: &str, matcher: F) -> Option<String>
where
    F: Fn(&str) -> bool,
{
    let lines: Vec<&str> = content.lines().collect();
    let mut matched_indices: Vec<usize> = Vec::new();
    let mut current_heading: Option<usize> = None;

    for (idx, line) in lines.iter().enumerate() {
        if line.starts_with('#') {
            current_heading = Some(idx);
        }
        let lower = line.to_ascii_lowercase();
        if matcher(&lower) {
            if let Some(h) = current_heading
                && !matched_indices.contains(&h)
            {
                matched_indices.push(h);
            }
            if line.starts_with('#') {
                let heading_level = line.bytes().take_while(|&b| b == b'#').count();
                let mut end = (idx + 1).min(lines.len());
                let max_end = (idx + 41).min(lines.len());
                while end < max_end {
                    let next = lines[end];
                    if next.starts_with('#') {
                        let next_level = next.bytes().take_while(|&b| b == b'#').count();
                        if next_level <= heading_level {
                            break;
                        }
                    }
                    end += 1;
                }
                for i in idx..end {
                    if !matched_indices.contains(&i) {
                        matched_indices.push(i);
                    }
                }
            } else {
                let start = idx.saturating_sub(1);
                let end = (idx + 2).min(lines.len());
                for i in start..end {
                    if !matched_indices.contains(&i) {
                        matched_indices.push(i);
                    }
                }
            }
        }
    }

    if matched_indices.is_empty() {
        return None;
    }
    matched_indices.sort_unstable();

    let mut out = String::new();
    let mut prev: Option<usize> = None;
    for idx in matched_indices {
        if let Some(p) = prev
            && idx > p + 1
        {
            out.push_str("\n...\n");
        }
        out.push_str(lines[idx]);
        out.push('\n');
        prev = Some(idx);
    }
    Some(out)
}

fn extract_section_headings(content: &str) -> Vec<&str> {
    content
        .lines()
        .filter_map(|line| line.strip_prefix("## ").map(str::trim))
        .filter(|h| !h.is_empty())
        .take(12)
        .collect()
}

fn cap_bytes(text: String, max_bytes: usize, slug: &str, full_source: &str) -> String {
    if text.len() <= max_bytes {
        return text;
    }
    let headings = extract_section_headings(full_source);
    let sections_hint = if headings.is_empty() {
        String::new()
    } else {
        format!("; sections: {}", headings.join(", "))
    };
    let notice = format!(
        "\n\n[truncated at {} bytes; pass `filter` to `lookup_spec(topic: \"{slug}\", filter: \"...\")` for targeted sections{sections_hint}]",
        max_bytes
    );
    let budget = max_bytes.saturating_sub(notice.len());
    let mut cut = budget.min(text.len());
    while cut > 0 && !text.is_char_boundary(cut) {
        cut -= 1;
    }
    if let Some(nl) = text[..cut].rfind('\n') {
        cut = nl;
    }
    let mut out = text[..cut].to_string();
    out.push_str(&notice);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn embeds_all_eight_topics_and_keeps_core_cards_untruncated() {
        assert_eq!(SPEC_TOPICS.len(), 8);
        for topic in SPEC_TOPICS {
            assert!(!topic.content.is_empty(), "empty spec: {}", topic.slug);
        }
        // Core overview/essentials topics are queried unfiltered and must never silently truncate.
        for slug in ["syntax-card", "actors", "effects", "engine", "colors"] {
            let rendered = query_spec(slug, None).expect("known topic");
            assert!(
                !rendered.contains("[truncated at"),
                "topic '{slug}' exceeded MAX_SPEC_RESPONSE_BYTES ({MAX_SPEC_RESPONSE_BYTES} B)"
            );
        }
    }

    #[test]
    fn enforces_max_response_cap_and_filter() {
        let full_props = query_spec("properties", None).unwrap();
        assert!(full_props.len() <= MAX_SPEC_RESPONSE_BYTES);
        assert!(full_props.contains("[truncated at"));
        assert!(full_props.contains("sections:"));

        let filtered = query_spec("properties", Some("opacity")).unwrap();
        assert!(filtered.to_ascii_lowercase().contains("opacity"));
        assert!(filtered.len() < full_props.len());
    }

    #[test]
    fn supports_multi_keyword_and_comma_separated_filters() {
        let multi = query_spec("properties", Some("shadow, opacity")).unwrap();
        let lower = multi.to_ascii_lowercase();
        assert!(lower.contains("shadow"));
        assert!(lower.contains("opacity"));
        assert!(multi.len() <= MAX_SPEC_RESPONSE_BYTES);

        // Short tokens like `at` must match identifier boundaries, not `animated`/`format`.
        assert!(!line_matches_token("flags: [as] = animated & assignable", "at"));
        assert!(line_matches_token("- `at`: `Vec2` [AS]", "at"));
        let short_tok = query_spec("properties", Some("text_anchor at position")).unwrap();
        assert!(short_tok.len() < MAX_SPEC_RESPONSE_BYTES);
    }

    #[test]
    fn falls_back_across_topics_when_filter_misses_primary_topic() {
        let fallback = query_spec("effects", Some("fade_in")).unwrap();
        assert!(fallback.contains("No matches for 'fade_in' in topic 'effects'"));
        assert!(fallback.contains("[topic: syntax-card]"));
        assert!(fallback.to_ascii_lowercase().contains("fade_in"));
        assert!(fallback.len() <= MAX_SPEC_RESPONSE_BYTES);

        let missing = query_spec("effects", Some("definitely_not_a_real_token_xyz")).unwrap();
        assert!(missing.contains("available topics:"));
    }

    #[test]
    fn heading_filter_match_includes_section_body() {
        let out = query_spec("properties", Some("math highlight")).unwrap();
        assert!(out.contains("## Math Highlights"), "missing heading: {out}");
        assert!(
            out.contains("highlight_color"),
            "heading match should include section body lines, got: {out}"
        );
    }

    #[test]
    fn ranks_multi_keyword_sections_by_distinct_token_coverage() {
        let ranked = query_spec("properties", Some("x_domain y_domain tick plot")).unwrap();
        let plotting_pos =
            ranked.find("## Plotting & Graphs").expect("expected Plotting & Graphs section");
        if let Some(geom_pos) = ranked.find("## Geometry & Layout") {
            assert!(
                plotting_pos < geom_pos,
                "expected Plotting & Graphs ({plotting_pos}) before Geometry & Layout ({geom_pos})"
            );
        }
        assert!(ranked.contains("x_domain"));
        assert!(ranked.contains("y_domain"));
    }

    #[test]
    fn rejects_unknown_topic() {
        let err = query_spec("nonexistent", None).unwrap_err();
        assert!(err.contains("available topics"));
    }
}
