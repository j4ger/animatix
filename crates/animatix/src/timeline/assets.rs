use std::collections::{BTreeSet, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::SystemTime;

use animatix_syntax::module::{DiskSource, DiskSources};

#[cfg(not(target_arch = "wasm32"))]
use super::model_asset::MAX_MODEL_BYTES;
use super::model_asset::ModelAsset;
use crate::renderer::types::VelloPath;
use crate::timeline::image::SceneImage;

/// File metadata captured when a decoded asset is cached.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct AssetFileMetadata {
    len: u64,
    modified: Option<SystemTime>,
    #[cfg(unix)]
    identity: (u64, u64, i64, i64),
}

impl AssetFileMetadata {
    fn for_path(path: &str) -> Option<Self> {
        #[cfg(unix)]
        use std::os::unix::fs::MetadataExt;
        let metadata = std::fs::metadata(path).ok()?;
        Some(Self {
            len: metadata.len(),
            modified: metadata.modified().ok(),
            // A sync tool can preserve size and mtime when replacing a file.
            #[cfg(unix)]
            identity: (metadata.dev(), metadata.ino(), metadata.ctime(), metadata.ctime_nsec()),
        })
    }
}

#[derive(Clone, Default)]
struct DiskSourceWatch {
    loaded: DiskSources,
    consulted: DiskSources,
}

/// Centralized cache for loaded assets and the actors that reference them.
///
/// Assets are keyed by their normalized source identifier. Relative URLs are
/// resolved against the document directory first and the workspace root second
/// when one is configured, so native plugins and built-in media agree on the
/// meaning of `"img/foo.png"`. Usage tracking maps each asset to the actor
/// labels that loaded it, so GUI tooling can show asset references. Rebuilds
/// can carry an existing `Arc<AssetCache>` forward; the cache records file
/// metadata on load so only paths that changed on disk need to be reloaded.
#[derive(Clone, Default)]
pub struct AssetCache {
    document_dir: Option<PathBuf>,
    workspace_root: Option<PathBuf>,
    svg_paths: HashMap<String, Vec<VelloPath>>,
    #[cfg(feature = "svg")]
    svg_sources: HashMap<String, Arc<str>>,
    #[cfg(feature = "svg")]
    svg_nodes: HashMap<(String, String), crate::timeline::svg::ParsedSvgNode>,
    images: HashMap<String, SceneImage>,
    models: HashMap<String, Arc<ModelAsset>>,
    videos: HashMap<String, Arc<dyn super::video::VideoAsset>>,
    video_loader: Option<Arc<dyn super::video::VideoLoader>>,
    transcripts: HashMap<String, Arc<str>>,
    audio_spectra: HashMap<String, Arc<crate::timeline::audio_analysis::AudioSpectrum>>,
    font_files: HashMap<String, Arc<[u8]>>,
    project_dir: Option<PathBuf>,
    usage: HashMap<String, BTreeSet<String>>,
    metadata: HashMap<String, AssetFileMetadata>,
    disk_watch: Option<DiskSourceWatch>,
}

impl AssetCache {
    /// Create a new empty asset cache.
    pub fn new() -> Self {
        Self::default()
    }

    /// Configure base directories used to resolve relative asset URLs.
    ///
    /// Document directory wins over workspace root; absolute and remote URLs
    /// are never rewritten.
    pub fn set_base_dirs(&mut self, document_dir: Option<&Path>, workspace_root: Option<&Path>) {
        self.document_dir = document_dir.map(Path::to_path_buf);
        self.workspace_root = workspace_root.map(Path::to_path_buf);
    }

    /// Document base currently used for source-relative assets.
    pub fn document_dir(&self) -> Option<&Path> {
        self.document_dir.as_deref()
    }

    /// Set the project entry directory for explicitly declared source files.
    pub(crate) fn set_project_dir(&mut self, dir: &Path) {
        self.project_dir = Some(dir.to_path_buf());
    }

