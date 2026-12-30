//! Pure-Rust RFC-4180 CSV + JSON dataset ingestion, schema validation,
//! path-traversal-safe output template expansion, and SHA-256 provenance
//! utilities for `animatix render --data`.

use std::collections::{BTreeMap, HashSet};
use std::path::{Path, PathBuf};

use animatix::timeline::Value;
use animatix::timeline::input_schema::{
    OutOfBoundsPolicy, ValidatedWorkInputs, WorkInputSchema, json_to_untyped_value, value_to_json,
};
use sha2::{Digest, Sha256};

/// One parsed cell from an RFC-4180 CSV table.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CsvCell {
    /// Unescaped cell text.
    pub text: String,
    /// True when the cell was enclosed in `"..."` quotes (distinguishes `""` from empty unquoted `,`).
    pub quoted: bool,
}

/// Parsed RFC-4180 CSV table with header names and 1-based source line numbers per data row.
#[derive(Clone, Debug)]
pub struct CsvTable {
    /// Header column names in file order.
    pub headers: Vec<String>,
    /// Data rows `(source_line_1based, cells)` matching `headers.len()`.
    pub rows: Vec<(usize, Vec<CsvCell>)>,
}

/// Parse an RFC-4180 CSV string with zero external crate dependencies.
///
/// Supports UTF-8 BOM, `\r\n` and `\n`, quoted fields with embedded commas and
/// newlines, `""` quote escaping, and strict column-arity checks against the header.
pub fn parse_rfc4180_csv(input: &str) -> Result<CsvTable, String> {
    let stripped = input.strip_prefix('\u{feff}').unwrap_or(input);
    let mut chars = stripped.chars().peekable();
    let mut raw_rows: Vec<(usize, Vec<CsvCell>)> = Vec::new();
    let mut current_line = 1usize;

    while chars.peek().is_some() {
        // Skip trailing blank line(s) at EOF.
        if matches!(chars.peek(), Some('\n' | '\r')) {
            if chars.peek() == Some(&'\r') {
                chars.next();
            }
            if chars.peek() == Some(&'\n') {
                chars.next();
            }
            current_line += 1;
            continue;
        }
        let row_start_line = current_line;
        let mut row = Vec::new();

        loop {
            if chars.peek() == Some(&'"') {
                chars.next();
                let mut text = String::new();
                let mut closed = false;
                while let Some(ch) = chars.next() {
                    if ch == '"' {
                        if chars.peek() == Some(&'"') {
                            chars.next();
                            text.push('"');
                        } else {
                            closed = true;
                            break;
                        }
                    } else {
                        if ch == '\n' {
                            current_line += 1;
                        }
                        text.push(ch);
                    }
                }
                if !closed {
                    return Err(format!(
                        "CSV parse error (row starting at line {row_start_line}): unterminated quoted field"
                    ));
                }
                row.push(CsvCell { text, quoted: true });
                match chars.peek().copied() {
                    Some(',') => {
                        chars.next();
                        if matches!(chars.peek(), None | Some('\n' | '\r')) {
                            row.push(CsvCell {
                                text: String::new(),
                                quoted: false,
                            });
                            consume_newline(&mut chars, &mut current_line);
                            break;
                        }
                    },
                    Some('\r' | '\n') | None => {
                        consume_newline(&mut chars, &mut current_line);
                        break;
                    },
                    Some(other) => {
                        return Err(format!(
                            "CSV parse error (line {current_line}): unexpected character {other:?} after closing quote"
                        ));
                    },
                }
            } else {
                let mut text = String::new();
                while let Some(&ch) = chars.peek() {
                    if ch == ',' || ch == '\r' || ch == '\n' {
                        break;
                    }
                    if ch == '"' {
                        return Err(format!(
                            "CSV parse error (line {current_line}): unexpected quote inside unquoted field"
                        ));
                    }
                    chars.next();
                    text.push(ch);
                }
                row.push(CsvCell {
                    text,
                    quoted: false,
                });
                match chars.peek().copied() {
                    Some(',') => {
                        chars.next();
                        if matches!(chars.peek(), None | Some('\n' | '\r')) {
                            row.push(CsvCell {
                                text: String::new(),
                                quoted: false,
                            });
                            consume_newline(&mut chars, &mut current_line);
                            break;
                        }
                    },
                    Some('\r' | '\n') | None => {
                        consume_newline(&mut chars, &mut current_line);
                        break;
                    },
                    Some(_) => unreachable!(),
                }
            }
        }
        raw_rows.push((row_start_line, row));
    }

    let Some((_, header_cells)) = raw_rows.first() else {
        return Err("CSV file is empty; expected a header row".to_string());
    };
    let mut headers = Vec::with_capacity(header_cells.len());
    let mut seen = HashSet::new();
    for (col_idx, cell) in header_cells.iter().enumerate() {
        let name = cell.text.trim();
        if name.is_empty() {
            return Err(format!("CSV header column {} is empty", col_idx + 1));
        }
        if !seen.insert(name.to_string()) {
            return Err(format!("CSV header repeats column '{name}'"));
        }
        headers.push(name.to_string());
    }

    let mut rows = Vec::with_capacity(raw_rows.len().saturating_sub(1));
    for (line, cells) in raw_rows.into_iter().skip(1) {
        if cells.len() != headers.len() {
            return Err(format!(
                "CSV line {line} has {} column(s), expected {} matching header {:?}",
                cells.len(),
                headers.len(),
                headers
            ));
        }
        rows.push((line, cells));
    }
    Ok(CsvTable { headers, rows })
}

