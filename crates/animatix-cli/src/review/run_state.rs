//! Non-overwriting audit run directories and rollback state.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

#[derive(Serialize, Deserialize, Clone, Debug, Default)]
pub(crate) struct RunState {
    pub rounds: Vec<RunRound>,
    pub best_round: Option<BestRound>,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub(crate) struct RunRound {
    pub round: usize,
    pub errors: usize,
    pub warnings: usize,
    pub round_dir: String,
    pub source_snapshot: String,
    pub source_sha256: String,
    pub imports_sha256: BTreeMap<String, String>,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub(crate) struct BestRound {
    pub round: usize,
    pub errors: usize,
    pub warnings: usize,
    pub source_snapshot: String,
}

/// Command-facing run metadata embedded in the audit report.
#[derive(Clone, Debug)]
pub(crate) struct RunOutcome {
    pub run_dir: PathBuf,
    pub receipt_path: PathBuf,
    pub round: usize,
    pub best_round: BestRound,
}

pub(crate) struct RunWorkspace {
    root: PathBuf,
    pub round: usize,
    pub round_dir: PathBuf,
    pub snapshot_dir: PathBuf,
    pub receipt_path: PathBuf,
    state: RunState,
}

impl RunWorkspace {
    pub(crate) fn prepare(
        input: &Path,
        requested: Option<&Path>,
        default_enabled: bool,
    ) -> Result<Option<Self>, String> {
        let root = if let Some(path) = requested {
            path.to_path_buf()
        } else if default_enabled {
            default_run_dir(input)?
        } else {
            return Ok(None);
        };
        std::fs::create_dir_all(&root)
            .map_err(|error| format!("cannot create run directory {}: {error}", root.display()))?;
        let state_path = root.join("state.json");
        let state = if state_path.exists() {
            let source = std::fs::read_to_string(&state_path).map_err(|error| {
                format!("cannot read run state {}: {error}", state_path.display())
            })?;
            serde_json::from_str(&source).map_err(|error| {
                format!("cannot parse run state {}: {error}", state_path.display())
            })?
        } else {
            RunState::default()
        };
        let round = next_round(&root, &state)?;
        let round_dir = root.join(format!("round-{round}"));
        std::fs::create_dir(&round_dir).map_err(|error| {
            format!("cannot allocate round directory {}: {error}", round_dir.display())
        })?;
        let snapshot_dir = round_dir.join("source_snapshot");
        std::fs::create_dir_all(&snapshot_dir).map_err(|error| {
            format!("cannot create source snapshot {}: {error}", snapshot_dir.display())
        })?;
        Ok(Some(Self {
            root,
            round,
            receipt_path: round_dir.join("receipt.json"),
            round_dir,
            snapshot_dir,
            state,
        }))
    }

    pub(crate) fn root(&self) -> &Path {
        &self.root
    }

    pub(crate) fn snapshot_sources(
        &self,
        input: &Path,
        entry_source: &str,
        loaded_paths: impl IntoIterator<Item = PathBuf>,
    ) -> Result<(String, BTreeMap<String, String>), String> {
        let source_sha256 = hash_bytes(entry_source.as_bytes());
        let entry_name = input.file_name().and_then(|name| name.to_str()).unwrap_or("entry.amx");
        write_file(&self.snapshot_dir.join(entry_name), entry_source.as_bytes())?;

        let entry_parent = input.parent().unwrap_or_else(|| Path::new("."));
        let (imports, snapshots) = collect_imports(input, loaded_paths)?;
        for (path, digest) in &snapshots {
            let relative = relative_snapshot_path(entry_parent, path, digest);
            let destination = self.snapshot_dir.join(&relative);
            let bytes = read_imported_source(path)?;
            write_file(&destination, &bytes)?;
        }
        Ok((source_sha256, imports))
    }

    pub(crate) fn best_round(&self, candidate: &RunRound) -> BestRound {
        let best = self
            .state
            .rounds
            .iter()
            .min_by_key(|round| (round.errors, round.warnings, round.round))
            .map(best_from_round)
            .unwrap_or_else(|| best_from_round(candidate));
        let candidate_best = best_from_round(candidate);
        if (candidate.errors, candidate.warnings) < (best.errors, best.warnings) {
            candidate_best
        } else {
            best
        }
    }

    pub(crate) fn write_receipt(&self, receipt: &serde_json::Value) -> Result<(), String> {
        let content = serde_json::to_string_pretty(receipt)
            .map_err(|error| format!("cannot serialize audit receipt: {error}"))?;
        write_file(&self.receipt_path, content.as_bytes())
    }

    pub(crate) fn commit_round(&mut self, round: RunRound, best: BestRound) -> Result<(), String> {
        self.state.rounds.push(round);
        self.state.best_round = Some(best);
        let path = self.root.join("state.json");
        let content = serde_json::to_string_pretty(&self.state)
            .map_err(|error| format!("cannot serialize run state: {error}"))?;
        write_file(&path, content.as_bytes())
    }
}

fn best_from_round(round: &RunRound) -> BestRound {
    BestRound {
        round: round.round,
        errors: round.errors,
        warnings: round.warnings,
        source_snapshot: round.source_snapshot.clone(),
    }
}

fn next_round(root: &Path, state: &RunState) -> Result<usize, String> {
    let recorded = state.rounds.iter().map(|round| round.round).max().unwrap_or(0);
    let mut existing = 0;
    for entry in std::fs::read_dir(root)
        .map_err(|error| format!("cannot inspect run directory {}: {error}", root.display()))?
    {
        let entry =
            entry.map_err(|error| format!("cannot inspect run directory entry: {error}"))?;
        let name = entry.file_name();
        let name = name.to_string_lossy();
        if let Some(raw) = name.strip_prefix("round-")
            && let Ok(round) = raw.parse::<usize>()
        {
            existing = existing.max(round);
        }
    }
    Ok(recorded.max(existing) + 1)
}

fn default_run_dir(input: &Path) -> Result<PathBuf, String> {
    let stem = input.file_stem().and_then(|stem| stem.to_str()).unwrap_or("audit");
    let stamp = utc_timestamp(SystemTime::now())?;
    let base = PathBuf::from(".animatix-runs");
    let mut candidate = base.join(format!("{stem}-{stamp}"));
    let mut suffix = 2;
    while candidate.exists() {
        candidate = base.join(format!("{stem}-{stamp}-{suffix}"));
        suffix += 1;
    }
    Ok(candidate)
}

fn relative_snapshot_path(entry_parent: &Path, path: &Path, digest: &str) -> PathBuf {
    if let Ok(relative) = path.strip_prefix(entry_parent) {
        return relative.to_path_buf();
    }
    let name = path.file_name().and_then(|name| name.to_str()).unwrap_or("import.amx");
    PathBuf::from("external").join(format!("{}-{name}", &digest[..12.min(digest.len())]))
}

fn same_path(a: &Path, b: &Path) -> bool {
    match (a.canonicalize(), b.canonicalize()) {
        (Ok(a), Ok(b)) => a == b,
        _ => a == b,
    }
}

fn write_file(path: &Path, bytes: &[u8]) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)
            .map_err(|error| format!("cannot create {}: {error}", parent.display()))?;
    }
    std::fs::write(path, bytes).map_err(|error| format!("cannot write {}: {error}", path.display()))
}

