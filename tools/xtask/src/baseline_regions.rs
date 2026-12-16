//! Region-scoped visual baseline thresholds, sidecar discovery, and partitioned pixel diffs.

use std::path::{Path, PathBuf};

use serde_json::{Map, Value, json};

/// One region-scoped pixel diff budget.
#[derive(Clone, Debug, PartialEq)]
pub struct RegionSpec {
    pub label: String,
    pub x: u32,
    pub y: u32,
    pub w: u32,
    pub h: u32,
    pub max_diff: f64,
    pub tolerance: Option<f64>,
}

impl RegionSpec {
    /// Validate dimensions and numeric bounds.
    pub fn validate(&self) -> Result<(), String> {
        if self.label.trim().is_empty() {
            return Err("region label must not be empty".to_string());
        }
        if self.w == 0 || self.h == 0 {
            return Err(format!("region '{}' must have non-zero width and height", self.label));
        }
        if !self.max_diff.is_finite() || !(0.0..=1.0).contains(&self.max_diff) {
            return Err(format!(
                "region '{}' max_diff must be in [0.0, 1.0], got {}",
                self.label, self.max_diff
            ));
        }
        if let Some(tol) = self.tolerance
            && (!tol.is_finite() || !(0.0..=1.0).contains(&tol))
        {
            return Err(format!(
                "region '{}' tolerance must be in [0.0, 1.0], got {tol}",
                self.label
            ));
        }
        Ok(())
    }

    /// True if pixel `(px, py)` lies inside this region rectangle.
    pub fn contains(&self, px: u32, py: u32) -> bool {
        px >= self.x
            && py >= self.y
            && px < self.x.saturating_add(self.w)
            && py < self.y.saturating_add(self.h)
    }

    /// Serialize this region spec into a JSON object.
    pub fn to_json_value(&self) -> Value {
        let mut map = Map::new();
        map.insert("label".to_string(), json!(self.label));
        map.insert("x".to_string(), json!(self.x));
        map.insert("y".to_string(), json!(self.y));
        map.insert("w".to_string(), json!(self.w));
        map.insert("h".to_string(), json!(self.h));
        map.insert("max_diff".to_string(), json!(self.max_diff));
        if let Some(tol) = self.tolerance {
            map.insert("tolerance".to_string(), json!(tol));
        }
        Value::Object(map)
    }

    /// Parse and validate one region spec from a JSON object.
    pub fn from_json_value(value: &Value) -> Result<Self, String> {
        let obj = value
            .as_object()
            .ok_or_else(|| "region entry must be a JSON object".to_string())?;
        let read_u32 = |field: &str| -> Result<u32, String> {
            let n = obj
                .get(field)
                .and_then(Value::as_u64)
                .ok_or_else(|| format!("region missing non-negative integer '{field}'"))?;
            u32::try_from(n).map_err(|_| format!("region '{field}' exceeds u32 range"))
        };
        let x = read_u32("x")?;
        let y = read_u32("y")?;
        let w = read_u32("w")?;
        let h = read_u32("h")?;
        let max_diff = obj
            .get("max_diff")
            .and_then(Value::as_f64)
            .ok_or_else(|| "region missing numeric 'max_diff'".to_string())?;
        let tolerance = match obj.get("tolerance") {
            None | Some(Value::Null) => None,
            Some(v) => {
                Some(v.as_f64().ok_or_else(|| "region 'tolerance' must be a number".to_string())?)
            },
        };
        let label = match obj.get("label").and_then(Value::as_str) {
            Some(s) if !s.trim().is_empty() => s.trim().to_string(),
            _ => format!("region_{x}_{y}_{w}x{h}"),
        };
        let spec = Self {
            label,
            x,
            y,
            w,
            h,
            max_diff,
            tolerance,
        };
        spec.validate()?;
        Ok(spec)
    }
}

/// Serialize a slice of region specs to a JSON array.
pub fn regions_to_json_value(regions: &[RegionSpec]) -> Value {
    Value::Array(regions.iter().map(RegionSpec::to_json_value).collect())
}

/// Parse a JSON array (or `{ "regions": [...] }` object) into validated region specs.
pub fn regions_from_json_value(value: &Value) -> Result<Vec<RegionSpec>, String> {
    let items = if let Some(arr) = value.as_array() {
        arr
    } else if let Some(arr) = value.get("regions").and_then(Value::as_array) {
        arr
    } else {
        return Err(
            "expected a JSON array of regions or an object with a 'regions' array".to_string()
        );
    };
    items.iter().map(RegionSpec::from_json_value).collect()
}

