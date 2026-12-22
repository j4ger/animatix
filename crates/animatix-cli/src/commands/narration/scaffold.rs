//! Markdown script scaffolding (`animatix init --from <script.md>`):
//! parses a Markdown storyboard script (`# SceneName` headings + spoken lines
//! with optional `[marker]` word anchors) and generates `chapters/<scene>.json`
//! manifests plus a multi-scene `main.amx` skeleton wired with `Audio` and
//! `#voice@marker` cues.

use std::path::Path;

use serde::Serialize;

#[derive(Debug, Clone, Serialize)]
pub struct ScaffoldSentence {
    pub id: String,
    pub text: String,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub markers: Vec<ScaffoldMarker>,
}

#[derive(Debug, Clone, Serialize)]
pub struct ScaffoldMarker {
    pub name: String,
    pub word: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct ScaffoldScene {
    pub name: String,
    pub slug: String,
    pub sentences: Vec<ScaffoldSentence>,
}

#[derive(Debug, Clone, Serialize)]
struct ChapterManifestOut<'a> {
    chapter: &'a str,
    sentences: &'a [ScaffoldSentence],
}

/// Generate `chapters/<scene>.json` manifests and `main.amx` inside `output_dir`,
/// optionally setting the initial `theme` and `appearance` in the root `config` block.
pub fn scaffold_project(
    script_path: &Path,
    output_dir: &Path,
    theme: Option<&str>,
    appearance: Option<&str>,
) -> Result<usize, String> {
    let raw = std::fs::read_to_string(script_path)
        .map_err(|e| format!("cannot read {}: {e}", script_path.display()))?;
    let scenes = parse_script(&raw);
    if scenes.is_empty() {
        return Err(format!("no `# SceneName` sections found in {}", script_path.display()));
    }

    let chapters_dir = output_dir.join("chapters");
    std::fs::create_dir_all(&chapters_dir)
        .map_err(|e| format!("cannot create {}: {e}", chapters_dir.display()))?;

    for scene in &scenes {
        let manifest_path = chapters_dir.join(format!("{}.json", scene.slug));
        let manifest = ChapterManifestOut {
            chapter: &scene.slug,
            sentences: &scene.sentences,
        };
        let json = serde_json::to_string_pretty(&manifest)
            .map_err(|e| format!("failed to encode manifest for '{}': {e}", scene.name))?;
        std::fs::write(&manifest_path, format!("{json}\n"))
            .map_err(|e| format!("cannot write {}: {e}", manifest_path.display()))?;
    }

    if let Some(app) = appearance
        && !matches!(app, "dark" | "light" | "auto")
    {
        return Err(format!("invalid appearance '{app}': expected one of dark, light, auto"));
    }

    let main_amx = render_main_amx(&scenes, theme, appearance);
    let main_path = output_dir.join("main.amx");
    std::fs::write(&main_path, main_amx)
        .map_err(|e| format!("cannot write {}: {e}", main_path.display()))?;

    Ok(scenes.len())
}

/// Parse `# SceneName` headings and spoken lines (paragraphs or `- `/`* ` bullets)
/// containing optional `[marker]` word anchors.
pub fn parse_script(markdown: &str) -> Vec<ScaffoldScene> {
    let mut scenes: Vec<ScaffoldScene> = Vec::new();
    let mut current: Option<ScaffoldScene> = None;

    for raw_line in markdown.lines() {
        let line = raw_line.trim();
        if line.is_empty() {
            continue;
        }
        if let Some(heading) = line.strip_prefix("# ") {
            if let Some(scene) = current.take() {
                scenes.push(scene);
            }
            let name = heading.trim().to_string();
            let slug = slugify(&name);
            current = Some(ScaffoldScene {
                name,
                slug,
                sentences: Vec::new(),
            });
            continue;
        }
        if line.starts_with("<!--") || line.starts_with("##") {
            continue;
        }
        let spoken = line
            .strip_prefix("- ")
            .or_else(|| line.strip_prefix("* "))
            .unwrap_or(line)
            .trim();
        if spoken.is_empty() {
            continue;
        }
        let Some(scene) = current.as_mut() else {
            continue;
        };
        let (clean_text, markers) = extract_markers(spoken);
        let id = format!("s{:02}", scene.sentences.len() + 1);
        scene.sentences.push(ScaffoldSentence {
            id,
            text: clean_text,
            markers,
        });
    }
    if let Some(scene) = current {
        scenes.push(scene);
    }
    scenes
}