    /// Resolve a project source or font path against the entry directory.
    pub(crate) fn normalize_project_file(&self, path: &str) -> String {
        if let Some(dir) = &self.project_dir
            && !Path::new(path).is_absolute()
            && !path.contains("://")
            && !path.starts_with("data:")
        {
            return normalize_lexically(dir.join(path)).display().to_string();
        }
        self.normalize_asset_url(path)
    }

    /// Project fonts registered or read into this asset snapshot.
    pub fn project_font_paths(&self) -> impl Iterator<Item = &String> {
        self.font_files.keys()
    }

    /// Change the document base while retaining workspace fallback and decoded assets.
    pub fn set_document_dir(&mut self, document_dir: Option<&Path>) {
        self.document_dir = document_dir.map(Path::to_path_buf);
    }

    /// Normalize an asset identifier to the cache key used by the engine.
    pub fn normalize_asset_url(&self, url: &str) -> String {
        if url.is_empty()
            || url.starts_with("http://")
            || url.starts_with("https://")
            || url.starts_with("data:")
        {
            return url.to_string();
        }
        let path = Path::new(url);
        if path.is_absolute() {
            return normalize_lexically(path.to_path_buf()).display().to_string();
        }
        if let Some(document_dir) = &self.document_dir {
            return normalize_lexically(document_dir.join(path)).display().to_string();
        }
        if let Some(workspace_root) = &self.workspace_root {
            return normalize_lexically(workspace_root.join(path)).display().to_string();
        }
        normalize_lexically(PathBuf::from(path)).display().to_string()
    }

    pub(crate) fn set_disk_source_observation(&mut self, enabled: bool) {
        if enabled {
            self.disk_watch.get_or_insert_with(Default::default).consulted.clear();
        } else {
            self.disk_watch = None;
        }
    }

    /// Read revisions consulted in the current build, keyed by the original file name.
    pub fn disk_sources(&self) -> Option<&DiskSources> {
        self.disk_watch.as_ref().map(|watch| &watch.consulted)
    }

    pub(super) fn observe_disk_read(&mut self, key: &str, cached: bool) {
        let path = Path::new(key);
        let Some(watch) = &mut self.disk_watch else {
            return;
        };
        if !path.is_absolute() {
            return;
        }
        let source = if cached {
            let Some(observed) = watch.loaded.get(path) else {
                return;
            };
            observed.clone()
        } else {
            DiskSource::capture(path)
        };
        watch
            .consulted
            .entry(path.to_owned())
            .and_modify(|earlier| earlier.observe_also(&source))
            .or_insert(source);
    }

    fn finish_disk_read(&mut self, key: &str) {
        if let Some(watch) = &mut self.disk_watch
            && let Some(source) = watch.consulted.get(Path::new(key)).cloned()
        {
            watch.loaded.insert(PathBuf::from(key), source);
        }
    }

    /// Load an SVG file and record that `actor_label` references it.
    ///
    /// Returns cached paths when the same file was loaded before.
    pub fn load_svg_for(
        &mut self,
        path: &str,
        actor_label: &str,
    ) -> Result<Vec<VelloPath>, String> {
        #[cfg(not(feature = "svg"))]
        {
            let _ = (path, actor_label);
            Err("SVG assets require the 'svg' feature (disabled in this build)".to_string())
        }

        #[cfg(feature = "svg")]
        {
            let key = self.normalize_asset_url(path);
            self.observe_disk_read(&key, self.svg_paths.contains_key(&key));
            let paths = if let Some(paths) = self.svg_paths.get(&key) {
                paths.clone()
            } else {
                let parsed = crate::timeline::svg::parse_svg_file(&key)?;
                self.finish_disk_read(&key);
                self.record_file_metadata(&key);
                self.svg_paths.insert(key.clone(), parsed.clone());
                parsed
            };
            self.record_usage(&key, actor_label);
            Ok(paths)
        }
    }