fn consume_newline(chars: &mut std::iter::Peekable<std::str::Chars<'_>>, current_line: &mut usize) {
    if chars.peek() == Some(&'\r') {
        chars.next();
    }
    if chars.peek() == Some(&'\n') {
        chars.next();
        *current_line += 1;
    }
}

/// One validated batch queue item ready for rendering.
#[derive(Clone, Debug)]
pub struct PreparedBatchItem {
    /// Zero-based queue index.
    pub index: usize,
    /// Stable human-readable item identifier (`id` column/field or `item-0000`).
    pub id: String,
    /// Validated parameter overrides for [`animatix::timeline::BuildOptions::with_input_values`].
    pub overrides: BTreeMap<String, Value>,
    /// Complete effective parameters (schema defaults + base `--set` + row overrides).
    pub effective_json: serde_json::Map<String, serde_json::Value>,
    /// SHA-256 hex digest of canonical `effective_json` + base CLI defines.
    pub inputs_sha256: String,
    /// Resolved target output file path.
    pub output_path: PathBuf,
}

/// Tuple of `(item_id, typed_overrides, effective_json_inputs, inputs_sha256)`.
pub type RawLoadedItem = (
    String,
    BTreeMap<String, Value>,
    serde_json::Map<String, serde_json::Value>,
    String,
);

/// Load and validate all items from a `.json` or `.csv` batch data file against `schema`.
pub fn load_batch_dataset(
    data_path: &Path,
    data_text: &str,
    schema: &WorkInputSchema,
    base_overrides: &BTreeMap<String, Value>,
    base_defines: &[(String, String)],
) -> Result<Vec<RawLoadedItem>, String> {
    let ext = data_path
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    let is_csv = ext == "csv" || (ext != "json" && !data_text.trim_start().starts_with(['[', '{']));

    if is_csv {
        load_csv_items(data_path, data_text, schema, base_overrides, base_defines)
    } else {
        load_json_items(data_path, data_text, schema, base_overrides, base_defines)
    }
}

