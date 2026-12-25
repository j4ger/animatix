//! `animatix spec`: query the binary-embedded DSL specification topics
//! (`syntax-card`, `actors`, `properties`, `stdlib`, `effects`, `components`,
//! `engine`, `colors`) from the terminal without needing an MCP client.

use std::io::{self, Write};

use clap::Args;

/// Arguments for `animatix spec`.
#[derive(Args, Debug, Clone)]
pub struct SpecArgs {
    /// Spec topic slug to read (defaults to `syntax-card`; use `--list` to view all topics).
    #[arg(value_name = "TOPIC", default_value = "syntax-card")]
    pub topic: String,

    /// Case-insensitive keyword filter (multi-keyword supported, with automatic cross-topic fallback).
    #[arg(short, long, value_name = "QUERY")]
    pub filter: Option<String>,

    /// List all embedded specification topics and their summaries.
    #[arg(short, long, conflicts_with = "filter")]
    pub list: bool,
}

/// Format the output for `animatix spec` into `out`.
pub fn write_spec(args: &SpecArgs, out: &mut impl Write) -> Result<(), String> {
    if args.list {
        writeln!(out, "Available Animatix spec topics (binary-embedded SSOT):")
            .map_err(|err| format!("failed to write spec list: {err}"))?;
        for topic in animatix_mcp::spec::SPEC_TOPICS {
            writeln!(out, "  {:<12}  {}", topic.slug, topic.description)
                .map_err(|err| format!("failed to write spec list: {err}"))?;
        }
        return Ok(());
    }

    let body = animatix_mcp::spec::query_spec(&args.topic, args.filter.as_deref())?;
    writeln!(out, "{body}").map_err(|err| format!("failed to write spec output: {err}"))
}

/// Execute `animatix spec` and write to stdout.
pub fn run(args: SpecArgs) -> Result<(), String> {
    let mut stdout = io::stdout().lock();
    write_spec(&args, &mut stdout)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn list_includes_all_embedded_topics() {
        let args = SpecArgs {
            topic: "syntax-card".into(),
            filter: None,
            list: true,
        };
        let mut buf = Vec::new();
        write_spec(&args, &mut buf).expect("list succeeds");
        let output = String::from_utf8(buf).expect("valid utf-8");
        for slug in animatix_mcp::spec::topic_slugs() {
            assert!(output.contains(slug), "expected topic slug '{slug}' in --list output");
        }
    }

    #[test]
    fn default_topic_returns_syntax_card() {
        let args = SpecArgs {
            topic: "syntax-card".into(),
            filter: None,
            list: false,
        };
        let mut buf = Vec::new();
        write_spec(&args, &mut buf).expect("syntax-card succeeds");
        let output = String::from_utf8(buf).expect("valid utf-8");
        assert!(output.contains("Syntax Card"));
    }

    #[test]
    fn filter_queries_matching_entries() {
        let args = SpecArgs {
            topic: "actors".into(),
            filter: Some("BarChart".into()),
            list: false,
        };
        let mut buf = Vec::new();
        write_spec(&args, &mut buf).expect("filtered query succeeds");
        let output = String::from_utf8(buf).expect("valid utf-8");
        assert!(output.contains("BarChart"));
    }

    #[test]
    fn unknown_topic_returns_helpful_error() {
        let args = SpecArgs {
            topic: "nonexistent".into(),
            filter: None,
            list: false,
        };
        let mut buf = Vec::new();
        let err = write_spec(&args, &mut buf).expect_err("unknown topic must fail");
        assert!(err.contains("unknown spec topic"));
        assert!(err.contains("syntax-card"));
    }
}