/// Parse `--region [label=]x,y,w,h:max_diff[@tolerance]`.
pub fn parse_region_spec(raw: &str) -> Result<RegionSpec, String> {
    let trimmed = raw.trim();
    let (rect_and_label, budget_part) = trimmed.split_once(':').ok_or_else(|| {
        format!("expected '[label=]x,y,w,h:max_diff[@tolerance]', got '{trimmed}'")
    })?;

    let (explicit_label, rect_part) = match rect_and_label.split_once('=') {
        Some((label, rect)) => (Some(label.trim()), rect.trim()),
        None => (None, rect_and_label.trim()),
    };

    let coords: Vec<u32> = rect_part
        .split(',')
        .map(|part| {
            part.trim()
                .parse::<u32>()
                .map_err(|_| format!("invalid coordinate '{part}' in region '{trimmed}'"))
        })
        .collect::<Result<Vec<_>, _>>()?;
    if coords.len() != 4 {
        return Err(format!("expected 4 coordinates x,y,w,h in '{trimmed}'"));
    }
    let (x, y, w, h) = (coords[0], coords[1], coords[2], coords[3]);

    let (max_diff_str, tolerance) = match budget_part.split_once('@') {
        Some((diff_s, tol_s)) => {
            let tol = tol_s
                .trim()
                .parse::<f64>()
                .map_err(|_| format!("invalid tolerance '{tol_s}' in region '{trimmed}'"))?;
            (diff_s.trim(), Some(tol))
        },
        None => (budget_part.trim(), None),
    };
    let max_diff = max_diff_str
        .parse::<f64>()
        .map_err(|_| format!("invalid max_diff '{max_diff_str}' in region '{trimmed}'"))?;

    let label = explicit_label
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .unwrap_or_else(|| format!("region_{x}_{y}_{w}x{h}"));

    let spec = RegionSpec {
        label,
        x,
        y,
        w,
        h,
        max_diff,
        tolerance,
    };
    spec.validate()?;
    Ok(spec)
}

/// Load and validate a JSON regions sidecar (`{ "regions": [...] }` or `[...]`).
pub fn load_regions_file(path: &Path) -> Result<Vec<RegionSpec>, String> {
    let raw = std::fs::read_to_string(path)
        .map_err(|e| format!("cannot read regions file {}: {e}", path.display()))?;
    let parsed: Value = serde_json::from_str(&raw)
        .map_err(|e| format!("invalid regions JSON in {}: {e}", path.display()))?;
    regions_from_json_value(&parsed)
}

/// Auto-discover `<stem>.baseline.json` beside `input` or `snapshots/<key>/regions.json`.
pub fn auto_discover_sidecar(input: &Path, snapshots_dir: &Path) -> Option<PathBuf> {
    let stem_sidecar = input.with_extension("baseline.json");
    if stem_sidecar.is_file() {
        return Some(stem_sidecar);
    }
    let snapshot_sidecar = snapshots_dir.join("regions.json");
    if snapshot_sidecar.is_file() {
        return Some(snapshot_sidecar);
    }
    None
}

/// Resolve the effective region list from `--regions-file`, auto-discovered sidecars,
/// `manifest.json` persisted regions, and repeatable `--region` CLI overrides.
pub fn resolve_regions(
    input: &Path,
    snapshots_dir: &Path,
    cli_regions: &[RegionSpec],
    regions_file: Option<&Path>,
    manifest_regions: &[RegionSpec],
) -> Result<Vec<RegionSpec>, String> {
    let mut resolved = if let Some(path) = regions_file {
        load_regions_file(path)?
    } else if let Some(sidecar) = auto_discover_sidecar(input, snapshots_dir) {
        load_regions_file(&sidecar)?
    } else {
        manifest_regions.to_vec()
    };

    for cli in cli_regions {
        cli.validate()?;
        if let Some(existing) = resolved.iter_mut().find(|r| r.label == cli.label) {
            *existing = cli.clone();
        } else {
            resolved.push(cli.clone());
        }
    }
    Ok(resolved)
}

/// Per-region pixel comparison measurement.
#[derive(Clone, Debug, PartialEq)]
pub struct RegionDiffResult {
    pub label: String,
    pub rect: [u32; 4],
    pub changed_fraction: f32,
    pub max_diff: f64,
    pub tolerance: f64,
    pub exceeded: bool,
}