    /// Load an image file and record that `actor_label` references it.
    ///
    /// Returns cached image data when the same file was loaded before.
    pub fn load_image_for(&mut self, path: &str, actor_label: &str) -> Result<SceneImage, String> {
        #[cfg(not(feature = "image-decode"))]
        {
            let _ = (path, actor_label);
            Err(
                "raster image assets require the 'image-decode' feature (disabled in this build)"
                    .to_string(),
            )
        }

        #[cfg(feature = "image-decode")]
        {
            let key = self.normalize_asset_url(path);
            self.observe_disk_read(&key, self.images.contains_key(&key));
            let image = if let Some(image) = self.images.get(&key) {
                image.clone()
            } else {
                let loaded = crate::timeline::image::load_image_file(&key)?;
                self.finish_disk_read(&key);
                self.record_file_metadata(&key);
                self.images.insert(key.clone(), loaded.clone());
                loaded
            };
            self.record_usage(&key, actor_label);
            Ok(image)
        }
    }

    pub(crate) fn has_video_assets(&self) -> bool {
        !self.videos.is_empty()
    }

    /// Provide the host implementation for probing and decoding video files.
    pub fn set_video_loader(&mut self, loader: Arc<dyn super::video::VideoLoader>) {
        self.video_loader = Some(loader);
    }

    /// Register a video already prepared by the host for a synchronous build.
    pub fn insert_video(&mut self, url: &str, asset: Arc<dyn super::video::VideoAsset>) {
        let key = self.normalize_asset_url(url);
        self.metadata.remove(&key);
        self.videos.insert(key, asset);
    }

    pub(crate) fn load_video_for(
        &mut self,
        path: &str,
        label: &str,
    ) -> Result<(String, Arc<dyn super::video::VideoAsset>), String> {
        let key = self.normalize_asset_url(path);
        let asset = if let Some(asset) = self.videos.get(&key) {
            Arc::clone(asset)
        } else {
            let loader = self.video_loader.as_ref().ok_or(
                "Video requires a prepared source in the browser or the native video feature.",
            )?;
            let asset = loader.open(Path::new(&key))?;
            self.record_file_metadata(&key);
            self.videos.insert(key.clone(), Arc::clone(&asset));
            asset
        };
        self.record_usage(&key, label);
        Ok((key, asset))
    }

    /// Load a named node (`id`) from an SVG file with two-level pivot extraction.
    ///
    /// Returns cached node paths and `part_offset` when previously loaded.
    #[cfg(feature = "svg")]
    pub fn load_svg_node_for(
        &mut self,
        path: &str,
        node_id: &str,
        actor_label: &str,
    ) -> Result<crate::timeline::svg::ParsedSvgNode, String> {
        let key = self.normalize_asset_url(path);
        let cache_key = (key.clone(), node_id.to_string());
        self.observe_disk_read(&key, self.svg_nodes.contains_key(&cache_key));
        let node = if let Some(cached) = self.svg_nodes.get(&cache_key) {
            cached.clone()
        } else {
            let parsed = if let Some(source) = self.svg_sources.get(&key) {
                crate::timeline::svg::parse_svg_node(source, node_id)?
            } else {
                let svg_content = std::fs::read_to_string(&key)
                    .map_err(|error| format!("Failed to read SVG file '{key}': {error}"))?;
                self.finish_disk_read(&key);
                self.record_file_metadata(&key);
                let parsed = crate::timeline::svg::parse_svg_node(&svg_content, node_id)?;
                self.svg_sources.insert(key.clone(), Arc::from(svg_content));
                parsed
            };
            self.svg_nodes.insert(cache_key, parsed.clone());
            parsed
        };
        self.record_usage(&key, actor_label);
        Ok(node)
    }

    /// Load a named node from an SVG file (stub when `svg` feature is disabled).
    #[cfg(not(feature = "svg"))]
    pub fn load_svg_node_for(
        &mut self,
        path: &str,
        node_id: &str,
        actor_label: &str,
    ) -> Result<(), String> {
        let _ = (path, node_id, actor_label);
        Err("SVG assets require the 'svg' feature (disabled in this build)".to_string())
    }

    /// Pre-register an SVG source for `url` so a later `load_svg_for(url)` hits
    /// the cache instead of the filesystem. An embedder that already holds the
    /// bytes (the web player fetches them) hands them over here and the build
    /// stays synchronous.
    #[cfg(feature = "svg")]
    pub fn insert_svg_source(&mut self, url: &str, source: &str) -> Result<(), String> {
        let key = self.normalize_asset_url(url);
        let paths = crate::timeline::svg::parse_svg(source)?;
        self.svg_paths.insert(key.clone(), paths);
        self.svg_sources.insert(key, Arc::from(source));
        Ok(())
    }

