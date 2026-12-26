//! Chapter cache management, OS user cache resolution, `.gitignore`, LRU eviction, and input digests.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use animatix_syntax::ast::Stmt;
use animatix_syntax::module::ModuleGraph;
use animatix_syntax::token::LineIndex;
use sha2::{Digest, Sha256};

/// Maximum retained cache size for `.mp4`/`.m4a` artifacts before LRU eviction.
pub(super) const MAX_CACHE_BYTES: u64 = 2 * 1024 * 1024 * 1024; // 2 GiB

/// Resolve the OS user cache directory for incremental chapter artifacts.
pub(super) fn default_cache_dir() -> PathBuf {
    animatix_core::paths::cache_dir().join("chapters")
}

/// Ensure the cache directory exists and contains a `.gitignore` ignoring everything.
pub(super) fn ensure_cache_dir(cache: &Path) -> Result<(), String> {
    std::fs::create_dir_all(cache)
        .map_err(|err| format!("cannot create cache {}: {err}", cache.display()))?;
    let gitignore = cache.join(".gitignore");
    if !gitignore.exists() {
        let _ = std::fs::write(&gitignore, "*\n");
    }
    Ok(())
}

/// Lightweight LRU eviction pass capping cached `.mp4`/`.m4a` artifacts at `max_bytes`.
/// Entries inside `.render-*` staging directories are never evicted.
pub(super) fn evict_lru(cache: &Path, max_bytes: u64) {
    let Ok(read_dir) = std::fs::read_dir(cache) else {
        return;
    };
    let mut entries: Vec<(PathBuf, u64, SystemTime)> = Vec::new();
    let mut total_bytes: u64 = 0;

    for entry in read_dir.flatten() {
        let path = entry.path();
        if !path.is_file() {
            continue;
        }
        let ext = path.extension().and_then(|e| e.to_str()).unwrap_or("");
        if ext != "mp4" && ext != "m4a" {
            continue;
        }
        if let Ok(meta) = entry.metadata() {
            let len = meta.len();
            let modified = meta.modified().unwrap_or(SystemTime::UNIX_EPOCH);
            total_bytes = total_bytes.saturating_add(len);
            entries.push((path, len, modified));
        }
    }

    if total_bytes <= max_bytes {
        return;
    }

    // Oldest first.
    entries.sort_by_key(|(_, _, modified)| *modified);
    for (path, len, _) in entries {
        if total_bytes <= max_bytes {
            break;
        }
        if std::fs::remove_file(&path).is_ok() {
            let checksum = checksum_path(&path);
            let _ = std::fs::remove_file(&checksum);
            total_bytes = total_bytes.saturating_sub(len);
            tracing::debug!("Evicted cached artifact {}", path.display());
        }
    }
}

pub(super) fn checksum_path(path: &Path) -> PathBuf {
    let mut name = path.file_name().unwrap_or_default().to_os_string();
    name.push(".sha256");
    path.with_file_name(name)
}

/// Touch mtime on cache hit so LRU eviction treats recently used entries as fresh.
fn touch_mtime(path: &Path) {
    if let Ok(file) = std::fs::File::options().write(true).open(path) {
        let _ = file.set_modified(SystemTime::now());
    }
}

/// Cached artifact plus its `.sha256` companion.
pub(super) struct CacheEntry {
    pub(super) path: PathBuf,
}

impl CacheEntry {
    pub(super) fn new(path: PathBuf) -> Self {
        Self { path }
    }

    fn checksum(&self) -> PathBuf {
        checksum_path(&self.path)
    }

    pub(super) fn valid(&self) -> bool {
        let Ok(expected) = std::fs::read_to_string(self.checksum()) else {
            return false;
        };
        let expected = expected.trim();
        match (self.path.metadata(), file_hash(&self.path)) {
            (Ok(meta), Ok(actual)) => meta.len() > 0 && actual == expected,
            _ => false,
        }
    }

    pub(super) fn publish(&self, staged: &Path) -> Result<(), String> {
        let checksum = staged.with_file_name(format!(
            "{}.sha256",
            staged.file_name().unwrap_or_default().to_string_lossy()
        ));
        std::fs::write(&checksum, format!("{}\n", file_hash(staged)?))
            .map_err(|err| format!("cannot write {}: {err}", checksum.display()))?;
        std::fs::rename(staged, &self.path)
            .map_err(|err| format!("cannot publish {}: {err}", self.path.display()))?;
        std::fs::rename(&checksum, self.checksum())
            .map_err(|err| format!("cannot publish checksum: {err}"))
    }
}

