//! Validate fetched transcripts before resolving the final font closure.

use std::collections::HashSet;

use super::PreparedProgram;

impl PreparedProgram {
    /// Enrich this immutable source snapshot without parsing or building it again.
    /// Every declared transcript must be present, including audio-only transcripts
    /// needed by speech anchors. Only displayable cues contribute font demands.
    pub fn with_transcript_sources(&self, sources: &[(String, String)]) -> Result<Self, String> {
        let mut prepared = self.clone();
        let mut seen = HashSet::new();
        for (id, source) in sources {
            if !seen.insert(id.as_str()) {
                return Err(format!("duplicate transcript resource: {id}"));
            }
            let asset = self.analysis.assets.iter().find(|asset| {
                asset.id == *id && matches!(asset.kind.as_str(), "text" | "source-text")
            });
            let Some(asset) = asset else {
                return Err(format!("transcript is outside this prepared snapshot: {id}"));
            };
            if asset.kind == "source-text" {
                if asset.id.ends_with(".ftl") {
                    for line in source.lines() {
                        if !line.trim().starts_with('#') {
                            prepared.analysis.fonts.text.push_str(line);
                            prepared.analysis.fonts.text.push('\n');
                        }
                    }
                } else {
                    prepared.analysis.fonts.text.push_str(source);
                    prepared.analysis.fonts.text.push('\n');
                }
                continue;
            }
            let transcript = animatix::renderer::text::transcript::parse_transcript_auto(source)
                .map_err(|error| format!("invalid transcript '{id}': {error}"))?;
            if self.analysis.fonts.transcript_ids.contains(id) {
                for segment in transcript.segments {
                    prepared.analysis.fonts.text.push_str(&segment.text);
                    prepared.analysis.fonts.text.push('\n');
                    for word in segment.words {
                        prepared.analysis.fonts.text.push_str(&word.word);
                        prepared.analysis.fonts.text.push('\n');
                    }
                }
            }
        }
        for asset in self
            .analysis
            .assets
            .iter()
            .filter(|asset| matches!(asset.kind.as_str(), "text" | "source-text"))
        {
            if !seen.contains(asset.id.as_str()) {
                return Err(format!("transcript resource was not prepared: {}", asset.id));
            }
        }
        Ok(prepared)
    }
}

#[cfg(test)]
mod tests {
    use super::super::prepare_document;

    const VTT: &str = "WEBVTT\n\n00:00.000 --> 00:01.000\n中文 subtitle\n";

    #[test]
    fn vector_tuple_loop_bindings_prepare_the_same_resources_as_the_builder() {
        let source = r#"
#0.1s
for (x, y), i in {(1, 2), (3, 4)} {
  icon[i]: Svg, source: format("point-{}-{}.svg", x, y)
  label[i]: Text, text: format("{} {}", x, y)
}
"#;
        let prepared = prepare_document(source, &[], &[], None);
        assert!(prepared.analysis.ok, "{:?}", prepared.analysis.diagnostics);
        assert_eq!(prepared.analysis.assets.len(), 2);
        for url in ["point-1-2.svg", "point-3-4.svg"] {
            assert!(
                prepared
                    .analysis
                    .assets
                    .iter()
                    .any(|asset| asset.url == url && asset.kind == "svg")
            );
        }
        assert!(prepared.analysis.fonts.text.contains("1 2"));
        assert!(prepared.analysis.fonts.text.contains("3 4"));
        assert!(!prepared.analysis.fonts.dynamic);
    }

    #[test]
    fn inline_palette_loops_resolve_theme_color_values_and_derived_resource_urls() {
        let source = r#"
config { theme: "paper", appearance: dark }
#0.1s
row: Row {
  for color, i in {theme.color.accent, theme.color.ink} {
    icon[i]: Svg, source: format("swatch-{}.svg", color)
  }
}
"#;
        let prepared = prepare_document(source, &[], &[], None);
        assert!(prepared.analysis.ok, "{:?}", prepared.analysis.diagnostics);
        assert_eq!(prepared.analysis.assets.len(), 2);
        assert!(prepared.analysis.assets.iter().all(|asset| asset.kind == "svg"));
        assert!(prepared.analysis.assets.iter().all(|asset| asset.url.starts_with("swatch-#")));
        assert_ne!(prepared.analysis.assets[0].url, prepared.analysis.assets[1].url);
    }