impl RegionDiffResult {
    /// Serialize this region diff result into a JSON object.
    pub fn to_json_value(&self) -> Value {
        json!({
            "label": self.label,
            "rect": self.rect,
            "changed_fraction": self.changed_fraction,
            "max_diff": self.max_diff,
            "tolerance": self.tolerance,
            "exceeded": self.exceeded,
        })
    }
}

/// Partitioned frame comparison result across scoped regions and unscoped canvas.
#[derive(Clone, Debug)]
pub struct PartitionedDiff {
    pub whole_changed_fraction: f32,
    pub unscoped_changed_fraction: f32,
    #[cfg_attr(not(test), allow(dead_code))]
    pub unscoped_exceeded: bool,
    pub region_results: Vec<RegionDiffResult>,
    pub has_diff: bool,
}

fn pixel_differs(a: [u8; 4], b: [u8; 4], tol: u8) -> bool {
    a[..3].iter().zip(&b[..3]).any(|(x, y)| x.abs_diff(*y) > tol)
}

fn to_u8_tol(tolerance: f64) -> u8 {
    (tolerance.clamp(0.0, 1.0) * 255.0).round() as u8
}

/// Compare two RGBA8 frames partitioned into scoped regions and unscoped canvas.
pub fn compare_partitioned(
    width: u32,
    height: u32,
    cur_rgba: &[u8],
    base_rgba: &[u8],
    default_tolerance: f64,
    unscoped_threshold: f64,
    regions: &[RegionSpec],
) -> PartitionedDiff {
    let default_tol = to_u8_tol(default_tolerance);
    let region_tols: Vec<u8> = regions
        .iter()
        .map(|r| to_u8_tol(r.tolerance.unwrap_or(default_tolerance)))
        .collect();
    let mut region_totals = vec![0u32; regions.len()];
    let mut region_diffs = vec![0u32; regions.len()];

    let mut whole_diff = 0u32;
    let mut unscoped_total = 0u32;
    let mut unscoped_diff = 0u32;

    for y in 0..height {
        for x in 0..width {
            let i = ((y as usize * width as usize) + x as usize) * 4;
            let cur_p = [
                cur_rgba[i],
                cur_rgba[i + 1],
                cur_rgba[i + 2],
                cur_rgba[i + 3],
            ];
            let base_p = [
                base_rgba[i],
                base_rgba[i + 1],
                base_rgba[i + 2],
                base_rgba[i + 3],
            ];
            let default_differed = pixel_differs(cur_p, base_p, default_tol);
            if default_differed {
                whole_diff += 1;
            }

            let mut covered = false;
            for (idx, region) in regions.iter().enumerate() {
                if region.contains(x, y) {
                    covered = true;
                    region_totals[idx] += 1;
                    if pixel_differs(cur_p, base_p, region_tols[idx]) {
                        region_diffs[idx] += 1;
                    }
                }
            }
            if !covered {
                unscoped_total += 1;
                if default_differed {
                    unscoped_diff += 1;
                }
            }
        }
    }

    let total_pixels = (width as f32 * height as f32).max(1.0);
    let whole_changed_fraction = whole_diff as f32 / total_pixels;
    let unscoped_changed_fraction = if unscoped_total == 0 {
        0.0
    } else {
        unscoped_diff as f32 / unscoped_total as f32
    };
    let unscoped_exceeded =
        unscoped_total > 0 && f64::from(unscoped_changed_fraction) > unscoped_threshold;

    let mut any_region_exceeded = false;
    let region_results: Vec<RegionDiffResult> = regions
        .iter()
        .enumerate()
        .map(|(idx, r)| {
            let changed = if region_totals[idx] == 0 {
                0.0
            } else {
                region_diffs[idx] as f32 / region_totals[idx] as f32
            };
            let exceeded = f64::from(changed) > r.max_diff;
            any_region_exceeded |= exceeded;
            RegionDiffResult {
                label: r.label.clone(),
                rect: [r.x, r.y, r.w, r.h],
                changed_fraction: changed,
                max_diff: r.max_diff,
                tolerance: r.tolerance.unwrap_or(default_tolerance),
                exceeded,
            }
        })
        .collect();

    let has_diff = if regions.is_empty() {
        f64::from(whole_changed_fraction) > unscoped_threshold
    } else {
        unscoped_exceeded || any_region_exceeded
    };

    PartitionedDiff {
        whole_changed_fraction,
        unscoped_changed_fraction,
        unscoped_exceeded,
        region_results,
        has_diff,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_cli_region_specs_with_and_without_label_and_tolerance() {
        let labeled = parse_region_spec("hero=10,20,100,50:0.05@0.04").unwrap();
        assert_eq!(labeled.label, "hero");
        assert_eq!((labeled.x, labeled.y, labeled.w, labeled.h), (10, 20, 100, 50));
        assert!((labeled.max_diff - 0.05).abs() < 1e-9);
        assert_eq!(labeled.tolerance, Some(0.04));

        let unlabeled = parse_region_spec("0,0,64,32:0.01").unwrap();
        assert_eq!(unlabeled.label, "region_0_0_64x32");
        assert_eq!(unlabeled.tolerance, None);

        assert!(parse_region_spec("bad=1,2,0,4:0.01").is_err());
        assert!(parse_region_spec("1,2,3:0.01").is_err());
        assert!(parse_region_spec("1,2,3,4:1.5").is_err());
    }

    #[test]
    fn json_roundtrip_preserves_region_specs_for_manifest_persistence() {
        let specs = vec![
            parse_region_spec("plot=10,20,300,200:0.05@0.03").unwrap(),
            parse_region_spec("legend=320,20,100,80:0.01").unwrap(),
        ];
        let serialized = regions_to_json_value(&specs);
        let parsed = regions_from_json_value(&serialized).unwrap();
        assert_eq!(parsed, specs);
    }

    #[test]
    fn auto_discovers_stem_and_snapshot_sidecars_and_applies_cli_overrides() {
        let dir = tempfile::tempdir().unwrap();
        let scene = dir.path().join("demo.amx");
        std::fs::write(&scene, "").unwrap();
        let snap_dir = dir.path().join("snapshots/demo");
        std::fs::create_dir_all(&snap_dir).unwrap();

        // 1. snapshots/<key>/regions.json fallback
        let snap_regions = snap_dir.join("regions.json");
        std::fs::write(
            &snap_regions,
            json!({
                "regions": [{ "label": "chart", "x": 0, "y": 0, "w": 10, "h": 10, "max_diff": 0.05 }]
            })
            .to_string(),
        )
        .unwrap();
        let resolved = resolve_regions(&scene, &snap_dir, &[], None, &[]).unwrap();
        assert_eq!(resolved.len(), 1);
        assert_eq!(resolved[0].label, "chart");

        // 2. <stem>.baseline.json takes precedence over snapshots/<key>/regions.json
        let stem_sidecar = dir.path().join("demo.baseline.json");
        std::fs::write(
            &stem_sidecar,
            json!([
                { "label": "title", "x": 2, "y": 2, "w": 8, "h": 4, "max_diff": 0.02 }
            ])
            .to_string(),
        )
        .unwrap();
        let cli_override = parse_region_spec("title=2,2,8,4:0.10").unwrap();
        let resolved = resolve_regions(&scene, &snap_dir, &[cli_override], None, &[]).unwrap();
        assert_eq!(resolved.len(), 1);
        assert_eq!(resolved[0].label, "title");
        assert!((resolved[0].max_diff - 0.10).abs() < 1e-9);
    }

    #[test]
    fn partitioned_diff_isolates_region_budget_from_strict_unscoped_canvas() {
        let w = 10u32;
        let h = 10u32;
        let base = vec![0u8; (w * h * 4) as usize];
        let mut cur = base.clone();

        // Modify 4 pixels inside region [0..5, 0..5] (4/25 = 0.16)
        for x in 0..4 {
            let idx = (x as usize) * 4;
            cur[idx] = 255;
        }

        let region = parse_region_spec("plot=0,0,5,5:0.20").unwrap();
        let pass_diff =
            compare_partitioned(w, h, &cur, &base, 0.02, 0.001, std::slice::from_ref(&region));
        assert!(!pass_diff.has_diff, "within region budget and 0 unscoped diff should pass");
        assert!(!pass_diff.unscoped_exceeded);
        assert!((pass_diff.region_results[0].changed_fraction - 0.16).abs() < 1e-4);

        // Now modify 1 pixel outside the region -> unscoped canvas exceeds strict 0.001 threshold!
        let outside_idx = ((8 * w + 8) as usize) * 4;
        cur[outside_idx] = 255;
        let fail_unscoped = compare_partitioned(w, h, &cur, &base, 0.02, 0.001, &[region]);
        assert!(fail_unscoped.has_diff);
        assert!(fail_unscoped.unscoped_exceeded);
        assert!(!fail_unscoped.region_results[0].exceeded);
    }
}
