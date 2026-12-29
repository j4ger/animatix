//! Embedded Animatix DSL specification documents synchronized by `cargo xtask sync-docs`.
//!
//! All files live under `crates/animatix-mcp/spec/` so `cargo package` is
//! completely self-contained without reaching outside the crate root.

/// Maximum byte length returned by `lookup_spec` (and default CLI queries) to prevent context flooding.
pub const MAX_SPEC_RESPONSE_BYTES: usize = 12 * 1024;

/// Target caller surface used to tailor truncation hints.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SpecSurface {
    /// Terminal CLI (`animatix spec`).
    Cli,
    /// MCP tool (`lookup_spec`).
    Mcp,
}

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
        description: "Built-in functions, math/stats/curve helpers, and timeline action signatures (`fade_in`, `draw_in`, `wipe_in`, etc.).",
        content: include_str!("../spec/stdlib.md"),
    },
    SpecTopic {
        slug: "effects",
        title: "Animatix Effects & Transitions Cheatsheet",
        description: "Visual effects, `Filter` post-processing, backdrop shaders, and scene transition options.",
        content: include_str!("../spec/effects.md"),
    },
    SpecTopic {
        slug: "components",
        title: "Animatix Components Cheatsheet",
        description: "Built-in `std/*` modules (`std/layout`, `std/diagram`, `std/media`, `std/fx`), reusable component definitions, slots, and exports.",
        content: include_str!("../spec/components.md"),
    },
    SpecTopic {
        slug: "engine",
        title: "Animatix Engine Essentials",
        description: "Timeline, `config` keys, keyframes, `evolve`, layout engine, camera, coordinate system, and rendering semantics.",
        content: include_str!("../spec/engine.md"),
    },
    SpecTopic {
        slug: "colors",
        title: "Animatix Colors & Themes Reference",
        description: "Built-in themes, the 16 `theme.color.*` tokens, palettes, and color expressions.",
        content: include_str!("../spec/colors.md"),
    },
];

/// Return the list of valid canonical topic slugs.
pub fn topic_slugs() -> Vec<&'static str> {
    SPEC_TOPICS.iter().map(|t| t.slug).collect()
}

/// Find an embedded spec topic by canonical slug (case-insensitive, accepts `syntax_card` alias).
pub fn find_topic(slug: &str) -> Option<&'static SpecTopic> {
    let normalized = slug.trim().to_ascii_lowercase().replace('_', "-");
    SPEC_TOPICS.iter().find(|t| t.slug == normalized)
}

/// Resolve ergonomic single-word topic aliases (e.g. `props` -> `properties`, `actor` -> `actors`).
/// Intentionally kept separate from [`find_topic`] so multi-word queries like `color opacity`
/// do not falsely scope `color` as a topic filter when searching across specs.
pub fn resolve_topic_alias(raw: &str) -> Option<&'static SpecTopic> {
    if let Some(exact) = find_topic(raw) {
        return Some(exact);
    }
    let lower = raw.trim().to_ascii_lowercase().replace('_', "-");
    let target_slug = match lower.as_str() {
        "syntax" | "cheatsheet" | "card" | "overview" | "quickstart" => "syntax-card",
        "actor" | "primitive" | "primitives" => "actors",
        "prop" | "props" | "property" => "properties",
        "std" | "functions" | "actions" => "stdlib",
        "effect" | "shader" | "shaders" | "filters" => "effects",
        "component" => "components",
        "config" | "timeline" => "engine",
        "color" | "theme" | "themes" | "palette" => "colors",
        _ => return None,
    };
    find_topic(target_slug)
}

/// Resolve `std/*` module shortcuts to `(topic, section_filter)`.
pub fn resolve_module_shortcut(raw: &str) -> Option<(&'static SpecTopic, &'static str)> {
    let lower = raw.trim().to_ascii_lowercase();
    let (slug, section) = match lower.as_str() {
        "std/layout" => ("components", "std/layout"),
        "std/diagram" => ("components", "std/diagram"),
        "std/media" => ("components", "std/media"),
        "std/fx" | "fx" => ("components", "std/fx"),
        _ => return None,
    };
    find_topic(slug).map(|t| (t, section))
}