fn load_json_items(
    data_path: &Path,
    data_text: &str,
    schema: &WorkInputSchema,
    base_overrides: &BTreeMap<String, Value>,
    base_defines: &[(String, String)],
) -> Result<Vec<RawLoadedItem>, String> {
    let root: serde_json::Value = serde_json::from_str(data_text)
        .map_err(|err| format!("--data '{}': invalid JSON: {err}", data_path.display()))?;
    let items_slice = match &root {
        serde_json::Value::Array(arr) => arr.as_slice(),
        serde_json::Value::Object(map) => match map.get("items") {
            Some(serde_json::Value::Array(arr)) => arr.as_slice(),
            _ => {
                return Err(format!(
                    "--data '{}': expected a JSON array `[...]` or `{{\"items\": [...]}}` at the root",
                    data_path.display()
                ));
            },
        },
        _ => {
            return Err(format!(
                "--data '{}': expected a JSON array `[...]` or `{{\"items\": [...]}}` at the root",
                data_path.display()
            ));
        },
    };
    if items_slice.is_empty() {
        return Err(format!("--data '{}': batch dataset contains 0 items", data_path.display()));
    }

    let mut errors = Vec::new();
    let mut out = Vec::with_capacity(items_slice.len());
    let id_is_input = schema.contains("id");

    for (idx, entry) in items_slice.iter().enumerate() {
        let serde_json::Value::Object(raw_map) = entry else {
            errors.push(format!("item #{}: expected a JSON object, got {entry}", idx + 1));
            continue;
        };
        let mut item_id = format!("item-{idx:04}");
        let mut filtered_map = serde_json::Map::new();
        for (k, v) in raw_map {
            if k == "id" {
                if let Some(slug) = json_scalar_slug(v) {
                    item_id = slug;
                }
                if !id_is_input && !schema.is_empty() {
                    continue;
                }
            }
            filtered_map.insert(k.clone(), v.clone());
        }

        match finalize_row_inputs(
            schema,
            base_overrides,
            base_defines,
            RowSource::Json(&filtered_map),
        ) {
            Ok((overrides, effective_json, sha)) => {
                out.push((item_id, overrides, effective_json, sha));
            },
            Err(row_errs) => {
                errors.push(format!("item #{} (id={item_id:?}): {}", idx + 1, row_errs.join("; ")));
            },
        }
    }

    if errors.is_empty() {
        Ok(out)
    } else {
        Err(format!(
            "--data '{}' failed validation:\n  - {}",
            data_path.display(),
            errors.join("\n  - ")
        ))
    }
}

fn load_csv_items(
    data_path: &Path,
    data_text: &str,
    schema: &WorkInputSchema,
    base_overrides: &BTreeMap<String, Value>,
    base_defines: &[(String, String)],
) -> Result<Vec<RawLoadedItem>, String> {
    let table = parse_rfc4180_csv(data_text)
        .map_err(|err| format!("--data '{}': {err}", data_path.display()))?;
    if table.rows.is_empty() {
        return Err(format!("--data '{}': CSV contains 0 data rows", data_path.display()));
    }

    let id_is_input = schema.contains("id");
    let mut errors = Vec::new();
    let mut out = Vec::with_capacity(table.rows.len());

    for (idx, (line_no, cells)) in table.rows.iter().enumerate() {
        let mut item_id = format!("item-{idx:04}");
        let mut row_cells: Vec<(String, String, bool)> = Vec::with_capacity(cells.len());
        for (header, cell) in table.headers.iter().zip(cells.iter()) {
            if header == "id" {
                let trimmed = cell.text.trim();
                if !trimmed.is_empty() {
                    item_id = trimmed.to_string();
                }
                if !id_is_input && !schema.is_empty() {
                    continue;
                }
            }
            row_cells.push((header.clone(), cell.text.clone(), cell.quoted));
        }

        match finalize_row_inputs(schema, base_overrides, base_defines, RowSource::Csv(&row_cells))
        {
            Ok((overrides, effective_json, sha)) => {
                out.push((item_id, overrides, effective_json, sha));
            },
            Err(row_errs) => {
                errors.push(format!(
                    "CSV line {line_no} (row #{}, id={item_id:?}): {}",
                    idx + 1,
                    row_errs.join("; ")
                ));
            },
        }
    }

    if errors.is_empty() {
        Ok(out)
    } else {
        Err(format!(
            "--data '{}' failed validation:\n  - {}",
            data_path.display(),
            errors.join("\n  - ")
        ))
    }
}