pub(crate) fn hash_bytes(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}

/// Hash every imported source in the loaded module graph, keyed by the path as
/// the graph reported it. The entry itself is excluded.
pub(crate) fn hash_imports(
    input: &Path,
    paths: impl IntoIterator<Item = PathBuf>,
) -> Result<BTreeMap<String, String>, String> {
    Ok(collect_imports(input, paths)?.0)
}

type ImportSources = (BTreeMap<String, String>, Vec<(PathBuf, String)>);

fn collect_imports(
    input: &Path,
    paths: impl IntoIterator<Item = PathBuf>,
) -> Result<ImportSources, String> {
    let mut imports = BTreeMap::new();
    let mut snapshots = Vec::new();
    let mut seen = BTreeSet::new();
    for path in paths {
        if same_path(&path, input) || !seen.insert(path.clone()) {
            continue;
        }
        let bytes = read_imported_source(&path)?;
        let digest = hash_bytes(&bytes);
        imports.insert(path.display().to_string(), digest.clone());
        snapshots.push((path, digest));
    }
    Ok((imports, snapshots))
}

fn utc_timestamp(time: SystemTime) -> Result<String, String> {
    let seconds = time
        .duration_since(UNIX_EPOCH)
        .map_err(|error| format!("system clock is before the Unix epoch: {error}"))?
        .as_secs();
    let (year, month, day, hour, minute, second) = civil_utc(seconds);
    Ok(format!("{year:04}{month:02}{day:02}-{hour:02}{minute:02}{second:02}"))
}

/// Convert Unix seconds to a proleptic Gregorian UTC civil date.
fn civil_utc(seconds: u64) -> (i64, u32, u32, u32, u32, u32) {
    let days = (seconds / 86_400) as i64;
    let rem = seconds % 86_400;
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let mut year = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = mp + if mp < 10 { 3 } else { -9 };
    year += i64::from(month <= 2);
    (
        year,
        month as u32,
        day as u32,
        (rem / 3_600) as u32,
        ((rem % 3_600) / 60) as u32,
        (rem % 60) as u32,
    )
}

fn read_imported_source(path: &Path) -> Result<Vec<u8>, String> {
    if let Some(embedded) = animatix_syntax::module::std_modules::std_source_for_virtual_path(path)
    {
        return Ok(embedded.as_bytes().to_vec());
    }
    std::fs::read(path)
        .map_err(|error| format!("cannot read imported source {}: {error}", path.display()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn utc_civil_date_known_vectors() {
        assert_eq!(civil_utc(0), (1970, 1, 1, 0, 0, 0));
        assert_eq!(civil_utc(1_704_067_199), (2023, 12, 31, 23, 59, 59));
        assert_eq!(civil_utc(1_704_067_200), (2024, 1, 1, 0, 0, 0));
        assert_eq!(civil_utc(1_735_689_599), (2024, 12, 31, 23, 59, 59));
    }

    #[test]
    fn best_round_prefers_lower_counts_then_earlier_round() {
        let state = RunState {
            rounds: vec![
                round(2, 1, 4, "round-2"),
                round(1, 1, 2, "round-1"),
                round(3, 1, 2, "round-3"),
            ],
            best_round: None,
        };
        let best = state
            .rounds
            .iter()
            .min_by_key(|round| (round.errors, round.warnings, round.round))
            .map(best_from_round)
            .unwrap();
        assert_eq!(best.round, 1);
    }

    fn round(number: usize, errors: usize, warnings: usize, dir: &str) -> RunRound {
        RunRound {
            round: number,
            errors,
            warnings,
            round_dir: dir.into(),
            source_snapshot: format!("{dir}/source_snapshot"),
            source_sha256: "source".into(),
            imports_sha256: BTreeMap::new(),
        }
    }
}