/// Strict topic-first query entrypoint preserved for backwards compatibility.
///
/// Enforces [`MAX_SPEC_RESPONSE_BYTES`] with MCP-formatted truncation hints and
/// falls back across all remaining topics when `filter` misses the primary topic.
pub fn query_spec(topic: &str, filter: Option<&str>) -> Result<String, String> {
    let entry = find_topic(topic).ok_or_else(|| {
        format!("unknown spec topic '{topic}'; available topics: {}", topic_slugs().join(", "))
    })?;
    Ok(query_known_topic(
        entry,
        filter,
        Some(MAX_SPEC_RESPONSE_BYTES),
        SpecSurface::Mcp,
    ))
}

/// Intent-tolerant MCP `lookup_spec` entrypoint.
///
/// Accepts canonical topic slugs, topic aliases, `std/*` module names (e.g. `std/fx`),
/// or direct DSL symbol names passed in `topic` (e.g. `lookup_spec(topic: "Backdrop")`)
/// via automatic cross-topic soft-routing.
pub fn lookup_spec_mcp(topic: &str, filter: Option<&str>) -> Result<String, String> {
    let trimmed_topic = topic.trim();
    let clean_filter = filter.map(str::trim).filter(|f| !f.is_empty());

    if trimmed_topic.is_empty() {
        let default_topic = find_topic("syntax-card").expect("embedded syntax-card");
        return Ok(query_known_topic(
            default_topic,
            clean_filter,
            Some(MAX_SPEC_RESPONSE_BYTES),
            SpecSurface::Mcp,
        ));
    }

    if let Some((mod_topic, mod_section)) = resolve_module_shortcut(trimmed_topic) {
        let combined = match clean_filter {
            Some(extra) => format!("{mod_section} {extra}"),
            None => mod_section.to_string(),
        };
        return Ok(query_known_topic(
            mod_topic,
            Some(&combined),
            Some(MAX_SPEC_RESPONSE_BYTES),
            SpecSurface::Mcp,
        ));
    }

    if let Some(entry) = resolve_topic_alias(trimmed_topic) {
        return Ok(query_known_topic(
            entry,
            clean_filter,
            Some(MAX_SPEC_RESPONSE_BYTES),
            SpecSurface::Mcp,
        ));
    }

    // Soft-route symbol/keyword passed in `topic` across all embedded specs.
    let needle = match clean_filter {
        Some(extra) => format!("{trimmed_topic} {extra}"),
        None => trimmed_topic.to_string(),
    };
    if let Some(found) = search_all_topics(&needle) {
        return Ok(cap_bytes_for_surface(
            found,
            Some(MAX_SPEC_RESPONSE_BYTES),
            "syntax-card",
            "",
            SpecSurface::Mcp,
            Some(&needle),
        ));
    }

    Err(format_no_match_error(trimmed_topic))
}

