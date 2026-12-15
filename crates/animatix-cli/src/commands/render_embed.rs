use std::path::{Component, Path, PathBuf};

use animatix::composition::BuildTarget;
use clap::Args as ClapArgs;
use tracing::info;

use crate::build::{SetArgs, load_and_build_for_export};

pub const DEFAULT_SDK_URL: &str = "https://amx.j4ger.dev/runtime/amx-player.js";

#[derive(ClapArgs, Debug)]
pub struct EmbedArgs {
    /// The input Animatix scene file (.amx)
    pub input: PathBuf,
    #[command(flatten)]
    pub set: SetArgs,

    /// Output HTML file path (defaults to `<input_stem>.html`)
    #[arg(short, long)]
    pub output: Option<PathBuf>,

    /// URL or relative path to the `.amx` scene passed to `<amx-player src=...>`
    #[arg(long, value_name = "URL")]
    pub src_url: Option<String>,

    /// URL of the Animatix Web SDK entry module (`amx-player.js`)
    #[arg(long, value_name = "URL", default_value = DEFAULT_SDK_URL)]
    pub sdk_url: String,

    /// Accessible title for the embedded player and fallback image
    #[arg(long, value_name = "TEXT")]
    pub title: Option<String>,

    /// Optional fallback animated GIF path/URL used in `<noscript>` and on `amxerror`
    #[arg(long, value_name = "PATH_OR_URL")]
    pub gif: Option<String>,

    /// Optional static PNG poster path/URL used when no GIF fallback is provided
    #[arg(long, value_name = "PATH_OR_URL")]
    pub poster: Option<String>,

    /// Light-mode colorscheme applied when `prefers-color-scheme: light`
    #[arg(
        long,
        alias = "light-colorscheme",
        value_name = "NAME",
        default_value = "paper"
    )]
    pub light_scheme: String,

    /// Dark-mode colorscheme applied when `prefers-color-scheme: dark`
    #[arg(
        long,
        alias = "dark-colorscheme",
        value_name = "NAME",
        default_value = "editorial-dark"
    )]
    pub dark_scheme: String,

    /// Disable automatic `prefers-color-scheme` light/dark theme switching
    #[arg(long)]
    pub no_auto_theme: bool,

    /// Disable dynamic `#cue:` chapter navigation buttons
    #[arg(long)]
    pub no_cues: bool,

    /// Disable looping playback on `<amx-player>`
    #[arg(long)]
    pub no_loop: bool,
}

pub fn run_embed(args: EmbedArgs) {
    let theme = args.set.theme().map(str::to_owned);
    let defines = args.set.overrides();
    let target = load_and_build_for_export(&args.input, &defines);

    let output_path = args.output.unwrap_or_else(|| args.input.with_extension("html"));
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
    let scene_has_theme = std::fs::read_to_string(&args.input)
        .ok()
        .is_some_and(|source| source_declares_theme(&source));

    let html = render_embed_html(&EmbedHtmlSpec {
        title: &title,
        src_url: &src_url,
        sdk_url: &args.sdk_url,
        aspect: &aspect,
        fallback_media,
        theme: theme.as_deref(),
        scene_has_theme,
        light_scheme: &args.light_scheme,
        dark_scheme: &args.dark_scheme,
        auto_theme: !args.no_auto_theme,
        show_cues: !args.no_cues,
        loop_playback: !args.no_loop,
    });

    if let Err(err) = std::fs::write(&output_path, html) {
        eprintln!("error: failed to write '{}': {err}", output_path.display());
        std::process::exit(1);
    }

    info!("Wrote interactive article embed to {}", output_path.display());
    println!(
        "Wrote interactive embed: {} (src: {}, aspect: {}, fallback: {})",
        output_path.display(),
        src_url,
        aspect,
        fallback_media.unwrap_or("none")
    );
}

struct EmbedHtmlSpec<'a> {
    title: &'a str,
    src_url: &'a str,
    sdk_url: &'a str,
    aspect: &'a str,
    fallback_media: Option<&'a str>,
    theme: Option<&'a str>,
    scene_has_theme: bool,
    light_scheme: &'a str,
    dark_scheme: &'a str,
    auto_theme: bool,
    show_cues: bool,
    loop_playback: bool,
}