    #[test]
    fn fetched_caption_cues_extend_fonts_without_changing_the_source_snapshot() {
        let source = "let track = \"./words.data\"\n#0.1s\nsubs: Captions, transcript: track\n";
        let original =
            prepare_document(source, &[], &[], Some("https://host.test/scenes/main.amx"));
        assert!(original.analysis.ok, "{:?}", original.analysis.diagnostics);
        let id = "https://host.test/scenes/words.data".to_string();
        assert!(
            original
                .analysis
                .assets
                .iter()
                .any(|asset| asset.id == id && asset.kind == "text")
        );
        let prepared = original.with_transcript_sources(&[(id, VTT.into())]).unwrap();
        assert!(prepared.analysis.fonts.text.contains("中文 subtitle"));
        assert!(!original.analysis.fonts.text.contains("中文"));
        assert!(!prepared.analysis.fonts.dynamic);
    }

    #[test]
    fn prepared_project_text_and_font_assets_are_reusable() {
        use animatix::renderer::text::FontContext;
        use animatix::timeline::{BuildQuality, assets::AssetCache};
        use std::sync::Arc;

        let source = r#"
config { font_files: {"overlay.ttf"} }
#0s
code: Code, source: "snippet.rs", diff_file: "next.rs", line_numbers: true
formula: Math, text: "y = @x{x}^2"
"#;
        let url = "https://host.test/project/main.amx";
        let prepared = prepare_document(source, &[], &[], Some(url));
        assert!(prepared.analysis.ok, "{:?}", prepared.analysis.diagnostics);
        assert_eq!(prepared.analysis.assets.len(), 3, "{:?}", prepared.analysis.assets);
        let id = |file| format!("https://host.test/project/{file}");
        let sources = [
            (id("snippet.rs"), "let text = \"字幕\";".into()),
            (id("next.rs"), "let next = \"比较\";".into()),
        ];
        let prepared = prepared.with_transcript_sources(&sources).unwrap();
        assert!(prepared.analysis.fonts.text.contains("字幕"));
        let mut assets = AssetCache::new();
        for (id, source) in sources {
            assets.insert_text_source(&id, source);
        }
        assets.insert_font_file(
            &id("overlay.ttf"),
            &include_bytes!("../../../animatix-text/assets/fonts/DejaVuSansMono.ttf")[..],
        );
        let built = crate::host::build_prepared(
            &prepared,
            Arc::new(FontContext::new()),
            BuildQuality::Production,
            Some(Arc::new(assets)),
        );
        assert!(built.result.ok, "{:?}", built.result.diagnostics);
    }

    #[test]
    fn audio_only_transcripts_do_not_request_fonts_but_caption_sources_do() {
        let audio = "#0.1s\nvoice: Audio, source: \"voice.mp3\", transcript: \"words.vtt\"\n";
        let audio_only = prepare_document(audio, &[], &[], None);
        let prepared =
            audio_only.with_transcript_sources(&[("words.vtt".into(), VTT.into())]).unwrap();
        assert!(prepared.analysis.fonts.text.is_empty());
        assert!(prepared.analysis.fonts.families.is_empty());
        let source = format!("{audio}\nsubs: Captions, source: \"voice\"\n");
        let captions = prepare_document(&source, &[], &[], None);
        let prepared =
            captions.with_transcript_sources(&[("words.vtt".into(), VTT.into())]).unwrap();
        assert!(prepared.analysis.fonts.text.contains("中文"));
    }