/// Intent-centric CLI `animatix spec` entrypoint supporting positional queries,
/// topic scoping (`animatix spec actors BarChart`), `std/*` shortcuts, `--list [TOPIC]`,
/// and `--full` untruncated output.
pub fn query_spec_cli(
    terms: &[String],
    filter: Option<&str>,
    list: bool,
    full: bool,
) -> Result<String, String> {
    let max_bytes = if full {
        None
    } else {
        Some(MAX_SPEC_RESPONSE_BYTES)
    };
    let clean_terms: Vec<&str> = terms
        .iter()
        .map(String::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .collect();
    let clean_filter = filter.map(str::trim).filter(|f| !f.is_empty());

    if list {
        return format_topic_list(clean_terms.first().copied());
    }

    // Explicit `--filter` flag provided.
    if let Some(explicit_filter) = clean_filter {
        if clean_terms.is_empty() {
            if let Some(found) = search_all_topics(explicit_filter) {
                return Ok(cap_bytes_for_surface(
                    found,
                    max_bytes,
                    "syntax-card",
                    "",
                    SpecSurface::Cli,
                    Some(explicit_filter),
                ));
            }
            return Err(format_no_match_error(explicit_filter));
        }

        let head = clean_terms[0];
        let extra_tail = if clean_terms.len() > 1 {
            format!("{} {}", clean_terms[1..].join(" "), explicit_filter)
        } else {
            explicit_filter.to_string()
        };

        if let Some((mod_topic, mod_section)) = resolve_module_shortcut(head) {
            let combined = format!("{mod_section} {extra_tail}");
            return Ok(query_known_topic(mod_topic, Some(&combined), max_bytes, SpecSurface::Cli));
        }
        if let Some(entry) = resolve_topic_alias(head) {
            return Ok(query_known_topic(entry, Some(&extra_tail), max_bytes, SpecSurface::Cli));
        }
        let combined = format!("{head} {extra_tail}");
        if let Some(found) = search_all_topics(&combined) {
            return Ok(cap_bytes_for_surface(
                found,
                max_bytes,
                "syntax-card",
                "",
                SpecSurface::Cli,
                Some(&combined),
            ));
        }
        return Err(format_no_match_error(head));
    }

    // Zero positional args -> default `syntax-card`.
    if clean_terms.is_empty() {
        let entry = find_topic("syntax-card").expect("embedded syntax-card");
        return Ok(query_known_topic(entry, None, max_bytes, SpecSurface::Cli));
    }

    // Single positional arg: check module shortcut, topic/alias, then cross-topic symbol search.
    if clean_terms.len() == 1 {
        let single = clean_terms[0];
        if let Some((mod_topic, mod_section)) = resolve_module_shortcut(single) {
            return Ok(query_known_topic(
                mod_topic,
                Some(mod_section),
                max_bytes,
                SpecSurface::Cli,
            ));
        }
        if let Some(entry) = resolve_topic_alias(single) {
            return Ok(query_known_topic(entry, None, max_bytes, SpecSurface::Cli));
        }
        if let Some(found) = search_all_topics(single) {
            return Ok(cap_bytes_for_surface(
                found,
                max_bytes,
                "syntax-card",
                "",
                SpecSurface::Cli,
                Some(single),
            ));
        }
        return Err(format_no_match_error(single));
    }

    // 2+ positional terms: ONLY treat `clean_terms[0]` as a topic scope if it is an exact
    // canonical topic slug (`find_topic`) or `std/*` module shortcut (so queries like
    // `color opacity` or `filter blur` search all topics for both words instead of hijacking!).
    let head = clean_terms[0];
    let tail = clean_terms[1..].join(" ");
    if let Some((mod_topic, mod_section)) = resolve_module_shortcut(head) {
        let combined = if head.eq_ignore_ascii_case("fx") {
            // `fx ...` with multiple words behaves better as a cross-topic query unless `std/fx` was written.
            String::new()
        } else {
            format!("{mod_section} {tail}")
        };
        if !combined.is_empty() {
            return Ok(query_known_topic(mod_topic, Some(&combined), max_bytes, SpecSurface::Cli));
        }
    }
    if let Some(entry) = find_topic(head) {
        return Ok(query_known_topic(entry, Some(&tail), max_bytes, SpecSurface::Cli));
    }

    let joined = clean_terms.join(" ");
    if let Some(found) = search_all_topics(&joined) {
        return Ok(cap_bytes_for_surface(
            found,
            max_bytes,
            "syntax-card",
            "",
            SpecSurface::Cli,
            Some(&joined),
        ));
    }
    Err(format_no_match_error(&joined))
}

fn query_known_topic(
    entry: &SpecTopic,
    filter: Option<&str>,
    max_bytes: Option<usize>,
    surface: SpecSurface,
) -> String {
    let clean_source = strip_html_comments(entry.content);
    let filtered = match filter.map(str::trim).filter(|f| !f.is_empty()) {
        Some(needle) => match filter_markdown(&clean_source, needle) {
            Some(hit) => hit,
            None => fallback_cross_topic_search(entry.slug, needle),
        },
        None => entry.content.to_string(),
    };

    cap_bytes_for_surface(filtered, max_bytes, entry.slug, &clean_source, surface, filter)
}

/// Format `--list` (all topics overview) or `--list <TOPIC>` (fence-aware section TOC).
pub fn format_topic_list(topic: Option<&str>) -> Result<String, String> {
    if let Some(raw) = topic {
        if let Some((mod_topic, mod_section)) = resolve_module_shortcut(raw) {
            return Ok(query_known_topic(mod_topic, Some(mod_section), None, SpecSurface::Cli));
        }
        let entry = resolve_topic_alias(raw).ok_or_else(|| format_no_match_error(raw))?;
        let clean = strip_html_comments(entry.content);
        let parsed = parse_markdown_lines(&clean);
        let mut out = format!(
            "{} (`{}` — {} lines, {:.1} KiB)\n{}\n\nSections:\n",
            entry.title,
            entry.slug,
            parsed.len(),
            entry.content.len() as f64 / 1024.0,
            entry.description
        );
        for (idx, pl) in parsed.iter().enumerate() {
            let Some(level) = pl.heading_level else {
                continue;
            };
            if !(2..=3).contains(&level) {
                continue;
            }
            let title = pl.text[level..].trim();
            // Count lines until next heading of `<= level`.
            let mut next_idx = idx + 1;
            while next_idx < parsed.len() {
                if let Some(nl) = parsed[next_idx].heading_level
                    && nl <= level
                {
                    break;
                }
                next_idx += 1;
            }
            let span_lines = next_idx.saturating_sub(idx);
            let indent = if level == 2 { "  " } else { "    - " };
            out.push_str(&format!("{indent}{title} ({span_lines} lines)\n"));
        }
        out.push_str(&format!(
            "\nQuery a section with: `animatix spec {} \"<section or keyword>\"` (add `--full` for uncapped output).",
            entry.slug
        ));
        return Ok(out);
    }

    let mut out = String::from("Available Animatix spec topics (binary-embedded SSOT):\n");
    for topic in SPEC_TOPICS {
        let clean = strip_html_comments(topic.content);
        let headings = extract_section_headings(&clean);
        let preview = if headings.is_empty() {
            String::new()
        } else {
            let shown: Vec<&str> = headings.into_iter().take(5).collect();
            format!("  Sections: {}", shown.join(" · "))
        };
        out.push_str(&format!(
            "  {:<12}  {} ({:.1} KiB)\n",
            topic.slug,
            topic.description,
            topic.content.len() as f64 / 1024.0
        ));
        if !preview.is_empty() {
            out.push_str(&format!("                {preview}\n"));
        }
    }
    out.push_str(
        "\nQuick examples:\n\
         \x20 animatix spec                         # Read the default DSL Syntax Card\n\
         \x20 animatix spec Backdrop                # Search any actor, component, action, or property\n\
         \x20 animatix spec std/fx                  # Inspect built-in `std/*` module signatures\n\
         \x20 animatix spec actors BarChart         # Filter within a specific topic\n\
         \x20 animatix spec \"wipe_in | reveal_in\"   # Compare multiple items with `|` OR syntax\n\
         \x20 animatix spec --list properties       # Outline all sections in a topic",
    );
    Ok(out)
}

/// Search across all 8 embedded topics and rank results definition-first.
fn search_all_topics(needle: &str) -> Option<String> {
    let mut hits: Vec<(i32, usize, &SpecTopic, String)> = Vec::new();
    for topic in SPEC_TOPICS {
        let clean = strip_html_comments(topic.content);
        if let Some(matched) = filter_markdown(&clean, needle) {
            let score = score_topic_match(topic.slug, &matched, needle);
            let rank_tie = canonical_definition_order(topic.slug);
            hits.push((score, rank_tie, topic, matched));
        }
    }
    if hits.is_empty() {
        return None;
    }
    hits.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.cmp(&b.1)));

    let mut out = String::new();
    for (idx, (_, _, topic, matched)) in hits.into_iter().enumerate() {
        if idx > 0 {
            out.push('\n');
        }
        out.push_str(&format!(
            "## [topic: {}] {}\n{}",
            topic.slug,
            topic.title,
            matched.trim_end()
        ));
        out.push('\n');
    }
    Some(out)
}

