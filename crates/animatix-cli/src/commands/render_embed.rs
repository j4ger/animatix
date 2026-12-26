use std::path::{Component, Path, PathBuf};

use animatix::composition::BuildTarget;
use animatix::timeline::SubtitleTrack;
use serde::Serialize;
use tracing::info;

use crate::build::{BuildOverrides, load_and_build_for_export};
use crate::io_paths::emit_summary;

pub const DEFAULT_SDK_URL: &str = "https://amx.j4ger.dev/runtime/amx-player.js";

/// Resolved options for HTML `<amx-player>` embed generation.
pub struct EmbedOptions {
    pub input: PathBuf,
    pub output: PathBuf,
    pub overrides: BuildOverrides,
    pub theme: Option<String>,
    pub appearance: Option<String>,
    pub src_url: Option<String>,
    pub sdk_url: String,
    pub title: Option<String>,
    pub gif: Option<String>,
    pub poster: Option<String>,
    pub no_auto_theme: bool,
    pub no_cues: bool,
    pub no_loop: bool,
    pub no_subtitles: bool,
}

#[derive(Serialize)]
struct EmbedSubtitleCueJson {
    start_s: f64,
    end_s: f64,
    text: String,
}

#[derive(Serialize)]
struct EmbedSubtitleTrackJson {
    label: String,
    language: Option<String>,
    cues: Vec<EmbedSubtitleCueJson>,
}

impl From<&SubtitleTrack> for EmbedSubtitleTrackJson {
    fn from(track: &SubtitleTrack) -> Self {
        Self {
            label: track.label.clone(),
            language: track.language.clone(),
            cues: track
                .cues
                .iter()
                .map(|c| EmbedSubtitleCueJson {
                    start_s: c.start_s,
                    end_s: c.end_s,
                    text: c.text.clone(),
                })
                .collect(),
        }
    }
}

pub fn run_embed(args: EmbedOptions) {
    let target = load_and_build_for_export(&args.input, &args.overrides);

    let output_path = args.output;
    if let Some(parent) = output_path.parent().filter(|p| !p.as_os_str().is_empty())
        && let Err(err) = std::fs::create_dir_all(parent)
    {
        eprintln!("error: failed to create output directory '{}': {err}", parent.display());
        std::process::exit(1);
    }

    let (width, height) = target_dimensions(&target);
    let aspect = format_aspect(width, height);
    let src_url = args.src_url.unwrap_or_else(|| relative_href(&output_path, &args.input));
    let title = args.title.unwrap_or_else(|| {
        args.input
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("Animatix figure")
            .replace(['_', '-'], " ")
    });
    let fallback_media = args.gif.as_deref().or(args.poster.as_deref());
    let subtitle_tracks = if args.no_subtitles {
        Vec::new()
    } else {
        target.subtitle_tracks()
    };
    let html = render_embed_html(&EmbedHtmlSpec {
        title: &title,
        src_url: &src_url,
        sdk_url: &args.sdk_url,
        aspect: &aspect,
        fallback_media,
        theme: args.theme.as_deref(),
        appearance: args.appearance.as_deref(),
        auto_theme: !args.no_auto_theme,
        show_cues: !args.no_cues,
        loop_playback: !args.no_loop,
        subtitle_tracks: &subtitle_tracks,
    });

    if let Err(err) = std::fs::write(&output_path, html) {
        eprintln!("error: failed to write '{}': {err}", output_path.display());
        std::process::exit(1);
    }

    info!("Wrote interactive article embed to {}", output_path.display());
    emit_summary(format!(
        "Wrote interactive embed: {} (src: {}, aspect: {}, fallback: {})",
        output_path.display(),
        src_url,
        aspect,
        fallback_media.unwrap_or("none")
    ));
}

struct EmbedHtmlSpec<'a> {
    title: &'a str,
    src_url: &'a str,
    sdk_url: &'a str,
    aspect: &'a str,
    fallback_media: Option<&'a str>,
    theme: Option<&'a str>,
    appearance: Option<&'a str>,
    auto_theme: bool,
    show_cues: bool,
    loop_playback: bool,
    subtitle_tracks: &'a [SubtitleTrack],
}

fn target_dimensions(target: &BuildTarget) -> (u32, u32) {
    let dims = target.canvas_dimensions();
    (dims.width, dims.height)
}

fn gcd(mut a: u32, mut b: u32) -> u32 {
    while b != 0 {
        let r = a % b;
        a = b;
        b = r;
    }
    a.max(1)
}