    #[test]
    fn array_actor_labels_keep_caption_and_svg_resource_kinds_aligned() {
        let captions = r#"
let tracks = {"first.vtt", "second.vtt"}
#0.1s
for track, i in tracks {
  voice[i]: Audio, source: "voice.mp3", transcript: track
}
subs: Captions, source: "voice__0"
"#;
        let prepared = prepare_document(captions, &[], &[], None);
        assert!(prepared.analysis.ok, "{:?}", prepared.analysis.diagnostics);
        assert_eq!(prepared.analysis.fonts.transcript_ids, ["first.vtt"]);
        let prepared = prepared
            .with_transcript_sources(&[
                ("first.vtt".into(), VTT.into()),
                ("second.vtt".into(), "WEBVTT\n\n00:00.000 --> 00:01.000\nsecond 中文\n".into()),
            ])
            .unwrap();
        assert!(prepared.analysis.fonts.text.contains("中文 subtitle"));
        assert!(!prepared.analysis.fonts.text.contains("second 中文"));

        let svg = r#"
let urls = {"first.svg", "second.svg"}
#0.1s
for url, i in urls {
  icon[i]: Svg, source: url
}
icon[0].source = "replacement.svg"
"#;
        let prepared = prepare_document(svg, &[], &[], None);
        assert!(prepared.analysis.ok, "{:?}", prepared.analysis.diagnostics);
        assert_eq!(
            prepared
                .analysis
                .assets
                .iter()
                .map(|asset| asset.kind.as_str())
                .collect::<Vec<_>>(),
            ["svg", "svg", "svg"]
        );

        let nested_svg = r#"
#0.1s
group: Group {
  svgChild: Svg
}
group.svgChild.source = "nested.svg"
"#;
        let prepared = prepare_document(nested_svg, &[], &[], None);
        assert!(prepared.analysis.ok, "{:?}", prepared.analysis.diagnostics);
        assert_eq!(prepared.analysis.assets.len(), 1);
        assert_eq!(prepared.analysis.assets[0].kind, "svg");
    }

    #[test]
    fn known_branches_only_collect_selected_font_and_resource_requirements() {
        let conditional = r#"
let choose_math = false
#0.1s
if choose_math {
  math: Math, text: "\"中文\""
  unused: Image, source: unresolved_url
} else {
  label: Text, text: "English"
}
"#;
        let prepared = prepare_document(conditional, &[], &[], None);
        assert!(prepared.analysis.ok, "{:?}", prepared.analysis.diagnostics);
        assert!(prepared.analysis.fonts.text.contains("English"));
        assert!(!prepared.analysis.fonts.text.contains("中文"));
        assert!(prepared.analysis.assets.is_empty());
        assert_eq!(prepared.analysis.required_features, 0);

        for source in [
            r#"
let choice = (1, 2)
#0.1s
match choice {
  (1, 2) => {
    icon: Svg, source: "tuple.svg"
  }
  _ => {
    pic: Image, source: unresolved_url
  }
}
"#,
            r#"
let choice = 2
#0.1s
match choice {
  1..=3 => {
    icon: Svg, source: "range.svg"
  }
  _ => {
    pic: Image, source: unresolved_url
  }
}
"#,
        ] {
            let prepared = prepare_document(source, &[], &[], None);
            assert!(prepared.analysis.ok, "{:?}", prepared.analysis.diagnostics);
            assert_eq!(prepared.analysis.assets.len(), 1);
            assert_eq!(prepared.analysis.assets[0].kind, "svg");
            assert_eq!(prepared.analysis.required_features, 1 << 2);
        }
    }

    #[test]
    fn inline_row_loop_binds_values_for_static_text_and_resource_closure() {
        let source = r#"
let urls = {"first.svg", "second.svg"}
#0.1s
row: Row {
  for url, i in urls {
    icon[i]: Svg, source: url
    label[i]: Text, text: url
  }
}
"#;
        let prepared = prepare_document(source, &[], &[], None);
        assert!(prepared.analysis.ok, "{:?}", prepared.analysis.diagnostics);
        assert!(!prepared.analysis.fonts.dynamic);
        assert!(prepared.analysis.fonts.text.contains("first.svg"));
        assert!(prepared.analysis.fonts.text.contains("second.svg"));
        assert_eq!(
            prepared
                .analysis
                .assets
                .iter()
                .map(|asset| (asset.id.as_str(), asset.kind.as_str()))
                .collect::<Vec<_>>(),
            [("first.svg", "svg"), ("second.svg", "svg")]
        );
    }

    #[test]
    fn unknown_condition_conservatively_collects_possible_text_without_forcing_dynamic_fonts() {
        let source = r#"
#0.1s
gate: Rect
if gate.opacity > 0 {
  positive: Rect
} else {
  negative: Rect
}
"#;
        let prepared = prepare_document(source, &[], &[], None);
        assert!(prepared.analysis.ok, "{:?}", prepared.analysis.diagnostics);
        assert!(prepared.analysis.fonts.text.is_empty());
        assert!(prepared.analysis.fonts.families.is_empty());
        assert!(!prepared.analysis.fonts.dynamic);

        let source = r#"
#0.1s
gate: Rect
if gate.opacity > 0 {
  positive: Text, text: "First English"
} else {
  negative: Text, text: "Second English"
}
"#;
        let prepared = prepare_document(source, &[], &[], None);
        assert!(prepared.analysis.ok, "{:?}", prepared.analysis.diagnostics);
        assert!(prepared.analysis.fonts.text.contains("First English"));
        assert!(prepared.analysis.fonts.text.contains("Second English"));
        assert!(!prepared.analysis.fonts.dynamic);
    }