fn canonical_definition_order(slug: &str) -> usize {
    match slug {
        "components" => 0,
        "actors" => 1,
        "properties" => 2,
        "stdlib" => 3,
        "effects" => 4,
        "colors" => 5,
        "engine" => 6,
        "syntax-card" => 7,
        _ => 8,
    }
}

fn score_topic_match(slug: &str, matched_snippet: &str, needle: &str) -> i32 {
    let branches = split_or_branches(needle);
    let primary_terms: Vec<String> = if let Some(br) = branches {
        br.into_iter().map(|s| s.to_ascii_lowercase()).collect()
    } else {
        let toks = tokenize_filter(needle);
        if toks.is_empty() {
            vec![needle.trim().to_ascii_lowercase()]
        } else {
            toks
        }
    };

    let parsed = parse_markdown_lines(matched_snippet);
    let mut score = 0i32;

    for pl in &parsed {
        if pl.in_fence {
            continue;
        }
        let trimmed = pl.text.trim();
        let lower = trimmed.to_ascii_lowercase();

        for term in &primary_terms {
            if term.is_empty() {
                continue;
            }
            if pl.heading_level.is_some() && line_matches_token(&lower, term) {
                score = score.max(100);
            }
            // Bullet or signature definition start: `- `Term...`, `` `Term( ``, `Term(`, `### `Term`
            let def_patterns = [
                format!("- `{term}`"),
                format!("- `{term}("),
                format!("- `{term}:"),
                format!("`{term}("),
                format!("{term}("),
                format!("| `{term}`"),
            ];
            if def_patterns.iter().any(|pat| lower.starts_with(pat)) {
                score = score.max(80);
            } else if def_patterns.iter().any(|pat| lower.contains(pat)) {
                score = score.max(45);
            }
        }
    }

    // Slight preference for dedicated catalog sheets over overview mentions when tied.
    if slug != "syntax-card" {
        score += 5;
    }
    score
}