/// Extract inline `[marker]` anchors attached to the word immediately following each marker.
fn extract_markers(input: &str) -> (String, Vec<ScaffoldMarker>) {
    let mut clean = String::with_capacity(input.len());
    let mut markers = Vec::new();
    let mut rest = input;

    while let Some(open) = rest.find('[') {
        clean.push_str(&rest[..open]);
        let after_open = &rest[open + 1..];
        let Some(close) = after_open.find(']') else {
            clean.push_str(&rest[open..]);
            rest = "";
            break;
        };
        let marker_name = after_open[..close].trim().to_string();
        let after_close = &after_open[close + 1..];
        if !marker_name.is_empty() {
            let next_word = after_close
                .split_whitespace()
                .next()
                .unwrap_or("")
                .trim_matches(|c: char| !c.is_alphanumeric() && c != '_' && c != '-')
                .to_string();
            markers.push(ScaffoldMarker {
                name: marker_name,
                word: next_word,
            });
        }
        rest = after_close;
    }
    clean.push_str(rest);
    let normalized = clean.split_whitespace().collect::<Vec<_>>().join(" ");
    (normalized, markers)
}

fn render_main_amx(
    scenes: &[ScaffoldScene],
    theme: Option<&str>,
    appearance: Option<&str>,
) -> String {
    let mut out = String::new();
    out.push_str("import \"std/layout\"\n\n");

    let resolved_theme = theme.unwrap_or("chalk");
    let mut config_fields = vec![format!("theme: \"{}\"", escape_amx_string(resolved_theme))];
    if let Some(app) = appearance {
        config_fields.push(format!("appearance: {app}"));
    }
    config_fields.push("canvas: (1280, 720)".to_string());
    out.push_str(&format!("config {{ {} }}\n\n", config_fields.join(", ")));

    for (idx, scene) in scenes.iter().enumerate() {
        let est_duration = (scene.sentences.len() as f64 * 3.0).max(3.0);
        out.push_str(&format!("# {}\n", scene.name));
        out.push_str(&format!("config {{ duration: {est_duration:.1} }}\n"));
        out.push_str("#0s\n");
        out.push_str(&format!(
            "  voice: Audio, source: \"chapters/{}.wav\", transcript: \"chapters/{}.speech.json\"\n",
            scene.slug, scene.slug
        ));
        out.push_str(&format!(
            "  frame_{}: Frame, eyebrow: \"CHAPTER {}\", title: \"{}\" {{\n",
            scene.slug,
            idx + 1,
            escape_amx_string(&scene.name)
        ));
        out.push_str("    @main {\n");
        out.push_str(&format!(
            "      note_{}: Text(\"{}\"), role: roles::body, text_max_width: safe_width() * 0.85\n",
            scene.slug,
            escape_amx_string(
                scene.sentences.first().map(|s| s.text.as_str()).unwrap_or(&scene.name)
            )
        ));
        out.push_str("    }\n");
        out.push_str("    @footer {\n");
        out.push_str(&format!(
            "      subs_{}: Captions, source: \"voice\", text_max_width: safe_width(), max_lines: 2\n",
            scene.slug
        ));
        out.push_str("    }\n");
        out.push_str("  }\n");

        for sentence in &scene.sentences {
            for marker in &sentence.markers {
                out.push_str(&format!("#voice@{}\n", marker.name));
                out.push_str(&format!(
                    "  // TODO: animate beat for '{}' (word: '{}')\n",
                    marker.name, marker.word
                ));
            }
        }

        if let Some(next) = scenes.get(idx + 1) {
            out.push_str(&format!("play {} [fade, 350ms]\n", next.name));
        }
        out.push('\n');
    }
    out
}

fn slugify(name: &str) -> String {
    let mut out = String::new();
    let mut prev_underscore = false;
    for ch in name.chars() {
        if ch.is_ascii_alphanumeric() {
            out.push(ch.to_ascii_lowercase());
            prev_underscore = false;
        } else if !prev_underscore && !out.is_empty() {
            out.push('_');
            prev_underscore = true;
        }
    }
    let trimmed = out.trim_end_matches('_');
    if trimmed.is_empty() {
        "scene".to_string()
    } else {
        trimmed.to_string()
    }
}

fn escape_amx_string(s: &str) -> String {
    s.replace('\\', "\\\\").replace('"', "\\\"")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_headings_bullets_and_markers() {
        let md = r#"
# Intro
- Welcome to [launch] Animatix.
- Fast [render] pipelines.

# Outro
Thanks for watching.
"#;
        let scenes = parse_script(md);
        assert_eq!(scenes.len(), 2);
        assert_eq!(scenes[0].slug, "intro");
        assert_eq!(scenes[0].sentences.len(), 2);
        assert_eq!(scenes[0].sentences[0].text, "Welcome to Animatix.");
        assert_eq!(scenes[0].sentences[0].markers[0].name, "launch");
        assert_eq!(scenes[0].sentences[0].markers[0].word, "Animatix");
        let amx = render_main_amx(&scenes, Some("paper"), Some("light"));
        assert!(
            amx.contains("config { theme: \"paper\", appearance: light, canvas: (1280, 720) }")
        );
        assert!(amx.contains("voice: Audio, source: \"chapters/intro.wav\""));
        assert!(amx.contains("subs_intro: Captions, source: \"voice\""));
        assert!(amx.contains("#voice@launch"));
        assert!(amx.contains("play Outro [fade, 350ms]"));
    }
}