    #[test]
    fn invalid_missing_and_unrelated_transcripts_fail_preparation() {
        let prepared =
            prepare_document("#0.1s\nsubs: Captions, transcript: \"words.vtt\"\n", &[], &[], None);
        assert!(prepared.with_transcript_sources(&[]).is_err());
        assert!(
            prepared
                .with_transcript_sources(&[("words.vtt".into(), "<html>bad</html>".into())])
                .is_err()
        );
        assert!(prepared.with_transcript_sources(&[("other.vtt".into(), VTT.into())]).is_err());
        let input = ("words.vtt".into(), VTT.into());
        assert!(prepared.with_transcript_sources(&[input.clone(), input]).is_err());
    }

    #[test]
    fn project_text_resources_use_entry_directory_on_both_hosts() {
        use animatix::{
            composition::BuildTarget,
            renderer::text::FontContext,
            timeline::{BuildOptions, BuildQuality, assets::AssetCache},
        };
        use animatix_syntax::module::ModuleGraph;
        use std::{
            path::{Path, PathBuf},
            sync::Arc,
        };

        let root = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../animatix/tests/fixtures/project-resource-origin")
            .canonicalize()
            .unwrap();
        let entry = root.join("main.amx");
        let source = std::fs::read_to_string(&entry).unwrap();
        let module = "parts/reader.amx";
        let sources = ["snippet.rs", "next.rs", "old.rs"];
        let modules =
            [(PathBuf::from(module), std::fs::read_to_string(root.join(module)).unwrap())];
        let base = "https://example.test/project";
        let prepared = crate::host::prepare_document(
            &source,
            &modules,
            &[],
            Some(&format!("{base}/entry.amx")),
        );
        assert!(prepared.analysis.ok, "{:?}", prepared.analysis.diagnostics);
        let mut assets = AssetCache::new();
        let mut payloads = Vec::new();
        for file in sources {
            let id = format!("{base}/{file}");
            let text = std::fs::read_to_string(root.join(file)).unwrap();
            assert!(
                prepared
                    .analysis
                    .assets
                    .iter()
                    .any(|asset| asset.id == id && asset.kind == "source-text"),
                "{:?}",
                prepared.analysis.assets
            );
            assets.insert_text_source(&id, text.clone());
            payloads.push((id, text));
        }
        assert_eq!(prepared.analysis.assets.len(), sources.len());
        let prepared = prepared.with_transcript_sources(&payloads).unwrap();
        let web = crate::host::build_prepared(
            &prepared,
            Arc::new(FontContext::new()),
            BuildQuality::Production,
            Some(Arc::new(assets)),
        );
        assert!(web.result.ok, "{:?}", web.result.diagnostics);
        let Some(BuildTarget::SingleScene(web)) = web.target else {
            panic!("expected timeline");
        };

        let (raw, mapped) =
            animatix::resource_paths::load(&mut ModuleGraph::new(), &entry, None, None).unwrap();
        let program = mapped.unwrap_or(raw);
        let expanded = program.expand_components().unwrap();
        let native = BuildTarget::build_with_options(
            &expanded.statements,
            &program.namespaces,
            Some(&entry),
            BuildOptions::default()
                .with_function_context(&program.function_context)
                .with_expanded(&expanded),
        );
        assert!(native.diagnostics.iter().all(|d| !d.is_error()), "{:?}", native.diagnostics);
        let BuildTarget::SingleScene(native) = native.output else {
            panic!("expected timeline");
        };

        let web_usage: std::collections::HashMap<_, _> = web.asset_usage().collect();
        let native_usage: std::collections::HashMap<_, _> = native.asset_usage().collect();
        for file in sources {
            let web_key = format!("{base}/{file}");
            let native_key = root.join(file).to_string_lossy().into_owned();
            assert_eq!(web_usage.get(&web_key), native_usage.get(&native_key), "{file}");
            assert!(web_usage.contains_key(&web_key), "{file} missing from actual build");
        }
    }
}