    /// Pre-register decoded image bytes for `url`.
    #[cfg(feature = "image-decode")]
    pub fn insert_image_bytes(&mut self, url: &str, bytes: &[u8]) -> Result<(), String> {
        let key = self.normalize_asset_url(url);
        let image = crate::timeline::image::load_image_from_bytes(bytes)?;
        self.images.insert(key, image);
        Ok(())
    }

    /// Pre-register a self-contained STL or GLB for a later scene build.
    pub fn insert_model_bytes(&mut self, url: &str, bytes: &[u8]) -> Result<(), String> {
        let key = self.normalize_asset_url(url);
        self.models.insert(key, decode_model(url, bytes)?);
        Ok(())
    }

    /// Pre-register a `<stem>.spectrum.json` sidecar for an audio URL (used by web/wasm builds).
    pub fn insert_audio_spectrum_json(&mut self, url: &str, json: &str) -> Result<(), String> {
        let key = self.normalize_asset_url(url);
        let spectrum = crate::timeline::audio_analysis::AudioSpectrum::from_spectrum_json(json)?;
        self.audio_spectra.insert(key, Arc::new(spectrum));
        Ok(())
    }

    /// Load or analyze the 60 Hz 3-band spectrum for an audio asset.
    pub fn load_audio_spectrum_for(
        &mut self,
        path: &str,
        actor_label: &str,
    ) -> Result<Arc<crate::timeline::audio_analysis::AudioSpectrum>, String> {
        let key = self.normalize_asset_url(path);
        let spectrum = if let Some(cached) = self.audio_spectra.get(&key) {
            Arc::clone(cached)
        } else {
            let loaded = Arc::new(crate::timeline::audio_analysis::AudioSpectrum::load_for_path(
                Path::new(&key),
            )?);
            self.audio_spectra.insert(key.clone(), Arc::clone(&loaded));
            loaded
        };
        self.record_usage(&key, actor_label);
        Ok(spectrum)
    }

    pub(super) fn load_model_for(
        &mut self,
        url: &str,
        actor: &str,
    ) -> Result<Arc<ModelAsset>, String> {
        let key = self.normalize_asset_url(url);
        let model = if let Some(model) = self.models.get(&key) {
            model.clone()
        } else {
            #[cfg(target_arch = "wasm32")]
            return Err("Mesh3D model was not supplied by the host".into());
            #[cfg(not(target_arch = "wasm32"))]
            {
                use std::io::Read;
                let mut bytes = Vec::new();
                std::fs::File::open(&key)
                    .and_then(|file| file.take(MAX_MODEL_BYTES as u64 + 1).read_to_end(&mut bytes))
                    .map_err(|error| error.to_string())?;
                let model = decode_model(&key, &bytes)?;
                self.models.insert(key.clone(), model.clone());
                self.record_file_metadata(&key);
                model
            }
        };
        self.record_usage(&key, actor);
        Ok(model)
    }

    /// Pre-register transcript text so a later build reads it from the asset
    /// cache instead of the filesystem. Used by embedders that fetch resources
    /// before starting the synchronous build.
    pub fn insert_transcript_text(&mut self, url: &str, text: impl Into<Arc<str>>) {
        self.insert_text_source(url, text);
    }

    /// Supply a prepared UTF-8 file to the synchronous timeline builder.
    pub fn insert_text_source(&mut self, url: &str, text: impl Into<Arc<str>>) {
        let key = self.normalize_asset_url(url);
        self.metadata.remove(&key);
        if let Some(watch) = &mut self.disk_watch {
            watch.loaded.remove(Path::new(&key));
        }
        self.transcripts.insert(key, text.into());
    }

    /// Return cached transcript text, or read and cache it from the native
    /// filesystem on a miss. Web builds must pre-register text because their
    /// filesystem is unavailable.
    pub fn load_transcript_text(&mut self, url: &str) -> Result<Arc<str>, String> {
        self.load_text_source(url)
    }