pub(super) fn export_cached(
    entry: &CacheEntry,
    inputs: &mut InputDigests,
    label: &str,
    render: impl FnOnce(&Path) -> Result<(), String>,
    validate: impl FnOnce(&Path) -> Result<(), String>,
) -> Result<PathBuf, String> {
    if entry.valid() {
        touch_mtime(&entry.path);
        tracing::info!("Reuse {label}");
        return Ok(entry.path.clone());
    }
    tracing::info!("Render {label}");
    let parent = entry
        .path
        .parent()
        .ok_or_else(|| "cache entry has no parent directory".to_string())?;
    let staging_dir = tempfile::Builder::new()
        .prefix(".render-")
        .tempdir_in(parent)
        .map_err(|err| format!("cannot create staging dir: {err}"))?;
    let staged = staging_dir.path().join(entry.path.file_name().unwrap_or_default());
    let result = (|| {
        inputs.verify()?;
        render(&staged)?;
        validate(&staged)?;
        inputs.verify()?;
        entry.publish(&staged)
    })();
    drop(staging_dir);
    result?;
    Ok(entry.path.clone())
}

#[derive(Default)]
pub(super) struct InputDigests {
    files: BTreeMap<PathBuf, String>,
}

impl InputDigests {
    pub(super) fn paths(&self) -> impl Iterator<Item = &PathBuf> {
        self.files.keys()
    }

    pub(super) fn digest(&mut self, path: &Path) -> Result<String, String> {
        if let Some(embedded) =
            animatix_syntax::module::std_modules::std_source_for_virtual_path(path)
        {
            let key = path.to_path_buf();
            if let Some(hash) = self.files.get(&key) {
                return Ok(hash.clone());
            }
            let hash = format!("{:x}", Sha256::digest(embedded.as_bytes()));
            self.files.insert(key, hash.clone());
            return Ok(hash);
        }
        let path = path
            .canonicalize()
            .map_err(|err| format!("cannot resolve {}: {err}", path.display()))?;
        if let Some(hash) = self.files.get(&path) {
            return Ok(hash.clone());
        }
        let hash = file_hash(&path)?;
        self.files.insert(path, hash.clone());
        Ok(hash)
    }

    pub(super) fn digest_source(&mut self, source: &str) -> Result<String, String> {
        if source.starts_with("data:") {
            return Ok(canonical_hash(&serde_json::Value::String(source.to_string())));
        }
        if source.starts_with("http://") || source.starts_with("https://") {
            return Err(format!("chapter export needs a local file for {source}"));
        }
        self.digest(Path::new(source))
    }

    pub(super) fn verify(&mut self) -> Result<(), String> {
        for (path, expected) in &self.files {
            if &file_hash(path)? != expected {
                return Err(format!(
                    "input changed during the export: {}. Run again.",
                    path.display()
                ));
            }
        }
        Ok(())
    }
}

pub(super) fn file_hash(path: &Path) -> Result<String, String> {
    if let Some(embedded) = animatix_syntax::module::std_modules::std_source_for_virtual_path(path)
    {
        return Ok(format!("{:x}", Sha256::digest(embedded.as_bytes())));
    }
    let bytes =
        std::fs::read(path).map_err(|err| format!("cannot read {}: {err}", path.display()))?;
    Ok(format!("{:x}", Sha256::digest(&bytes)))
}

pub(super) fn canonical_hash(value: &serde_json::Value) -> String {
    let encoded = serde_json::to_vec(value).unwrap_or_default();
    format!("{:x}", Sha256::digest(&encoded))
}

pub(super) fn hash_field(hash: &mut Sha256, bytes: &[u8]) {
    hash.update((bytes.len() as u64).to_le_bytes());
    hash.update(bytes);
}

pub(super) fn environment_snapshot() -> BTreeMap<String, String> {
    std::env::vars()
        .filter(|(name, _)| {
            name.starts_with("ANIMATIX_")
                || name.starts_with("WGPU_")
                || name.starts_with("VK_")
                || name.starts_with("FONTCONFIG_")
        })
        .collect()
}

pub(super) struct SourceInputs {
    pub(super) files: BTreeMap<PathBuf, String>,
    pub(super) shared: Sha256,
    pub(super) scenes: BTreeMap<(PathBuf, usize, usize), String>,
}