fn fallback_cross_topic_search(requested_slug: &str, needle: &str) -> String {
    let mut hits: Vec<(i32, usize, &SpecTopic, String)> = Vec::new();
    for other in SPEC_TOPICS {
        if other.slug == requested_slug {
            continue;
        }
        let clean = strip_html_comments(other.content);
        if let Some(matched) = filter_markdown(&clean, needle) {
            let score = score_topic_match(other.slug, &matched, needle);
            // Keep syntax-card prominent on explicit topic fallback while ranking definitions cleanly.
            let order = SPEC_TOPICS.iter().position(|t| t.slug == other.slug).unwrap_or(99);
            hits.push((score, order, other, matched));
        }
    }

    if hits.is_empty() {
        let suggestions = suggest_similar_terms(needle);
        let did_you_mean = if suggestions.is_empty() {
            String::new()
        } else {
            format!(" Did you mean: {}?", suggestions.join(", "))
        };
        return format!(
            "No matches for '{needle}' in topic '{requested_slug}' or any other spec topic (available topics: {}).{did_you_mean}",
            topic_slugs().join(", ")
        );
    }

    hits.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.cmp(&b.1)));

    let mut out = format!(
        "No matches for '{needle}' in topic '{requested_slug}'. Found matches in other spec topics:\n"
    );
    for (_, _, other, matched) in hits {
        out.push_str(&format!("\n## [topic: {}] {}\n{}", other.slug, other.title, matched));
    }
    out
}

fn format_no_match_error(query: &str) -> String {
    let suggestions = suggest_similar_terms(query);
    let hint = if suggestions.is_empty() {
        String::new()
    } else {
        format!("\nDid you mean: {}?", suggestions.join(", "))
    };
    format!(
        "no spec matches for '{query}' (unknown spec topic '{query}'; available topics: {}){hint}",
        topic_slugs().join(", ")
    )
}

/// Strip `<!-- ... -->` HTML comments so generated-file banners never pollute searches.
fn strip_html_comments(content: &str) -> String {
    let mut out = String::with_capacity(content.len());
    let mut rest = content;
    while let Some(start) = rest.find("<!--") {
        out.push_str(&rest[..start]);
        if let Some(end_rel) = rest[start + 4..].find("-->") {
            let after = start + 4 + end_rel + 3;
            rest = rest[after..].strip_prefix('\n').unwrap_or(&rest[after..]);
        } else {
            return out;
        }
    }
    out.push_str(rest);
    out
}

#[derive(Debug, Clone, Copy)]
struct ParsedLine<'a> {
    text: &'a str,
    in_fence: bool,
    heading_level: Option<usize>,
}

/// Parse Markdown lines while tracking fenced code blocks (` ``` `) so Animatix
/// timeline cues (`#0s`, `#1.0s`) and scene markers (`# Intro`) inside code fences
/// are never mistaken for Markdown section headings.
fn parse_markdown_lines(content: &str) -> Vec<ParsedLine<'_>> {
    let mut in_fence = false;
    let mut out = Vec::new();
    for line in content.lines() {
        let trimmed = line.trim_start();
        if trimmed.starts_with("```") {
            out.push(ParsedLine {
                text: line,
                in_fence: true,
                heading_level: None,
            });
            in_fence = !in_fence;
            continue;
        }
        let heading_level = if !in_fence {
            let hashes = line.bytes().take_while(|&b| b == b'#').count();
            if (1..=6).contains(&hashes) && line.as_bytes().get(hashes) == Some(&b' ') {
                Some(hashes)
            } else {
                None
            }
        } else {
            None
        };
        out.push(ParsedLine {
            text: line,
            in_fence,
            heading_level,
        });
    }
    out
}