    /// Read a UTF-8 project resource once per asset snapshot.
    pub(crate) fn load_text_source(&mut self, url: &str) -> Result<Arc<str>, String> {
        let key = self.normalize_asset_url(url);
        self.observe_disk_read(&key, self.transcripts.contains_key(&key));
        if let Some(text) = self.transcripts.get(&key) {
            return Ok(text.clone());
        }
        let text = std::fs::read_to_string(&key)
            .map_err(|error| format!("failed to read text resource '{}': {error}", key))?;
        self.finish_disk_read(&key);
        self.record_file_metadata(&key);
        let text: Arc<str> = Arc::from(text);
        self.transcripts.insert(key, text.clone());
        Ok(text)
    }

    /// Iterate over cached transcript text keyed by normalized source ID.
    pub fn transcripts(&self) -> impl Iterator<Item = (&String, &Arc<str>)> {
        self.transcripts.iter()
    }

    /// Stage a project font fetched by the host.
    pub fn insert_font_file(&mut self, url: &str, bytes: impl Into<Arc<[u8]>>) {
        let key = self.normalize_asset_url(url);
        self.font_files.insert(key, bytes.into());
    }

    pub(crate) fn load_font_file(&mut self, url: &str) -> Result<Arc<[u8]>, String> {
        let key = self.normalize_asset_url(url);
        self.observe_disk_read(&key, self.font_files.contains_key(&key));
        if let Some(bytes) = self.font_files.get(&key) {
            return Ok(bytes.clone());
        }
        let bytes: Arc<[u8]> = std::fs::read(&key)
            .map_err(|error| format!("failed to read font '{key}': {error}"))?
            .into();
        self.finish_disk_read(&key);
        self.record_file_metadata(&key);
        self.font_files.insert(key, bytes.clone());
        Ok(bytes)
    }

    /// Record that an actor uses an asset without caching its decoded payload.
    ///
    /// Audio is kept out of the visual cache because the GUI decodes it through
    /// a separate bounded LRU, but it should still participate in usage tracking.
    pub fn record_usage(&mut self, path: &str, actor: &str) {
        if !path.is_empty() {
            self.usage.entry(path.to_string()).or_default().insert(actor.to_string());
        }
    }

    /// Iterate over asset path → actor labels that reference it.
    pub fn asset_usage(&self) -> impl Iterator<Item = (&String, &BTreeSet<String>)> {
        self.usage.iter()
    }

    /// Iterate over the assets referenced by a single actor.
    pub fn assets_for(&self, actor: &str) -> impl Iterator<Item = &String> {
        self.usage.iter().filter_map(move |(path, actors)| {
            if actors.contains(actor) {
                Some(path)
            } else {
                None
            }
        })
    }

    /// Iterate over cached SVG paths.
    pub fn svg_paths(&self) -> impl Iterator<Item = (&String, &Vec<VelloPath>)> {
        self.svg_paths.iter()
    }

    /// Iterate over cached images.
    pub fn images(&self) -> impl Iterator<Item = (&String, &SceneImage)> {
        self.images.iter()
    }

    /// Read a cached image by source path, without loading or usage tracking.
    pub fn get_image(&self, path: &str) -> Option<SceneImage> {
        self.images.get(&self.normalize_asset_url(path)).cloned()
    }

    /// Drop decoded payloads whose file metadata changed since they were loaded.
    ///
    /// Usage entries are dropped with the payload, so a later `load_*_for` call
    /// reloads the file and re-records the actor reference.
    ///
    /// Entries without a metadata record were supplied programmatically
    /// (`insert_svg_source` / `insert_image_bytes`), not read from a file —
    /// there is no file to go stale, so they are kept. Treating a missing
    /// record as "changed" would drop them on every build, making a
    /// pre-seeded cache useless.
    pub fn invalidate_changed_assets(&mut self) {
        let mut changed: Vec<String> = Vec::new();
        for path in self
            .svg_paths
            .keys()
            .chain(self.images.keys())
            .chain(self.models.keys())
            .chain(self.videos.keys())
            .chain(self.transcripts.keys())
            .chain(self.font_files.keys())
        {
            let observed =
                self.disk_watch.as_ref().and_then(|watch| watch.loaded.get(Path::new(path)));
            let stale = observed.map_or_else(
                || self.metadata.contains_key(path) && !self.file_metadata_matches(path),
                |source| source.changed(Path::new(path)),
            );
            if stale {
                changed.push(path.clone());
            }
        }
        for path in changed {
            self.drop_asset(&path);
        }
    }