impl SourceInputs {
    pub(super) fn from_graph(graph: &ModuleGraph) -> Result<Self, String> {
        let mut result = SourceInputs {
            files: BTreeMap::new(),
            shared: Sha256::new(),
            scenes: BTreeMap::new(),
        };
        for path in graph.loaded_paths().collect::<BTreeSet<_>>() {
            let text = match animatix_syntax::module::std_modules::std_source_for_virtual_path(path)
            {
                Some(embedded) => embedded.to_string(),
                None => std::fs::read_to_string(path)
                    .map_err(|err| format!("Could not read {}: {err}", path.display()))?,
            };
            let statements = graph
                .file_ast(path)
                .ok_or_else(|| format!("Missing AST for {}", path.display()))?;
            let path = path.to_path_buf();
            result.record_module(path, &text, statements)?;
        }
        Ok(result)
    }

    fn record_module(
        &mut self,
        path: PathBuf,
        text: &str,
        statements: &[Stmt],
    ) -> Result<(), String> {
        let lines = LineIndex::new(text);
        let mut sections = Vec::new();
        let mut has_nested_shared_definitions = false;
        for stmt in statements {
            if let Stmt::Scene {
                span: Some(span),
                body,
                ..
            } = stmt
            {
                if span.start_line == 0 || span.start_col == 0 {
                    return Err(format!("Scene has unanchored source span in {}", path.display()));
                }
                let offset = lines.line_col_to_byte(
                    span.start_line.saturating_sub(1),
                    span.start_col.saturating_sub(1),
                );
                if text.as_bytes().get(offset) != Some(&b'#') {
                    return Err(format!("Scene source changed while loading {}", path.display()));
                }
                sections.push((span.start_line, span.start_col, offset));
                animatix_syntax::walk::walk_stmts(body, &mut |item| {
                    if matches!(item, Stmt::Import { .. } | Stmt::ComponentDef(..)) {
                        has_nested_shared_definitions = true;
                    }
                });
            }
        }
        let shared_end = if has_nested_shared_definitions {
            text.len()
        } else {
            sections.first().map_or(text.len(), |(_, _, offset)| *offset)
        };
        hash_field(&mut self.shared, path.as_os_str().as_encoded_bytes());
        hash_field(&mut self.shared, &text.as_bytes()[..shared_end]);
        for (index, (line, column, start)) in sections.iter().copied().enumerate() {
            let end = sections.get(index + 1).map_or(text.len(), |(_, _, offset)| *offset);
            if end < start {
                return Err(format!("Scene source changed while loading {}", path.display()));
            }
            let mut hash = Sha256::new();
            hash_field(&mut hash, path.as_os_str().as_encoded_bytes());
            hash_field(&mut hash, &text.as_bytes()[start..end]);
            self.scenes
                .insert((path.clone(), line, column), format!("{:x}", hash.finalize()));
        }
        self.files.insert(path, format!("{:x}", Sha256::digest(text)));
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn from_graph_hashes_embedded_std_modules_in_multi_scene_compositions() {
        let dir = tempfile::tempdir().expect("tempdir");
        let entry = dir.path().join("main.amx");
        std::fs::write(
            &entry,
            r#"import "std/fx"
config { canvas: (1280, 720), theme: "studio", appearance: dark }

# Intro
config { duration: 2s }
#0s
bg: Backdrop(kind: "dot_grid")
t: Text("One"), at: (50%, 50%)
play Outro [fade, 400ms]

# Outro
config { duration: 2s }
#0s
t2: Text("Two"), at: (50%, 50%)
"#,
        )
        .expect("write main.amx");

        let mut graph = ModuleGraph::new();
        graph.load_program(&entry).expect("load module graph with std/fx");
        let inputs = SourceInputs::from_graph(&graph).expect("hash virtual std/fx module");
        let std_fx_path = animatix_syntax::module::std_modules::std_virtual_path("std/fx");
        assert!(inputs.files.contains_key(&std_fx_path));
        assert_eq!(inputs.scenes.len(), 2);
    }

    #[test]
    fn input_digests_handles_embedded_std_virtual_paths() {
        let std_fx_path = animatix_syntax::module::std_modules::std_virtual_path("std/fx");
        let mut digests = InputDigests::default();
        let h1 = digests.digest(&std_fx_path).expect("digest virtual std/fx");
        let h2 = digests.digest(&std_fx_path).expect("cached virtual std/fx digest");
        assert_eq!(h1, h2);
        assert_eq!(h1.len(), 64);
        digests.verify().expect("verify virtual std/fx digest");
    }
}
