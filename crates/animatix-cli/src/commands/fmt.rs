use std::path::{Path, PathBuf};
use tracing::{error, info};

pub fn run(paths: &[PathBuf], check: bool, indent: usize) {
    let config = animatix_syntax::formatter::FormatConfig {
        indent_size: indent,
        ..Default::default()
    };
    let formatter = animatix_syntax::formatter::Formatter::new(config);
    let mut has_changes = false;
    let mut has_errors = false;

    let mut process = |path: &Path| match format_file(path, &formatter, check) {
        Ok(true) => {
            if check {
                error!("{}: File is not formatted", path.display());
            }
            has_changes = true;
        },
        Ok(false) => {},
        Err(e) => {
            error!("{}: {}", path.display(), e);
            has_errors = true;
        },
    };

    for path in paths {
        if path.is_dir() {
            // Format all .amx files in directory
            for entry in walkdir::WalkDir::new(path)
                .into_iter()
                .filter_map(|e| e.ok())
                .filter(|e| e.path().extension().is_some_and(|ext| ext == "amx"))
            {
                process(entry.path());
            }
        } else {
            process(path);
        }
    }

    if check && has_changes {
        error!("Some files are not formatted. Run 'animatix fmt' to fix.");
    }
    if has_errors || (check && has_changes) {
        std::process::exit(1);
    }
}

/// Format a single .amx file.
///
/// If `check` is true, only checks if the file is formatted (doesn't modify).
/// Returns `Ok(true)` if the file needed formatting (or was modified),
/// `Ok(false)` if already formatted, or `Err(...)` on I/O or parse errors.
pub fn format_file(
    path: &Path,
    formatter: &animatix_syntax::formatter::Formatter,
    check: bool,
) -> Result<bool, String> {
    let source = std::fs::read_to_string(path).map_err(|e| format!("Failed to read: {}", e))?;

    let (stmts, errors) = animatix_syntax::parser::parse_source(&source);
    if !errors.is_empty() {
        let summary = errors
            .iter()
            .map(|err| format!("{}:{}: {}", err.line, err.column, err.message))
            .collect::<Vec<_>>()
            .join("; ");
        return Err(format!("parse error: {summary}"));
    }
    let stmts = stmts.ok_or_else(|| "Parse error".to_string())?;

    let formatted = formatter.format_source(&source, &stmts);
    if source == formatted {
        return Ok(false);
    }

    if !check {
        std::fs::write(path, &formatted).map_err(|e| format!("Failed to write: {}", e))?;
        info!("Formatted: {}", path.display());
    }

    Ok(true)
}