    /// Drop cached payloads and usage for paths not present in `referenced_paths`.
    pub fn prune_unreferenced(&mut self, referenced_paths: &HashSet<String>) {
        let stale: Vec<String> = self
            .usage
            .keys()
            .filter(|path| !referenced_paths.contains(*path))
            .cloned()
            .collect();
        for path in stale {
            self.drop_asset(&path);
        }
    }

    fn file_metadata_matches(&self, path: &str) -> bool {
        let Some(recorded) = self.metadata.get(path) else {
            return false;
        };
        AssetFileMetadata::for_path(path).as_ref() == Some(recorded)
    }

    fn record_file_metadata(&mut self, path: &str) {
        if let Some(metadata) = AssetFileMetadata::for_path(path) {
            self.metadata.insert(path.to_owned(), metadata);
        }
    }

    fn drop_asset(&mut self, path: &str) {
        self.svg_paths.remove(path);
        #[cfg(feature = "svg")]
        {
            self.svg_sources.remove(path);
            self.svg_nodes.retain(|(p, _), _| p != path);
        }
        self.images.remove(path);
        self.models.remove(path);
        self.videos.remove(path);
        self.transcripts.remove(path);
        self.font_files.remove(path);
        self.usage.remove(path);
        self.metadata.remove(path);
        if let Some(watch) = &mut self.disk_watch {
            watch.loaded.remove(Path::new(path));
        }
    }
}

fn decode_model(url: &str, bytes: &[u8]) -> Result<Arc<ModelAsset>, String> {
    let path = url::Url::parse(url).ok().filter(|url| matches!(url.scheme(), "http" | "https"));
    let extension = Path::new(path.as_ref().map_or(url, url::Url::path))
        .extension()
        .and_then(|extension| extension.to_str())
        .unwrap_or_default();
    let glb = match extension.to_ascii_lowercase().as_str() {
        "glb" => true,
        "stl" => false,
        _ => return Err("Mesh3D source must end in .glb or .stl".into()),
    };
    ModelAsset::decode(bytes, glb)
}