/// Split `a | b | c` OR-alternation queries while leaving Markdown pipe-table rows (`| a | b |`) intact.
fn split_or_branches(needle: &str) -> Option<Vec<&str>> {
    let trimmed = needle.trim();
    if !trimmed.contains('|') || trimmed.starts_with('|') || trimmed.ends_with('|') {
        return None;
    }
    let branches: Vec<&str> = trimmed.split('|').map(str::trim).filter(|s| !s.is_empty()).collect();
    (branches.len() >= 2).then_some(branches)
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
    // Support explicit `|` OR-alternation (e.g. `wipe_in | reveal_in`).
    if let Some(branches) = split_or_branches(needle) {
        let branch_lowers: Vec<String> = branches.iter().map(|b| b.to_ascii_lowercase()).collect();
        return filter_markdown_by(content, |line_lower| {
            branch_lowers.iter().any(|b| line_matches_token(line_lower, b))
        });
    }

    let needle_lower = needle.trim().to_ascii_lowercase();
    if needle_lower.is_empty() {
        return Some(content.to_string());
    }

    if let Some(exact) =
        filter_markdown_by(content, |line_lower| line_matches_token(line_lower, &needle_lower))
    {
        return Some(exact);
    }

    let tokens = tokenize_filter(needle);
    if tokens.len() <= 1 {
        return None;
    }

    // Prefer lines containing all requested keywords before broadening to ranked section matches.
    if let Some(all_hit) = filter_markdown_by(content, |line_lower| {
        tokens.iter().all(|tok| line_matches_token(line_lower, tok))
    }) {
        return Some(all_hit);
    }

    filter_markdown_ranked_by_section(content, &tokens)
}

