//! Print the parsed AST of an `.amx` file for debugging.
//!
//! Normally module-graph expansion is authoritative. With `--force`, a module
//! graph parse error falls back to tolerant parsing of the entry file and
//! prints the recovered partial AST, reporting the individual parse errors as
//! warnings.

use std::path::{Path, PathBuf};

use animatix_syntax::ast::Stmt;
use animatix_syntax::module::{ModuleError, ModuleGraph};
use animatix_syntax::parser::parse_source_complete;
use clap::Parser;

#[derive(Parser, Debug)]
#[command(name = "dump_ast", about = "Print the AST of an Animatix file")]
struct Args {
    /// The input Animatix scene file (.amx)
    input: PathBuf,

    /// Format AST output on a single line instead of pretty-printing
    #[arg(short, long)]
    compact: bool,

    /// Print AST even if parsing errors occurred
    #[arg(short, long)]
    force: bool,
}

fn main() {
    let args = Args::parse();
    match load_ast(&args.input, args.force) {
        Ok(ast) => print!("{}", format_ast(&ast, args.compact)),
        Err(error) => {
            eprintln!("error: {error}");
            std::process::exit(1);
        },
    }
}

/// Load the entry AST.
///
/// Normally module-graph expansion is authoritative. With `force`, a module
/// graph parse error falls back to tolerant parsing of the entry file and
/// returns the recovered partial AST, reporting the individual parse errors as
/// warnings.
fn load_ast(input: &Path, force: bool) -> Result<Vec<Stmt>, String> {
    match ModuleGraph::new().load_entry(input) {
        Ok(statements) => Ok(statements),
        Err(ModuleError::ParseErrors(_)) if force => load_partial_ast(input),
        Err(err) => Err(err.to_string()),
    }
}

fn load_partial_ast(input: &Path) -> Result<Vec<Stmt>, String> {
    let source = std::fs::read_to_string(input)
        .map_err(|err| format!("Cannot read {}: {err}", input.display()))?;
    let parsed = parse_source_complete(&source);
    for parse_error in &parsed.errors {
        eprintln!(
            "warning: parse error ignored by --force at {}:{}: {}",
            parse_error.line, parse_error.column, parse_error.message
        );
    }
    parsed
        .ast
        .ok_or_else(|| "unable to recover a partial AST from the parse errors".to_string())
}

/// Render statements in the `dump_ast` compact or pretty form.
fn format_ast(statements: &[Stmt], compact: bool) -> String {
    let mut rendered = if compact {
        format!("{statements:?}")
    } else {
        statements
            .iter()
            .map(|stmt| format!("{stmt:#?}"))
            .collect::<Vec<_>>()
            .join("\n")
    };
    rendered.push('\n');
    rendered
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn compact_and_pretty_forms_retain_the_statements() {
        let parsed = parse_source_complete("#0s\nbox: Rect\n#1s\ncircle: Ellipse\n");
        let ast = parsed.ast.expect("valid source parses");
        let compact = format_ast(&ast, true);
        let pretty = format_ast(&ast, false);
        assert!(compact.contains("ActorDecl"));
        assert!(pretty.contains("ActorDecl"));
        assert_ne!(compact, pretty);
    }

    #[test]
    fn force_recovers_statements_on_both_sides_of_a_parse_error() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("broken.amx");
        std::fs::write(&path, "#0s\nbox: Rect\n#1s\nbox.color = \n#2s\ncircle: Ellipse\n")
            .expect("write source");
        assert!(load_ast(&path, false).is_err());
        let ast = load_ast(&path, true).expect("--force recovers a partial AST");
        let rendered = format_ast(&ast, false);
        assert!(rendered.contains("box") && rendered.contains("Ellipse"), "{rendered}");
    }
}