enum RowSource<'a> {
    Json(&'a serde_json::Map<String, serde_json::Value>),
    Csv(&'a [(String, String, bool)]),
}

type FinalizedRowInputs =
    (BTreeMap<String, Value>, serde_json::Map<String, serde_json::Value>, String);

fn finalize_row_inputs(
    schema: &WorkInputSchema,
    base_overrides: &BTreeMap<String, Value>,
    base_defines: &[(String, String)],
    source: RowSource<'_>,
) -> Result<FinalizedRowInputs, Vec<String>> {
    if !schema.is_empty() {
        // Validate row entries without requiring completeness yet if base_overrides/base_defines supply missing required keys.
        let partial: ValidatedWorkInputs = match source {
            RowSource::Json(map) => schema
                .validate_json_map(map, OutOfBoundsPolicy::Reject, false)
                .map_err(|errs| errs.into_iter().map(|e| e.to_string()).collect::<Vec<_>>())?,
            RowSource::Csv(cells) => schema
                .validate_csv_row(cells, OutOfBoundsPolicy::Reject, false)
                .map_err(|errs| errs.into_iter().map(|e| e.to_string()).collect::<Vec<_>>())?,
        };
        let mut merged_overrides = base_overrides.clone();
        for (k, v) in partial.overrides {
            merged_overrides.insert(k, v);
        }
        let mut effective = BTreeMap::new();
        let mut missing = Vec::new();
        for spec in schema.specs() {
            if let Some(v) = merged_overrides.get(&spec.name) {
                effective.insert(spec.name.clone(), v.clone());
            } else if base_defines.iter().any(|(d, _)| d == &spec.name) {
                // Satisfied via CLI `--set NAME=EXPR`; validated during per-item build.
            } else if let Some(def) = &spec.default {
                effective.insert(spec.name.clone(), def.clone());
            } else {
                missing.push(format!(
                    "required work input '{}' (type '{}') has no default and was not supplied",
                    spec.name,
                    spec.ty.as_str()
                ));
            }
        }
        if !missing.is_empty() {
            return Err(missing);
        }
        let validated = ValidatedWorkInputs {
            overrides: merged_overrides,
            effective,
        };
        let effective_json = validated.effective_json_map();
        let unshadowed_defines: Vec<(String, String)> = base_defines
            .iter()
            .filter(|(k, _)| !validated.overrides.contains_key(k))
            .cloned()
            .collect();
        let sha = canonical_inputs_sha256(&effective_json, &unshadowed_defines);
        Ok((validated.overrides, effective_json, sha))
    } else {
        // Legacy template without `config { inputs: ... }`: accept untyped JSON/CSV values.
        let mut merged = base_overrides.clone();
        match source {
            RowSource::Json(map) => {
                for (k, v) in map {
                    let val = json_to_untyped_value(v).map_err(|e| vec![format!("'{k}': {e}")])?;
                    merged.insert(k.clone(), val);
                }
            },
            RowSource::Csv(cells) => {
                for (col, text, quoted) in cells {
                    if text.is_empty() && !*quoted {
                        continue;
                    }
                    let val = if !*quoted {
                        if let Ok(n) = text.trim().parse::<f64>()
                            && n.is_finite()
                        {
                            Value::Num(n)
                        } else if text.trim().eq_ignore_ascii_case("true") {
                            Value::Bool(true)
                        } else if text.trim().eq_ignore_ascii_case("false") {
                            Value::Bool(false)
                        } else {
                            Value::Str(text.clone())
                        }
                    } else {
                        Value::Str(text.clone())
                    };
                    merged.insert(col.clone(), val);
                }
            },
        }
        let mut effective_json = serde_json::Map::new();
        for (k, v) in &merged {
            if let Some(j) = value_to_json(v) {
                effective_json.insert(k.clone(), j);
            }
        }
        let sha = canonical_inputs_sha256(&effective_json, base_defines);
        Ok((merged, effective_json, sha))
    }
}

fn json_scalar_slug(v: &serde_json::Value) -> Option<String> {
    match v {
        serde_json::Value::String(s) if !s.trim().is_empty() => Some(s.trim().to_string()),
        serde_json::Value::Number(n) => Some(n.to_string()),
        _ => None,
    }
}

/// Expand `-o <DIR_OR_TEMPLATE>` for one batch item while strictly rejecting path traversal.
pub fn resolve_batch_output_path(
    output_spec: Option<&Path>,
    scene_path: &Path,
    ext: &str,
    index: usize,
    item_id: &str,
    effective_json: &serde_json::Map<String, serde_json::Value>,
) -> Result<PathBuf, String> {
    let stem = scene_path
        .file_stem()
        .and_then(|s| s.to_str())
        .filter(|s| !s.is_empty())
        .unwrap_or("scene");
    validate_safe_filename_token("stem", stem)?;

    let default_dir = scene_path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."))
        .join(format!("{stem}_batch"));

    let spec = output_spec.unwrap_or(&default_dir);
    let spec_str = spec.to_string_lossy();
    let is_template = spec_str.contains('{');
    let is_dir_like = !is_template
        && (spec_str.ends_with('/')
            || spec_str.ends_with('\\')
            || spec.is_dir()
            || spec.extension().is_none());

    if is_dir_like {
        return Ok(spec.join(format!("{stem}-{index:04}.{ext}")));
    }
    if !is_template {
        return Err(format!(
            "output path '{}' has no template placeholders (`{{index}}`, `{{id}}`, `{{<input>}}`) and is not a directory; batch items would overwrite one another",
            spec.display()
        ));
    }

    let expanded = expand_template(&spec_str, stem, ext, index, item_id, effective_json)?;
    Ok(PathBuf::from(expanded))
}

fn expand_template(
    template: &str,
    stem: &str,
    ext: &str,
    index: usize,
    item_id: &str,
    effective_json: &serde_json::Map<String, serde_json::Value>,
) -> Result<String, String> {
    let mut out = String::with_capacity(template.len() + 16);
    let mut chars = template.chars().peekable();

    while let Some(ch) = chars.next() {
        if ch == '{' {
            if chars.peek() == Some(&'{') {
                chars.next();
                out.push('{');
                continue;
            }
            let mut token = String::new();
            let mut closed = false;
            for next in chars.by_ref() {
                if next == '}' {
                    closed = true;
                    break;
                }
                token.push(next);
            }
            if !closed {
                return Err(format!("unclosed '{{' in output template '{template}'"));
            }
            let replacement =
                resolve_placeholder(&token, stem, ext, index, item_id, effective_json)?;
            out.push_str(&replacement);
        } else if ch == '}' {
            if chars.peek() == Some(&'}') {
                chars.next();
                out.push('}');
            } else {
                return Err(format!("unmatched '}}' in output template '{template}'"));
            }
        } else {
            out.push(ch);
        }
    }
    Ok(out)
}

fn resolve_placeholder(
    token: &str,
    stem: &str,
    ext: &str,
    index: usize,
    item_id: &str,
    effective_json: &serde_json::Map<String, serde_json::Value>,
) -> Result<String, String> {
    if token == "index" {
        return Ok(index.to_string());
    }
    if let Some(fmt_spec) = token.strip_prefix("index:") {
        let width_str = fmt_spec.strip_prefix('0').unwrap_or(fmt_spec);
        let width =
            width_str.parse::<usize>().ok().filter(|&w| w > 0 && w <= 16).ok_or_else(|| {
                format!("invalid `{{index:...}}` width specifier '{fmt_spec}' (expected e.g. `04`)")
            })?;
        return Ok(format!("{index:0width$}"));
    }
    if token == "id" {
        validate_safe_filename_token("id", item_id)?;
        return Ok(item_id.to_string());
    }
    if token == "stem" {
        validate_safe_filename_token("stem", stem)?;
        return Ok(stem.to_string());
    }
    if token == "ext" {
        validate_safe_filename_token("ext", ext)?;
        return Ok(ext.to_string());
    }
    let Some(val) = effective_json.get(token) else {
        return Err(format!(
            "output template placeholder '{{{token}}}' does not match `index`, `id`, `stem`, `ext`, or any scalar work input"
        ));
    };
    let text = match val {
        serde_json::Value::String(s) => s.clone(),
        serde_json::Value::Number(n) => n.to_string(),
        serde_json::Value::Bool(b) => b.to_string(),
        other => {
            return Err(format!(
                "output template placeholder '{{{token}}}' references non-scalar value {other}"
            ));
        },
    };
    validate_safe_filename_token(token, &text)?;
    Ok(text)
}

/// Reject empty tokens, `.`, `..`, path separators, NULs, and drive colons in substituted values.
pub fn validate_safe_filename_token(label: &str, value: &str) -> Result<(), String> {
    if value.is_empty() {
        return Err(format!("unsafe output template value for '{{{label}}}': value is empty"));
    }
    if value == "." || value == ".." || value.contains("..") {
        return Err(format!("unsafe path traversal segment in '{{{label}}}': {value:?}"));
    }
    if value.chars().any(|c| matches!(c, '/' | '\\' | ':' | '\0') || c.is_control()) {
        return Err(format!(
            "unsafe path separator or control character in '{{{label}}}': {value:?}"
        ));
    }
    Ok(())
}

/// Compute a lowercase hex SHA-256 digest of `bytes`.
pub fn sha256_hex(bytes: &[u8]) -> String {
    let digest = Sha256::digest(bytes);
    let mut out = String::with_capacity(64);
    for byte in digest {
        use std::fmt::Write as _;
        let _ = write!(&mut out, "{byte:02x}");
    }
    out
}

/// Compute a lowercase hex SHA-256 digest of a file on disk using streaming I/O
/// (constant memory footprint regardless of output size).
pub fn sha256_file(path: &Path) -> Result<String, String> {
    let mut file = std::fs::File::open(path)
        .map_err(|e| format!("failed to open '{}' for hashing: {e}", path.display()))?;
    let mut hasher = Sha256::new();
    std::io::copy(&mut file, &mut hasher)
        .map_err(|e| format!("failed to read '{}' for hashing: {e}", path.display()))?;
    let digest = hasher.finalize();
    let mut out = String::with_capacity(64);
    for byte in digest {
        use std::fmt::Write as _;
        let _ = write!(&mut out, "{byte:02x}");
    }
    Ok(out)
}

/// Canonical SHA-256 of sorted effective parameters + sorted base CLI defines.
pub fn canonical_inputs_sha256(
    effective_json: &serde_json::Map<String, serde_json::Value>,
    base_defines: &[(String, String)],
) -> String {
    let mut sorted_map = serde_json::Map::new();
    let mut keys: Vec<&String> = effective_json.keys().collect();
    keys.sort();
    for k in keys {
        sorted_map.insert(k.clone(), effective_json[k].clone());
    }
    let mut sorted_defines = base_defines.to_vec();
    sorted_defines.sort();
    let payload = serde_json::json!({
        "effective_inputs": sorted_map,
        "defines": sorted_defines,
    });
    let bytes = serde_json::to_vec(&payload).unwrap_or_default();
    sha256_hex(&bytes)
}

#[cfg(test)]
mod tests {
    use super::*;
    use animatix::timeline::{InputSpec, WorkInputType};

    fn sample_schema() -> WorkInputSchema {
        WorkInputSchema::new(vec![
            InputSpec {
                name: "title".into(),
                ty: WorkInputType::Str,
                default: Some(Value::Str("Default".into())),
                min: None,
                max: None,
                options: Vec::new(),
                description: None,
            },
            InputSpec {
                name: "count".into(),
                ty: WorkInputType::Int,
                default: None,
                min: Some(1.0),
                max: Some(10.0),
                options: Vec::new(),
                description: None,
            },
            InputSpec {
                name: "quarter".into(),
                ty: WorkInputType::Enum,
                default: Some(Value::Str("Q1".into())),
                min: None,
                max: None,
                options: vec!["Q1".into(), "Q2".into(), "Q3".into(), "Q4".into()],
                description: None,
            },
        ])
    }

    #[test]
    fn rfc4180_csv_handles_quotes_newlines_and_default_fallbacks() {
        let csv = "\u{feff}id,title,count,quarter\r\nq1,\"Hello, \"\"World\"\"\nLine 2\",4,Q2\r\nq2,,7,\r\nq3,\"\",2,Q4\r\n";
        let schema = sample_schema();
        let items = load_batch_dataset(Path::new("batch.csv"), csv, &schema, &BTreeMap::new(), &[])
            .expect("valid CSV batch");
        assert_eq!(items.len(), 3);
        assert_eq!(items[0].0, "q1");
        assert_eq!(
            items[0].2["title"],
            serde_json::Value::String("Hello, \"World\"\nLine 2".into())
        );
        assert_eq!(items[0].2["count"], serde_json::json!(4));
        assert_eq!(items[0].2["quarter"], serde_json::json!("Q2"));

        // Unquoted empty cells fall back to declared defaults.
        assert_eq!(items[1].0, "q2");
        assert_eq!(items[1].2["title"], serde_json::json!("Default"));
        assert_eq!(items[1].2["quarter"], serde_json::json!("Q1"));

        // Quoted `""` overrides string with literal empty string.
        assert_eq!(items[2].0, "q3");
        assert_eq!(items[2].2["title"], serde_json::json!(""));
    }

    #[test]
    fn output_template_rejects_path_traversal_and_formats_padded_indices() {
        let mut eff = serde_json::Map::new();
        eff.insert("quarter".into(), serde_json::json!("Q3"));
        let ok = resolve_batch_output_path(
            Some(Path::new("renders/{index:04}_{id}_{quarter}.{ext}")),
            Path::new("deck.amx"),
            "png",
            7,
            "apac",
            &eff,
        )
        .expect("safe template");
        assert_eq!(ok, PathBuf::from("renders/0007_apac_Q3.png"));

        for bad_id in ["../evil", "a/b", "a\\b", "..", "C:evil"] {
            let err = resolve_batch_output_path(
                Some(Path::new("renders/{id}.png")),
                Path::new("deck.amx"),
                "png",
                0,
                bad_id,
                &eff,
            )
            .expect_err("must reject traversal");
            assert!(err.contains("unsafe"), "unexpected error: {err}");
        }
    }
}