fn format_aspect(width: u32, height: u32) -> String {
    let g = gcd(width.max(1), height.max(1));
    format!("{}:{}", width.max(1) / g, height.max(1) / g)
}

fn escape_html(raw: &str) -> String {
    raw.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&#39;")
}

fn json_for_inline_script<T: serde::Serialize>(value: &T, fallback: &str) -> String {
    serde_json::to_string(value)
        .unwrap_or_else(|_| fallback.to_string())
        .replace('<', "\\u003c")
        .replace('>', "\\u003e")
        .replace('&', "\\u0026")
        .replace('\u{2028}', "\\u2028")
        .replace('\u{2029}', "\\u2029")
}

fn relative_href(output_html: &Path, target_file: &Path) -> String {
    let (resolved_output, resolved_target) =
        if output_html.is_absolute() != target_file.is_absolute() {
            match (std::path::absolute(output_html), std::path::absolute(target_file)) {
                (Ok(out), Ok(target)) => (out, target),
                _ => (output_html.to_path_buf(), target_file.to_path_buf()),
            }
        } else {
            (output_html.to_path_buf(), target_file.to_path_buf())
        };
    let base_dir = resolved_output.parent().unwrap_or_else(|| Path::new(""));
    let from = normalize_components(base_dir);
    let to = normalize_components(&resolved_target);
    let common = from.iter().zip(to.iter()).take_while(|(a, b)| a == b).count();
    let mut parts = Vec::new();
    for _ in common..from.len() {
        parts.push("..".to_string());
    }
    for comp in &to[common..] {
        parts.push(comp.clone());
    }
    if parts.is_empty() {
        ".".to_string()
    } else if parts[0] == ".." {
        parts.join("/")
    } else {
        format!("./{}", parts.join("/"))
    }
}

fn normalize_components(path: &Path) -> Vec<String> {
    let mut stack = Vec::new();
    for comp in path.components() {
        match comp {
            Component::CurDir => {},
            Component::ParentDir => {
                if stack.last().is_some_and(|s| s != "..") {
                    stack.pop();
                } else {
                    stack.push("..".to_string());
                }
            },
            Component::Normal(part) => {
                stack.push(part.to_string_lossy().into_owned());
            },
            Component::RootDir | Component::Prefix(_) => {},
        }
    }
    stack
}

fn render_subtitle_embed_sections(tracks: &[SubtitleTrack]) -> (String, String, String) {
    if tracks.is_empty() {
        return (String::new(), String::new(), String::new());
    }
    let css = concat!(
        "\n    .amx-stage { position: relative; }",
        "\n    .amx-caption-overlay {",
        "\n      position: absolute; left: 50%; bottom: 14px; transform: translateX(-50%);",
        "\n      max-width: 86%; padding: 6px 12px; border-radius: 6px;",
        "\n      background: rgba(12, 14, 20, 0.82); color: #f8fafc;",
        "\n      font-size: 15px; line-height: 1.4; text-align: center; pointer-events: none;",
        "\n      white-space: pre-line;",
        "\n    }",
        "\n    .amx-caption-overlay[hidden] { display: none; }",
        "\n    .amx-track-bar { display: flex; align-items: center; gap: 8px; margin-top: 10px; font-size: 13px; }",
        "\n    .amx-track-bar select { padding: 4px 10px; border-radius: 8px; border: 1px solid currentColor; background: transparent; color: inherit; font: inherit; }",
    )
    .to_string();

    let mut options_html = String::from("<option value=\"-1\">Off</option>");
    for (idx, track) in tracks.iter().enumerate() {
        let display = match &track.language {
            Some(lang) if !lang.eq_ignore_ascii_case(&track.label) => {
                format!("{} ({})", track.label, lang)
            },
            Some(lang) => lang.clone(),
            None => track.label.clone(),
        };
        let lang_attr = track
            .language
            .as_deref()
            .map(|l| format!(" data-srclang=\"{}\"", escape_html(l)))
            .unwrap_or_default();
        options_html.push_str(&format!(
            "<option value=\"{idx}\"{lang_attr}>{}</option>",
            escape_html(&display)
        ));
    }
    let markup = format!(
        "  <div class=\"amx-track-bar\" id=\"amx-track-bar\">\n    <label for=\"amx-subtitle-select\">Subtitles</label>\n    <select id=\"amx-subtitle-select\" aria-label=\"Subtitles\">{options_html}</select>\n  </div>\n"
    );

    let json_tracks: Vec<EmbedSubtitleTrackJson> =
        tracks.iter().map(EmbedSubtitleTrackJson::from).collect();
    let tracks_json = json_for_inline_script(&json_tracks, "[]");
    let script = format!(
        r#"
  const subtitleTracks = {tracks_json};
  const subtitleSelect = document.getElementById('amx-subtitle-select');
  const captionOverlay = document.getElementById('amx-caption-overlay');
  let activeTrackIdx = -1;
  let subtitleRaf = 0;

  const findCueAt = (cues, t) => {{
    let lo = 0, hi = cues.length;
    while (lo < hi) {{
      const mid = (lo + hi) >>> 1;
      if (cues[mid].start_s <= t) lo = mid + 1;
      else hi = mid;
    }}
    const cand = cues[lo - 1];
    return cand && t >= cand.start_s && t < cand.end_s ? cand.text : '';
  }};

  const syncSubtitleOverlay = () => {{
    if (activeTrackIdx < 0 || !subtitleTracks[activeTrackIdx]) {{
      captionOverlay.hidden = true;
      captionOverlay.textContent = '';
      subtitleRaf = 0;
      return;
    }}
    const t = typeof player.time === 'number' ? player.time : 0;
    const text = findCueAt(subtitleTracks[activeTrackIdx].cues, t);
    if (text) {{
      if (captionOverlay.textContent !== text) captionOverlay.textContent = text;
      captionOverlay.hidden = false;
    }} else {{
      captionOverlay.hidden = true;
    }}
    subtitleRaf = requestAnimationFrame(syncSubtitleOverlay);
  }};

  subtitleSelect?.addEventListener('change', () => {{
    activeTrackIdx = Number.parseInt(subtitleSelect.value, 10);
    if (subtitleRaf) cancelAnimationFrame(subtitleRaf);
    syncSubtitleOverlay();
  }});"#
    );
    (css, markup, script)
}

