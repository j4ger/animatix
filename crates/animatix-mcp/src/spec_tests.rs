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
    let props_3d = query_spec_cli(&["properties".into(), "3d".into()], None, false, false).unwrap();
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