fn filter_markdown_ranked_by_section(content: &str, tokens: &[String]) -> Option<String> {
    let parsed = parse_markdown_lines(content);
    let mut section_bounds: Vec<(usize, usize)> = Vec::new();
    let mut start = 0usize;
    for (idx, pl) in parsed.iter().enumerate() {
        if idx > 0 && pl.heading_level == Some(2) {
            section_bounds.push((start, idx));
            start = idx;
        }
    }
    if start < parsed.len() {
        section_bounds.push((start, parsed.len()));
    }

    let mut ranked: Vec<(usize, usize, usize, String)> = Vec::new();
    for (order, (sec_start, sec_end)) in section_bounds.into_iter().enumerate() {
        let slice = &parsed[sec_start..sec_end];
        let mut distinct_hits = vec![false; tokens.len()];
        let mut matched_lines: Vec<usize> = Vec::new();
        let mut total_line_hits = 0usize;
        let heading_idx = if slice.first().is_some_and(|l| l.heading_level.is_some()) {
            Some(0usize)
        } else {
            None
        };

        for (rel_idx, pl) in slice.iter().enumerate() {
            let lower = pl.text.to_ascii_lowercase();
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
                if let Some(h_level) = pl.heading_level {
                    let mut body_end = (rel_idx + 1).min(slice.len());
                    let max_end = (rel_idx + 41).min(slice.len());
                    while body_end < max_end {
                        if let Some(nl) = slice[body_end].heading_level
                            && nl <= h_level
                        {
                            break;
                        }
                        body_end += 1;
                    }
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
            sec_out.push_str(slice[idx].text);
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
/// Short single-word tokens (`<= 3` ASCII identifier chars like `at`, `to`, `bg`) require
/// identifier boundaries so they do not falsely match substrings inside words like `animated`.
fn line_matches_token(line_lower: &str, token: &str) -> bool {
    if token.len() > 3 || !token.bytes().all(is_ident_byte) {
        return line_lower.contains(token);
    }
    let bytes = line_lower.as_bytes();
    let tlen = token.len();
    let mut start = 0;
    while let Some(rel) = line_lower[start..].find(token) {
        let pos = start + rel;
        let is_dim_suffix =
            matches!(token, "2d" | "3d") && pos > 0 && bytes[pos - 1].is_ascii_alphabetic();
        let before_ok = pos == 0 || !is_ident_byte(bytes[pos - 1]) || is_dim_suffix;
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
    let parsed = parse_markdown_lines(content);
    let mut matched_indices: Vec<usize> = Vec::new();
    let mut current_h2: Option<usize> = None;
    let mut current_h3: Option<usize> = None;

    for (idx, pl) in parsed.iter().enumerate() {
        match pl.heading_level {
            Some(1 | 2) => {
                current_h2 = Some(idx);
                current_h3 = None;
            },
            Some(3..) => {
                current_h3 = Some(idx);
            },
            _ => {},
        }
        let lower = pl.text.to_ascii_lowercase();
        if matcher(&lower) {
            if let Some(h2) = current_h2
                && !matched_indices.contains(&h2)
            {
                matched_indices.push(h2);
            }
            if let Some(h3) = current_h3
                && !matched_indices.contains(&h3)
            {
                matched_indices.push(h3);
            }
            if let Some(heading_level) = pl.heading_level {
                let mut end = (idx + 1).min(parsed.len());
                let max_end = (idx + 41).min(parsed.len());
                while end < max_end {
                    if let Some(next_level) = parsed[end].heading_level
                        && next_level <= heading_level
                    {
                        break;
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
                let end = (idx + 2).min(parsed.len());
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
        out.push_str(parsed[idx].text);
        out.push('\n');
        prev = Some(idx);
    }
    Some(out)
}

fn extract_section_headings(content: &str) -> Vec<&str> {
    parse_markdown_lines(content)
        .into_iter()
        .filter(|pl| pl.heading_level == Some(2))
        .filter_map(|pl| pl.text.strip_prefix("## ").map(str::trim))
        .filter(|h| !h.is_empty())
        .take(12)
        .collect()
}

fn cap_bytes_for_surface(
    text: String,
    max_bytes: Option<usize>,
    slug: &str,
    full_source: &str,
    surface: SpecSurface,
    active_query: Option<&str>,
) -> String {
    let Some(max_bytes) = max_bytes else {
        return text;
    };
    if text.len() <= max_bytes {
        return text;
    }
    let headings = extract_section_headings(full_source);
    let sections_hint = if headings.is_empty() {
        String::new()
    } else {
        format!("; sections: {}", headings.join(", "))
    };
    let notice = match surface {
        SpecSurface::Mcp => format!(
            "\n\n[truncated at {max_bytes} bytes; pass `filter` to `lookup_spec(topic: \"{slug}\", filter: \"...\")` for targeted sections{sections_hint}]"
        ),
        SpecSurface::Cli => {
            let cli_cmd = match active_query {
                Some(q) if !q.is_empty() => format!("`animatix spec \"{q}\" --full`"),
                _ => format!("`animatix spec {slug} <keyword>` or `animatix spec {slug} --full`"),
            };
            format!(
                "\n\n[truncated at {max_bytes} bytes; narrow with {cli_cmd} or outline via `animatix spec --list {slug}`{sections_hint}]"
            )
        },
    };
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

/// Extract candidate identifiers and topic names from embedded specs for zero-dep typo recovery.
fn collect_suggestion_vocabulary() -> Vec<String> {
    let mut vocab: Vec<String> = Vec::new();
    let mut push_unique = |term: &str| {
        if term.len() >= 3
            && term.len() <= 32
            && !vocab.iter().any(|existing| existing.eq_ignore_ascii_case(term))
        {
            vocab.push(term.to_string());
        }
    };

    for slug in topic_slugs() {
        push_unique(slug);
    }
    for alias in ["std/layout", "std/diagram", "std/media", "std/fx"] {
        push_unique(alias);
    }

    for topic in SPEC_TOPICS {
        let clean = strip_html_comments(topic.content);
        for line in clean.lines() {
            let mut rest = line;
            while let Some(open) = rest.find('`') {
                let after_open = &rest[open + 1..];
                let Some(close) = after_open.find('`') else {
                    break;
                };
                let span = &after_open[..close];
                if span.starts_with("cargo ") || span.starts_with("animatix ") {
                    rest = &after_open[close + 1..];
                    continue;
                }
                let head = span.split(['(', ':', ' ', ',']).next().unwrap_or("").trim_matches(
                    |c: char| !c.is_ascii_alphanumeric() && c != '_' && c != '/' && c != '-',
                );
                if !head.is_empty()
                    && head
                        .bytes()
                        .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'/' || b == b'-')
                {
                    push_unique(head);
                }
                rest = &after_open[close + 1..];
            }
        }
    }
    vocab
}

fn edit_distance(a: &str, b: &str) -> usize {
    let a_bytes = a.as_bytes();
    let b_bytes = b.as_bytes();
    let mut prev: Vec<usize> = (0..=b_bytes.len()).collect();
    let mut curr = vec![0usize; b_bytes.len() + 1];
    for (i, &ca) in a_bytes.iter().enumerate() {
        curr[0] = i + 1;
        for (j, &cb) in b_bytes.iter().enumerate() {
            let cost = usize::from(!ca.eq_ignore_ascii_case(&cb));
            curr[j + 1] = (prev[j + 1] + 1).min(curr[j] + 1).min(prev[j] + cost);
        }
        std::mem::swap(&mut prev, &mut curr);
    }
    prev[b_bytes.len()]
}

fn suggest_similar_terms(query: &str) -> Vec<String> {
    let q = query.trim();
    if q.len() < 3 || q.len() > 32 {
        return Vec::new();
    }
    let q_lower = q.to_ascii_lowercase();
    let max_dist = (q.len() / 3).clamp(2, 4);
    let mut scored: Vec<(usize, String)> = Vec::new();
    for candidate in collect_suggestion_vocabulary() {
        if candidate.len().abs_diff(q.len()) > max_dist {
            continue;
        }
        let dist = edit_distance(&q_lower, &candidate);
        if dist > 0 && dist <= max_dist {
            scored.push((dist, candidate));
        }
    }
    scored.sort_by(|a, b| {
        a.0.cmp(&b.0)
            .then_with(|| a.1.len().cmp(&b.1.len()))
            .then_with(|| a.1.cmp(&b.1))
    });
    scored.into_iter().take(3).map(|(_, s)| s).collect()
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
        assert!(fallback.contains("[topic: stdlib]") || fallback.contains("[topic: syntax-card]"));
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

    #[test]
    fn fence_aware_parser_ignores_animatix_cues_and_chapters_inside_fences() {
        let card = strip_html_comments(find_topic("syntax-card").unwrap().content);
        let parsed = parse_markdown_lines(&card);
        for pl in parsed {
            if let Some(level) = pl.heading_level {
                let title = pl.text[level..].trim();
                assert!(
                    !title.starts_with("0s") && title != "Intro" && title != "Outro",
                    "fenced Animatix cue/scene mistaken for Markdown heading: {:?}",
                    pl.text
                );
            }
        }
    }

    #[test]
    fn cli_query_routes_symbols_modules_or_branches_and_disambiguates_multiword() {
        // Direct symbol search ranks component definition first.
        let backdrop =
            query_spec_cli(&["Backdrop".into()], None, false, false).expect("Backdrop query");
        let comp_pos = backdrop.find("[topic: components]").expect("components hit");
        if let Some(card_pos) = backdrop.find("[topic: syntax-card]") {
            assert!(comp_pos < card_pos, "definition in components should rank before syntax-card");
        }

        // `std/fx` module shortcut routes directly to `std/fx` section.
        let stdfx = query_spec_cli(&["std/fx".into()], None, false, false).expect("std/fx query");
        assert!(stdfx.contains("Atmosphere"));
        assert!(stdfx.contains("Backdrop"));

        // Multi-word `color opacity` must NOT treat `color` as topic-only scope dropping `color`.
        let color_op = query_spec_cli(&["color".into(), "opacity".into()], None, false, false)
            .expect("color opacity query");
        assert!(color_op.to_ascii_lowercase().contains("opacity"));

        // Pipe OR-alternation compares two symbols cleanly.
        let or_query =
            query_spec_cli(&["wipe_in | reveal_in".into()], None, false, false).expect("OR query");
        assert!(or_query.contains("wipe_in"));
        assert!(or_query.contains("reveal_in"));

        // `--full` disables the 12 KiB truncation cap.
        let full_props =
            query_spec_cli(&["properties".into()], None, false, true).expect("full properties");
        assert!(full_props.len() > MAX_SPEC_RESPONSE_BYTES);
        assert!(!full_props.contains("[truncated at"));

        // `properties 3d` matches PascalCase `Box3D` / `Mesh3D` suffix lines, while rejecting `13d`.
        assert!(line_matches_token("- `bevel`: `num` [as] — box3d, extrude", "3d"));
        assert!(!line_matches_token("seed 13d value", "3d"));
        let props_3d =
            query_spec_cli(&["properties".into(), "3d".into()], None, false, false).unwrap();
        assert!(props_3d.contains("Box3D"));

        // Suggestion vocabulary strips HTML comment banners (`cargo` is not suggested).
        assert!(!collect_suggestion_vocabulary().iter().any(|v| v == "cargo"));

        // Typo recovery suggests `Backdrop` for `Bdckdrop`.
        let err = query_spec_cli(&["Bdckdrop".into()], None, false, false).unwrap_err();
        assert!(err.contains("Did you mean:") && err.contains("Backdrop"), "got: {err}");
    }

    #[test]
    fn mcp_lookup_soft_routes_symbol_in_topic_parameter() {
        let out = lookup_spec_mcp("Backdrop", None).expect("MCP soft-route Backdrop");
        assert!(out.contains("Backdrop("));
        let mod_out = lookup_spec_mcp("std/diagram", None).expect("MCP soft-route std/diagram");
        assert!(mod_out.contains("CalloutCard"));
    }
}