fn source_declares_theme(source: &str) -> bool {
    let (Some(stmts), _) = animatix_syntax::parser::parse_source(source) else {
        return false;
    };
    stmts.iter().any(|stmt| {
        matches!(
            stmt,
            animatix_syntax::ast::Stmt::Config { settings, .. }
                if settings.iter().any(|prop| prop.name == "theme")
        )
    })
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

fn relative_href(output_html: &Path, target_file: &Path) -> String {
    let base_dir = output_html.parent().unwrap_or_else(|| Path::new(""));
    let from = normalize_components(base_dir);
    let to = normalize_components(target_file);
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

    let fallback_json =
        serde_json::to_string(&spec.fallback_media).unwrap_or_else(|_| "null".into());
    let theme_json = serde_json::to_string(&spec.theme).unwrap_or_else(|_| "null".into());
    let light_json =
        serde_json::to_string(spec.light_scheme).unwrap_or_else(|_| "\"paper\"".into());
    let dark_json =
        serde_json::to_string(spec.dark_scheme).unwrap_or_else(|_| "\"editorial-dark\"".into());
    let title_json = serde_json::to_string(spec.title).unwrap_or_else(|_| "\"\"".into());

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
    .amx-fallback {{ display: block; width: 100%; height: auto; border-radius: 10px; }}
  </style>
</head>
<body>
<figure class="amx-article-embed" id="amx-figure">
  <amx-player id="amx-player" src="{src_url}" title="{title}" controls{loop_attr} aspect="{aspect}"></amx-player>
  <div class="amx-cues" id="amx-cues" hidden aria-label="Scene chapters"></div>
{noscript_block}</figure>
<script>
  const player = document.getElementById('amx-player');
  const cuesBar = document.getElementById('amx-cues');
  const figure = document.getElementById('amx-figure');
  const autoTheme = {auto_theme};
  const showCues = {show_cues};
  const activeTheme = {theme_json};
  const sceneHasTheme = {scene_has_theme};
  const lightScheme = {light_json};
  const darkScheme = {dark_json};
  const fallbackMedia = {fallback_json};
  const figureTitle = {title_json};

  if (autoTheme && window.matchMedia) {{
    const mq = window.matchMedia('(prefers-color-scheme: dark)');
    const applyTheme = () => {{
      const vars = activeTheme
        ? {{ theme: activeTheme, appearance: mq.matches ? 'dark' : 'light' }}
        : sceneHasTheme
          ? {{ appearance: mq.matches ? 'dark' : 'light' }}
          : {{ colorscheme: mq.matches ? darkScheme : lightScheme }};
      if (typeof player.setVars === 'function') {{
        player.setVars(vars);
      }} else {{
        player.setAttribute('data-vars', JSON.stringify(vars));
      }}
    }};
    applyTheme();
    mq.addEventListener?.('change', applyTheme);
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
  }}

  player.addEventListener('amxerror', () => {{
    if (!fallbackMedia || figure.querySelector('img.amx-fallback')) return;
    player.hidden = true;
    cuesBar.hidden = true;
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
        scene_has_theme = spec.scene_has_theme,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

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
            scene_has_theme: false,
            light_scheme: "paper",
            dark_scheme: "editorial-dark",
            auto_theme: true,
            show_cues: true,
            loop_playback: true,
        });
        assert!(html.contains("<amx-player id=\"amx-player\" src=\"../scenes/fig1.amx\""));
        assert!(html.contains("title=\"Bloom &lt;Filter&gt; &amp; &quot;Bits&quot;\""));
        assert!(html.contains("aspect=\"16:9\""));
        assert!(html.contains("<noscript>"));
        assert!(html.contains("src=\"./fig1.gif\""));
        assert!(html.contains("prefers-color-scheme: dark"));
        assert!(html.contains("amxcuechange"));
        assert!(html.contains("{ colorscheme: mq.matches ? darkScheme : lightScheme }"));
        assert!(!html.contains("JSON.stringify(activeTheme)"));
        assert!(!html.contains("JSON.stringify(mq.matches"));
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
            scene_has_theme: false,
            light_scheme: "paper",
            dark_scheme: "editorial-dark",
            auto_theme: true,
            show_cues: true,
            loop_playback: true,
        });
        assert!(html.contains("const activeTheme = \"paper\";"));
        assert!(html.contains("{ theme: activeTheme, appearance: mq.matches ? 'dark' : 'light' }"));
        assert!(!html.contains("JSON.stringify(activeTheme)"));
        assert!(!html.contains("JSON.stringify(mq.matches"));
    }

    #[test]
    fn preserves_scene_authored_theme_without_cli_theme_override() {
        let themed_source = "config { theme: \"blueprint\", appearance: \"auto\" }\n#0s\n";
        let unthemed_source = "config { colorscheme: \"paper\" }\n#0s\n";
        assert!(source_declares_theme(themed_source));
        assert!(!source_declares_theme(unthemed_source));

        let html = render_embed_html(&EmbedHtmlSpec {
            title: "Blueprint Figure",
            src_url: "./fig1.amx",
            sdk_url: DEFAULT_SDK_URL,
            aspect: "16:9",
            fallback_media: None,
            theme: None,
            scene_has_theme: source_declares_theme(themed_source),
            light_scheme: "paper",
            dark_scheme: "editorial-dark",
            auto_theme: true,
            show_cues: true,
            loop_playback: true,
        });
        assert!(html.contains("const activeTheme = null;"));
        assert!(html.contains("const sceneHasTheme = true;"));
        assert!(html.contains("? { appearance: mq.matches ? 'dark' : 'light' }"));
        assert!(!html.contains("JSON.stringify(mq.matches"));
    }
}
