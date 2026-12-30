//! `animatix spec`: query and search the binary-embedded DSL specification topics
//! (`syntax-card`, `actors`, `properties`, `stdlib`, `effects`, `components`,
//! `engine`, `colors`) directly from the terminal.

use std::io::{self, IsTerminal, Write};

use clap::Args;

/// Arguments for `animatix spec`.
#[derive(Args, Debug, Clone)]
#[command(after_help = "\
Examples:
  animatix spec                         Read the compact DSL Syntax Card (default)
  animatix spec Backdrop                Search any actor, component, action, or property
  animatix spec std/fx                  Inspect built-in `std/*` module components
  animatix spec actors BarChart         Filter `BarChart` inside the `actors` topic
  animatix spec \"wipe_in | reveal_in\"   Compare multiple items with `|` OR alternation
  animatix spec --list                  List all 8 embedded topics and section previews
  animatix spec --list properties       Outline all sections inside `properties`
  animatix spec properties --full       Read an entire large topic without 12 KiB truncation")]
pub struct SpecArgs {
    /// Topic slug, `std/*` module, or search keywords (defaults to `syntax-card` when omitted).
    #[arg(value_name = "QUERY", num_args = 0..)]
    pub query: Vec<String>,

    /// Explicit case-insensitive keyword filter (`|` OR and space/comma-separated terms supported).
    #[arg(short, long, value_name = "FILTER")]
    pub filter: Option<String>,

    /// List all embedded spec topics, or outline the section TOC of a specific topic (`--list <TOPIC>`).
    #[arg(short, long, conflicts_with = "filter")]
    pub list: bool,

    /// Print full untruncated output (disables the default 12 KiB response cap).
    #[arg(long)]
    pub full: bool,
}

fn map_write_err(err: io::Error, context: &str) -> Result<(), String> {
    if err.kind() == io::ErrorKind::BrokenPipe {
        Ok(())
    } else {
        Err(format!("{context}: {err}"))
    }
}

/// Format plain uncolored output for `animatix spec` into `out` (used in pipes and tests).
pub fn write_spec(args: &SpecArgs, out: &mut impl Write) -> Result<(), String> {
    write_spec_styled(args, out, false)
}

/// Format output for `animatix spec` into `out`, applying lightweight ANSI styling only when `use_color` is true.
pub fn write_spec_styled(
    args: &SpecArgs,
    out: &mut impl Write,
    use_color: bool,
) -> Result<(), String> {
    let body = animatix_mcp::spec::query_spec_cli(
        &args.query,
        args.filter.as_deref(),
        args.list,
        args.full,
    )?;
    if use_color {
        let styled = style_markdown_for_tty(&body);
        writeln!(out, "{styled}").or_else(|err| map_write_err(err, "failed to write spec output"))
    } else {
        writeln!(out, "{body}").or_else(|err| map_write_err(err, "failed to write spec output"))
    }
}

/// Execute `animatix spec` and write to stdout (with TTY-only ANSI styling unless disabled).
pub fn run(args: SpecArgs, no_color: bool) -> Result<(), String> {
    let stdout_is_tty = io::stdout().is_terminal();
    let env_allows_color = std::env::var_os("NO_COLOR").is_none()
        && std::env::var("TERM").map(|t| t != "dumb").unwrap_or(true);
    let use_color = !no_color && stdout_is_tty && env_allows_color;

    let mut stdout = io::stdout().lock();
    write_spec_styled(&args, &mut stdout, use_color)
}