fn render_embed_html(spec: &EmbedHtmlSpec<'_>) -> String {
    let title = escape_html(spec.title);
    let src_url = escape_html(spec.src_url);
    let sdk_url = escape_html(spec.sdk_url);
    let aspect = escape_html(spec.aspect);
    let loop_attr = if spec.loop_playback { " loop" } else { "" };

    let noscript_block = match spec.fallback_media {
        Some(media) => {
            let escaped = escape_html(media);
            format!(
                "  <noscript>\n    <img class=\"amx-fallback\" src=\"{escaped}\" alt=\"{title}\">\n  </noscript>\n"
            )
        },
        None => String::new(),
    };

    let (sub_css, sub_bar_html, sub_script) = render_subtitle_embed_sections(spec.subtitle_tracks);
    let player_block = if spec.subtitle_tracks.is_empty() {
        format!(
            "  <amx-player id=\"amx-player\" src=\"{src_url}\" title=\"{title}\" controls{loop_attr} aspect=\"{aspect}\"></amx-player>"
        )
    } else {
        format!(
            "  <div class=\"amx-stage\">\n    <amx-player id=\"amx-player\" src=\"{src_url}\" title=\"{title}\" controls{loop_attr} aspect=\"{aspect}\"></amx-player>\n    <div class=\"amx-caption-overlay\" id=\"amx-caption-overlay\" role=\"region\" aria-live=\"polite\" hidden></div>\n  </div>"
        )
    };

    let fallback_json = json_for_inline_script(&spec.fallback_media, "null");
    let theme_json = json_for_inline_script(&spec.theme, "null");
    let appearance_json = json_for_inline_script(&spec.appearance, "null");
    let title_json = json_for_inline_script(&spec.title, "\"\"");

    format!(
        r#"<!doctype html>
<html lang="en">
<head>
  <meta charset="utf-8">
  <meta name="viewport" content="width=device-width, initial-scale=1">
  <title>{title}</title>
  <script type="module" src="{sdk_url}"></script>
  <style>
    :root {{ color-scheme: light dark; }}
    body {{ margin: 0; font-family: system-ui, -apple-system, sans-serif; }}
    .amx-article-embed {{ max-width: 960px; margin: 0 auto; padding: 12px; }}
    .amx-article-embed amx-player {{ display: block; width: 100%; border-radius: 10px; overflow: hidden; }}
    .amx-cues {{ display: flex; flex-wrap: wrap; gap: 8px; margin-top: 10px; }}
    .amx-cues[hidden] {{ display: none; }}
    .amx-cues button {{
      padding: 5px 12px; border-radius: 999px; border: 1px solid currentColor;
      background: transparent; color: inherit; font: inherit; font-size: 13px; cursor: pointer;
    }}
    .amx-cues button[aria-current="true"] {{ font-weight: 600; outline: 2px solid currentColor; }}
    .amx-fallback {{ display: block; width: 100%; height: auto; border-radius: 10px; }}{sub_css}
  </style>
</head>
<body>
<figure class="amx-article-embed" id="amx-figure">
{player_block}
{sub_bar_html}  <div class="amx-cues" id="amx-cues" hidden aria-label="Scene chapters"></div>
{noscript_block}</figure>
<script>
  const player = document.getElementById('amx-player');
  const cuesBar = document.getElementById('amx-cues');
  const figure = document.getElementById('amx-figure');
  const autoTheme = {auto_theme};
  const showCues = {show_cues};
  const activeTheme = {theme_json};
  const activeAppearance = {appearance_json};
  const fallbackMedia = {fallback_json};
  const figureTitle = {title_json};

  const applyVars = (vars) => {{
    if (typeof player.setVars === 'function') {{
      player.setVars(vars);
    }} else {{
      player.setAttribute('data-vars', JSON.stringify(vars));
    }}
  }};

  const fixedAppearance =
    activeAppearance && activeAppearance !== 'auto' ? activeAppearance : null;
  if (autoTheme && !fixedAppearance && window.matchMedia) {{
    const mq = window.matchMedia('(prefers-color-scheme: dark)');
    const applyTheme = () => {{
      const vars = activeTheme
        ? {{ theme: activeTheme, appearance: mq.matches ? 'dark' : 'light' }}
        : {{ appearance: mq.matches ? 'dark' : 'light' }};
      applyVars(vars);
    }};
    applyTheme();
    mq.addEventListener?.('change', applyTheme);
  }} else if (activeTheme || fixedAppearance) {{
    const vars = {{}};
    if (activeTheme) vars.theme = activeTheme;
    if (fixedAppearance) vars.appearance = fixedAppearance;
    applyVars(vars);
  }}

  if (showCues) {{
    const cueButtons = new Map();
    const highlight = (cue) => {{
      for (const [id, btn] of cueButtons) {{
        if (cue && cue.id === id) btn.setAttribute('aria-current', 'true');
        else btn.removeAttribute('aria-current');
      }}
    }};
    player.addEventListener('amxready', () => {{
      const cues = (player.timelineMarkers || []).filter((m) => m.kind === 'cue');
      if (!cues.length) return;
      cuesBar.innerHTML = '';
      cueButtons.clear();
      for (const cue of cues) {{
        const btn = document.createElement('button');
        btn.type = 'button';
        btn.textContent = cue.id;
        btn.addEventListener('click', () => {{
          player.pause?.();
          player.seek?.(cue.t);
        }});
        cuesBar.appendChild(btn);
        cueButtons.set(cue.id, btn);
      }}
      cuesBar.hidden = false;
      highlight(player.activeCue);
    }});
    player.addEventListener('amxcuechange', ({{ detail }}) => highlight(detail?.cue));
  }}{sub_script}

  player.addEventListener('amxerror', () => {{
    if (!fallbackMedia || figure.querySelector('img.amx-fallback')) return;
    player.hidden = true;
    cuesBar.hidden = true;
    const trackBar = document.getElementById('amx-track-bar');
    if (trackBar) trackBar.hidden = true;
    const img = document.createElement('img');
    img.className = 'amx-fallback';
    img.src = fallbackMedia;
    img.alt = figureTitle;
    figure.appendChild(img);
  }});
</script>
</body>
</html>
"#,
        auto_theme = spec.auto_theme,
        show_cues = spec.show_cues,
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use animatix::renderer::text::transcript::SubtitleCue;

    #[test]
    fn formats_standard_aspect_ratios() {
        assert_eq!(format_aspect(960, 540), "16:9");
        assert_eq!(format_aspect(1280, 720), "16:9");
        assert_eq!(format_aspect(800, 600), "4:3");
    }

    #[test]
    fn computes_relative_scene_href_from_assets_to_scenes() {
        let href = relative_href(
            Path::new("assets/fig1_embed.html"),
            Path::new("scenes/fig1_example.amx"),
        );
        assert_eq!(href, "../scenes/fig1_example.amx");

        let sibling = relative_href(Path::new("fig1.html"), Path::new("fig1.amx"));
        assert_eq!(sibling, "./fig1.amx");
    }

    #[test]
    fn renders_three_state_embed_with_cues_theme_and_fallback() {
        let html = render_embed_html(&EmbedHtmlSpec {
            title: "Bloom <Filter> & \"Bits\"",
            src_url: "../scenes/fig1.amx",
            sdk_url: DEFAULT_SDK_URL,
            aspect: "16:9",
            fallback_media: Some("./fig1.gif"),
            theme: None,
            appearance: None,
            auto_theme: true,
            show_cues: true,
            loop_playback: true,
            subtitle_tracks: &[],
        });
        assert!(html.contains("<amx-player id=\"amx-player\" src=\"../scenes/fig1.amx\""));
        assert!(html.contains("title=\"Bloom &lt;Filter&gt; &amp; &quot;Bits&quot;\""));
        assert!(html.contains("aspect=\"16:9\""));
        assert!(html.contains("<noscript>"));
        assert!(html.contains("src=\"./fig1.gif\""));
        assert!(html.contains("prefers-color-scheme: dark"));
        assert!(html.contains("amxcuechange"));
        assert!(html.contains(": { appearance: mq.matches ? 'dark' : 'light' };"));
        assert!(!html.contains("amx-subtitle-select"));
    }

    #[test]
    fn renders_selectable_subtitle_tracks_when_present() {
        let tracks = vec![
            SubtitleTrack {
                label: "en_subs".into(),
                language: Some("en".into()),
                cues: vec![SubtitleCue {
                    start_s: 0.0,
                    end_s: 1.5,
                    text: "Hello </script> world".into(),
                }],
            },
            SubtitleTrack {
                label: "zh_subs".into(),
                language: Some("zh".into()),
                cues: vec![SubtitleCue {
                    start_s: 0.0,
                    end_s: 1.5,
                    text: "你好世界".into(),
                }],
            },
        ];
        let html = render_embed_html(&EmbedHtmlSpec {
            title: "Multilingual Figure",
            src_url: "./fig1.amx",
            sdk_url: DEFAULT_SDK_URL,
            aspect: "16:9",
            fallback_media: None,
            theme: None,
            appearance: None,
            auto_theme: true,
            show_cues: true,
            loop_playback: true,
            subtitle_tracks: &tracks,
        });
        assert!(html.contains("id=\"amx-subtitle-select\""));
        assert!(html.contains("data-srclang=\"en\""));
        assert!(html.contains("data-srclang=\"zh\""));
        assert!(html.contains("id=\"amx-caption-overlay\""));
        assert!(!html.contains("Hello </script>"));
        assert!(html.contains(r"Hello \u003c/script\u003e world"));
    }

    #[test]
    fn renders_theme_appearance_switching_when_theme_is_set() {
        let html = render_embed_html(&EmbedHtmlSpec {
            title: "Paper Figure",
            src_url: "./fig1.amx",
            sdk_url: DEFAULT_SDK_URL,
            aspect: "16:9",
            fallback_media: None,
            theme: Some("paper"),
            appearance: None,
            auto_theme: true,
            show_cues: true,
            loop_playback: true,
            subtitle_tracks: &[],
        });
        assert!(html.contains("const activeTheme = \"paper\";"));
        assert!(html.contains("{ theme: activeTheme, appearance: mq.matches ? 'dark' : 'light' }"));
        assert!(!html.contains("JSON.stringify(activeTheme)"));
        assert!(!html.contains("JSON.stringify(mq.matches"));
    }

    #[test]
    fn computes_relative_scene_href_for_mixed_absolute_and_relative_paths() {
        let cwd = std::env::current_dir().expect("cwd");
        let abs_out = cwd.join("dist").join("embed.html");
        let href = relative_href(&abs_out, Path::new("scenes/fig1.amx"));
        assert_eq!(href, "../scenes/fig1.amx");

        let abs_scene = cwd.join("scenes").join("fig1.amx");
        let href_rev = relative_href(Path::new("dist/embed.html"), &abs_scene);
        assert_eq!(href_rev, "../scenes/fig1.amx");
    }

    #[test]
    fn applies_static_theme_and_appearance_and_escapes_inline_script_json() {
        let html = render_embed_html(&EmbedHtmlSpec {
            title: "Closing </script> & \"Quotes\"",
            src_url: "./fig1.amx",
            sdk_url: DEFAULT_SDK_URL,
            aspect: "16:9",
            fallback_media: None,
            theme: Some("paper"),
            appearance: Some("dark"),
            auto_theme: false,
            show_cues: true,
            loop_playback: true,
            subtitle_tracks: &[],
        });
        assert!(html.contains("const activeTheme = \"paper\";"));
        assert!(html.contains("const activeAppearance = \"dark\";"));
        assert!(html.contains("else if (activeTheme || fixedAppearance)"));
        assert!(html.contains("applyVars(vars);"));
        assert!(!html.contains("</script> &"));
        assert!(html.contains(r#"Closing \u003c/script\u003e \u0026 \"Quotes\""#));
    }
}