fn normalize_lexically(path: PathBuf) -> PathBuf {
    let mut normalized = PathBuf::new();
    for component in path.components() {
        match component {
            std::path::Component::CurDir => {},
            std::path::Component::ParentDir => {
                if !normalized.pop() && !normalized.has_root() {
                    normalized.push(component.as_os_str());
                }
            },
            other => normalized.push(other.as_os_str()),
        }
    }
    normalized
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use super::*;
    use crate::test_support::temp_dir;
    use tempfile::TempDir;

    fn test_svg_path(name: &str) -> PathBuf {
        let mut path = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
        path.push("tests/svg");
        path.push(name);
        path
    }

    fn write_test_svg(temp_dir: &TempDir, name: &str, rect_width: u32) -> PathBuf {
        let path = temp_dir.path().join(name);
        let source = format!(
            r#"<svg xmlns="http://www.w3.org/2000/svg" width="60" height="20">
  <rect x="0" y="0" width="{rect_width}" height="10"/>
</svg>
"#
        );
        std::fs::write(&path, source).unwrap();
        path
    }

    #[test]
    fn svg_usage_is_recorded_and_cache_is_reused() {
        let mut cache = AssetCache::new();
        let path = test_svg_path("test_basic.svg");
        let path_str = path.display().to_string();

        let first = cache.load_svg_for(&path_str, "icon").expect("load svg");
        assert!(!first.is_empty());
        let second = cache.load_svg_for(&path_str, "icon").expect("load svg again");
        assert!(!second.is_empty());
        assert_eq!(cache.asset_usage().count(), 1);
        assert_eq!(cache.assets_for("icon").count(), 1);
        assert_eq!(cache.asset_usage().next().unwrap().0, &path_str);
    }

    #[test]
    fn dotted_actor_labels_are_preserved_in_usage() {
        let mut cache = AssetCache::new();
        let path = test_svg_path("test_basic.svg");
        let path_str = path.display().to_string();

        cache.load_svg_for(&path_str, "group.icon").expect("load svg");
        assert_eq!(cache.assets_for("group.icon").count(), 1);
        assert_eq!(cache.assets_for("group").count(), 0);
        assert_eq!(cache.assets_for("icon").count(), 0);
    }

    #[test]
    fn invalidate_changed_assets_reloads_only_changed_path() {
        let temp_dir = temp_dir("asset-cache-invalidate");
        let changed = write_test_svg(&temp_dir, "changed.svg", 10);
        let kept = write_test_svg(&temp_dir, "kept.svg", 20);
        let changed_str = changed.display().to_string();
        let kept_str = kept.display().to_string();

        let mut cache = AssetCache::new();
        cache.load_svg_for(&changed_str, "changed_actor").expect("load changed svg");
        cache.load_svg_for(&kept_str, "kept_actor").expect("load kept svg");
        assert_eq!(cache.svg_paths().count(), 2);
        assert_eq!(cache.asset_usage().count(), 2);

        // Rewrite only one file with a different payload length.
        std::fs::write(
            &changed,
            r#"<svg xmlns="http://www.w3.org/2000/svg" width="60" height="20">
  <rect x="0" y="0" width="50" height="10"/>
  <circle cx="5" cy="5" r="2" fill="red"/>
</svg>
"#,
        )
        .unwrap();

        cache.invalidate_changed_assets();
        assert_eq!(cache.svg_paths().count(), 1);
        assert_eq!(cache.asset_usage().count(), 1);
        assert!(cache.svg_paths().all(|(path, _)| path != &changed_str));

        cache.load_svg_for(&changed_str, "changed_actor").expect("reload changed svg");
        assert_eq!(cache.svg_paths().count(), 2);
        assert_eq!(cache.asset_usage().count(), 2);
    }

    #[cfg(unix)]
    #[test]
    fn invalidate_changed_assets_detects_replacement_with_the_same_length_and_mtime() {
        let temp_dir = temp_dir("asset-cache-same-metadata");
        let path = write_test_svg(&temp_dir, "cached.svg", 10);
        let kept = write_test_svg(&temp_dir, "kept.svg", 20);
        let path_str = path.to_string_lossy();
        let mut cache = AssetCache::new();
        cache.load_svg_for(&path_str, "icon").unwrap();
        cache.load_svg_for(&kept.to_string_lossy(), "other").unwrap();

        let before = std::fs::metadata(&path).unwrap();
        let incoming = write_test_svg(&temp_dir, "replacement.svg", 30);
        std::fs::File::open(&incoming)
            .unwrap()
            .set_modified(before.modified().unwrap())
            .unwrap();
        std::fs::rename(&incoming, &path).unwrap();
        let after = std::fs::metadata(&path).unwrap();
        assert_eq!(before.len(), after.len());
        assert_eq!(before.modified().unwrap(), after.modified().unwrap());

        cache.invalidate_changed_assets();
        assert!(cache.svg_paths().all(|(name, _)| name != path_str.as_ref()));
        assert_eq!(cache.assets_for("other").count(), 1);
        cache.load_svg_for(&path_str, "icon").unwrap();
        assert_eq!(cache.assets_for("icon").count(), 1);
    }

    #[cfg(unix)]
    #[test]
    fn invalidate_changed_assets_reloads_glb_rewritten_in_place() {
        const GLB: &[u8] = include_bytes!("../../tests/fixtures/assets/valve-assembly.glb");
        let temp_dir = temp_dir("asset-cache-glb-rewrite");
        let path = temp_dir.path().join("model.glb");
        std::fs::write(&path, GLB).unwrap();
        let path_str = path.to_string_lossy();
        let mut cache = AssetCache::new();
        let first = cache.load_model_for(&path_str, "model").unwrap();
        let inlet_x = |model: &ModelAsset| {
            model
                .parts
                .iter()
                .find(|part| part.node_name.as_deref() == Some("Inlet"))
                .unwrap()
                .node_pose
                .unwrap()
                .origin[0]
        };
        let mut new = GLB.to_vec();
        let needle = b"[-1.17,0,0]";
        let start = new.windows(needle.len()).position(|bytes| bytes == needle).unwrap();
        new[start..start + needle.len()].copy_from_slice(b"[-1.67,0,0]");

        let before = std::fs::metadata(&path).unwrap();
        // Separate the writes on filesystems with millisecond timestamp precision.
        std::thread::sleep(std::time::Duration::from_millis(10));
        std::fs::write(&path, new).unwrap();
        std::fs::File::open(&path)
            .unwrap()
            .set_modified(before.modified().unwrap())
            .unwrap();
        let after = std::fs::metadata(&path).unwrap();
        assert_eq!(before.len(), after.len());
        assert_eq!(before.modified().unwrap(), after.modified().unwrap());

        cache.invalidate_changed_assets();
        let second = cache.load_model_for(&path_str, "model").unwrap();
        assert!((inlet_x(&first) - inlet_x(&second) - 0.5).abs() < 1e-6);
    }

    #[test]
    fn prune_unreferenced_drops_only_unused_paths() {
        let temp_dir = temp_dir("asset-cache-prune");
        let used = write_test_svg(&temp_dir, "used.svg", 10);
        let unused = write_test_svg(&temp_dir, "unused.svg", 20);
        let used_str = used.display().to_string();
        let unused_str = unused.display().to_string();

        let mut cache = AssetCache::new();
        cache.load_svg_for(&used_str, "used_actor").expect("load used svg");
        cache.load_svg_for(&unused_str, "unused_actor").expect("load unused svg");

        cache.prune_unreferenced(&HashSet::from([used_str.clone()]));
        assert_eq!(cache.svg_paths().count(), 1);
        assert_eq!(cache.asset_usage().count(), 1);
        assert_eq!(cache.svg_paths().next().unwrap().0, &used_str);

        cache.load_svg_for(&unused_str, "unused_actor").expect("reload unused svg");
        assert_eq!(cache.svg_paths().count(), 2);
    }

    #[test]
    fn relative_urls_resolve_against_document_dir() {
        let temp_dir = temp_dir("asset-cache-relative-url");
        let mut cache = AssetCache::new();
        cache.set_base_dirs(Some(temp_dir.path()), None);
        let key = cache.normalize_asset_url("img/logo.png");
        assert_eq!(Path::new(&key), temp_dir.path().join("img/logo.png").as_path());
        assert_eq!(
            cache.normalize_asset_url("https://example.com/logo.png"),
            "https://example.com/logo.png"
        );
    }

    #[test]
    fn rebuild_with_existing_cache_preserves_usage() {
        let temp_dir = temp_dir("asset-cache-rebuild");
        let path = write_test_svg(&temp_dir, "rebuild.svg", 10);
        let source = format!("#0s\nicon: Svg {{ source: \"{}\" }}\n", path.display());
        let (ast, parse_errors) = animatix_syntax::parser::parse_source(&source);
        assert!(parse_errors.is_empty(), "Parse errors: {parse_errors:?}");
        let ast = ast.expect("parsed AST");

        let first = crate::timeline::Timeline::build_with_diagnostics(
            &ast,
            &std::collections::HashMap::new(),
        );
        let old_cache = first.output.asset_cache.clone();
        assert_eq!(old_cache.asset_usage().count(), 1);

        let options = crate::timeline::BuildOptions::default().with_asset_cache(old_cache.clone());
        let second = crate::timeline::Timeline::build_with_options(
            &ast,
            &std::collections::HashMap::new(),
            options,
        );
        assert_eq!(second.output.asset_cache().asset_usage().count(), 1);
        assert_eq!(second.output.asset_cache().assets_for("icon").count(), 1);
        assert_eq!(old_cache.asset_usage().count(), 1);
    }
}