fn style_markdown_for_tty(text: &str) -> String {
    const BOLD_CYAN: &str = "\x1b[1;36m";
    const BOLD_BLUE: &str = "\x1b[1;34m";
    const BOLD_YELLOW: &str = "\x1b[1;33m";
    const DIM: &str = "\x1b[2m";
    const CODE_CYAN: &str = "\x1b[36m";
    const RESET: &str = "\x1b[0m";

    let mut in_fence = false;
    let mut out = String::with_capacity(text.len() + 256);
    for (idx, line) in text.lines().enumerate() {
        if idx > 0 {
            out.push('\n');
        }
        let trimmed = line.trim_start();
        if trimmed.starts_with("```") {
            in_fence = !in_fence;
            out.push_str(DIM);
            out.push_str(line);
            out.push_str(RESET);
            continue;
        }
        if in_fence {
            out.push_str(CODE_CYAN);
            out.push_str(line);
            out.push_str(RESET);
            continue;
        }
        if line.starts_with("## [topic: ") {
            out.push_str(BOLD_YELLOW);
            out.push_str(line);
            out.push_str(RESET);
            continue;
        }
        if line.starts_with("# ") || line.starts_with("## ") {
            out.push_str(BOLD_CYAN);
            out.push_str(line);
            out.push_str(RESET);
            continue;
        }
        if line.starts_with("### ") {
            out.push_str(BOLD_BLUE);
            out.push_str(line);
            out.push_str(RESET);
            continue;
        }
        if line.starts_with("[truncated at ") || line == "..." {
            out.push_str(DIM);
            out.push_str(line);
            out.push_str(RESET);
            continue;
        }
        // Highlight inline `code` spans outside fences.
        let mut rest = line;
        while let Some(open) = rest.find('`') {
            out.push_str(&rest[..open]);
            let after_open = &rest[open + 1..];
            if let Some(close) = after_open.find('`') {
                out.push_str(CODE_CYAN);
                out.push('`');
                out.push_str(&after_open[..close]);
                out.push('`');
                out.push_str(RESET);
                rest = &after_open[close + 1..];
            } else {
                out.push('`');
                rest = after_open;
                break;
            }
        }
        out.push_str(rest);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn list_includes_all_embedded_topics_and_supports_topic_toc() {
        let args = SpecArgs {
            query: vec![],
            filter: None,
            list: true,
            full: false,
        };
        let mut buf = Vec::new();
        write_spec(&args, &mut buf).expect("list succeeds");
        let output = String::from_utf8(buf).expect("valid utf-8");
        for slug in animatix_mcp::spec::topic_slugs() {
            assert!(output.contains(slug), "expected topic slug '{slug}' in --list output");
        }

        let toc_args = SpecArgs {
            query: vec!["properties".into()],
            filter: None,
            list: true,
            full: false,
        };
        let mut toc_buf = Vec::new();
        write_spec(&toc_args, &mut toc_buf).expect("topic TOC succeeds");
        let toc_output = String::from_utf8(toc_buf).expect("valid utf-8");
        assert!(toc_output.contains("Geometry & Layout"));
        assert!(toc_output.contains("Style & Appearance"));
    }

    #[test]
    fn default_topic_returns_syntax_card() {
        let args = SpecArgs {
            query: vec![],
            filter: None,
            list: false,
            full: false,
        };
        let mut buf = Vec::new();
        write_spec(&args, &mut buf).expect("syntax-card succeeds");
        let output = String::from_utf8(buf).expect("valid utf-8");
        assert!(output.contains("Syntax Card"));
    }

    #[test]
    fn filter_and_positional_queries_return_matching_entries() {
        let legacy_args = SpecArgs {
            query: vec!["actors".into()],
            filter: Some("BarChart".into()),
            list: false,
            full: false,
        };
        let mut buf = Vec::new();
        write_spec(&legacy_args, &mut buf).expect("filtered query succeeds");
        let output = String::from_utf8(buf).expect("valid utf-8");
        assert!(output.contains("BarChart"));

        let pos_args = SpecArgs {
            query: vec!["Backdrop".into()],
            filter: None,
            list: false,
            full: false,
        };
        let mut pos_buf = Vec::new();
        write_spec(&pos_args, &mut pos_buf).expect("positional symbol query succeeds");
        let pos_output = String::from_utf8(pos_buf).expect("valid utf-8");
        assert!(pos_output.contains("Backdrop("));
    }

    #[test]
    fn unknown_topic_returns_helpful_error() {
        let args = SpecArgs {
            query: vec!["nonexistent".into()],
            filter: None,
            list: false,
            full: false,
        };
        let mut buf = Vec::new();
        let err = write_spec(&args, &mut buf).expect_err("unknown topic must fail");
        assert!(err.contains("unknown spec topic"));
        assert!(err.contains("syntax-card"));
    }

    #[test]
    fn broken_pipe_returns_ok_cleanly() {
        struct BrokenPipeWriter;
        impl Write for BrokenPipeWriter {
            fn write(&mut self, _buf: &[u8]) -> io::Result<usize> {
                Err(io::Error::new(io::ErrorKind::BrokenPipe, "pipe closed"))
            }
            fn flush(&mut self) -> io::Result<()> {
                Ok(())
            }
        }
        let args = SpecArgs {
            query: vec![],
            filter: None,
            list: false,
            full: false,
        };
        let mut writer = BrokenPipeWriter;
        assert!(write_spec(&args, &mut writer).is_ok());
    }
}
