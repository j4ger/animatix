//! Own plugin lifecycle per document. Background rebuilds share the
//! `ExtensionContext` rather than reopening native libraries.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use animatix::extension_context::ExtensionContext;
use animatix::extension_plugin::{ExtensionPlugin, PluginLoader};
use animatix_analyzer::{
    ExtensionManifest, ManifestSource, discover_manifest_paths, fingerprint_sources,
    load_manifest_source,
};

/// A user-facing plugin load/install failure.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct PluginIssue {
    /// Optional file path that caused the issue.
    pub path: Option<PathBuf>,
    /// Human-readable message.
    pub message: String,
}

/// Immutable snapshot used by the plugin status panel.
#[derive(Clone, Debug)]
pub(crate) struct PluginSnapshot {
    /// Discovered manifest sources in priority order.
    pub sources: Vec<ManifestSource>,
    /// Load/install issues from the latest reload.
    pub issues: Vec<PluginIssue>,
    /// Loaded plugin names from the active context.
    pub plugin_names: Vec<String>,
}

impl PluginSnapshot {
    pub(crate) fn issue_summary(&self) -> Option<String> {
        (!self.issues.is_empty()).then(|| {
            self.issues
                .iter()
                .map(|issue| match &issue.path {
                    Some(path) => format!("{}: {}", path.display(), issue.message),
                    None => issue.message.clone(),
                })
                .collect::<Vec<_>>()
                .join("; ")
        })
    }
}

#[derive(Clone)]
struct PluginState {
    context: Arc<ExtensionContext>,
    manifest: ExtensionManifest,
    sources: Vec<ManifestSource>,
    issues: Vec<PluginIssue>,
    plugin_names: Vec<String>,
    fingerprint: u64,
    attempted_fingerprint: Option<u64>,
    epoch: u64,
}

/// Owns the current extension context and last-known-good plugin state.
pub(crate) struct DocumentPluginManager {
    document_path: PathBuf,
    workspace_root: PathBuf,
    explicit_plugin_paths: Vec<PathBuf>,
    in_process_plugins: Vec<Arc<dyn ExtensionPlugin>>,
    state: PluginState,
    last_check: Instant,
}

const POLL_INTERVAL: Duration = Duration::from_millis(500);

impl DocumentPluginManager {
    /// Create a manager and load plugins for `document_path`.
    #[cfg(test)]
    pub(crate) fn new(document_path: PathBuf, workspace_root: PathBuf) -> Self {
        Self::new_with_options(document_path, workspace_root, Vec::new(), Vec::new(), None)
    }

    /// Create a manager with injected in-process plugins for tests.
    #[cfg(test)]
    pub(crate) fn with_plugins(
        document_path: PathBuf,
        workspace_root: PathBuf,
        plugins: Vec<Arc<dyn ExtensionPlugin>>,
    ) -> Self {
        Self::new_with_options(document_path, workspace_root, Vec::new(), plugins, None)
    }

    /// Create a manager with persisted explicit plugin paths.
    pub(crate) fn new_with_explicit_paths(
        document_path: PathBuf,
        workspace_root: PathBuf,
        explicit_plugin_paths: Vec<PathBuf>,
    ) -> Self {
        Self::new_with_options(
            document_path,
            workspace_root,
            explicit_plugin_paths,
            Vec::new(),
            None,
        )
    }

    pub(crate) fn for_document(&self, document_path: PathBuf, workspace_root: PathBuf) -> Self {
        Self::new_with_options(
            document_path,
            workspace_root,
            self.explicit_plugin_paths.clone(),
            self.in_process_plugins.clone(),
            Some(&self.state),
        )
    }

    fn new_with_options(
        document_path: PathBuf,
        workspace_root: PathBuf,
        explicit_plugin_paths: Vec<PathBuf>,
        in_process_plugins: Vec<Arc<dyn ExtensionPlugin>>,
        reusable: Option<&PluginState>,
    ) -> Self {
        let mut manager = Self {
            document_path,
            workspace_root,
            explicit_plugin_paths,
            in_process_plugins,
            state: PluginState {
                context: Arc::new(ExtensionContext::new()),
                manifest: ExtensionManifest::default(),
                sources: Vec::new(),
                issues: Vec::new(),
                plugin_names: Vec::new(),
                fingerprint: u64::MAX,
                attempted_fingerprint: None,
                epoch: 0,
            },
            last_check: Instant::now(),
        };
        manager.reload_inner(reusable);
        manager
    }

    /// Retarget the manager to another document/workspace and reload.
    pub(crate) fn set_document(&mut self, document_path: PathBuf, workspace_root: PathBuf) {
        self.document_path = document_path;
        self.workspace_root = workspace_root;
        self.reload();
    }

    /// Set explicit plugin paths in priority order (highest first).
    pub(crate) fn set_explicit_plugin_paths(&mut self, paths: Vec<PathBuf>) -> bool {
        self.explicit_plugin_paths = paths;
        self.reload()
    }

    /// Read explicit plugin paths.
    pub(crate) fn explicit_plugin_paths(&self) -> &[PathBuf] {
        &self.explicit_plugin_paths
    }

    /// Clone the active extension context for a rebuild.
    pub(crate) fn context(&self) -> Arc<ExtensionContext> {
        self.state.context.clone()
    }

    /// Clone the active analyzer manifest.
    pub(crate) fn manifest(&self) -> ExtensionManifest {
        self.state.manifest.clone()
    }

    /// Current plugin context generation; changes when a context is swapped.
    pub(crate) fn epoch(&self) -> u64 {
        self.state.epoch
    }

    /// Read the status-panel snapshot.
    pub(crate) fn snapshot(&self) -> PluginSnapshot {
        let state = &self.state;
        PluginSnapshot {
            sources: state.sources.clone(),
            issues: state.issues.clone(),
            plugin_names: state.plugin_names.clone(),
        }
    }

    /// Force a reload and return true when any state changed.
    pub(crate) fn reload(&mut self) -> bool {
        self.reload_inner(None)
    }

    /// Poll manifest/library files for changes and reload when needed.
    pub(crate) fn poll(&mut self) -> bool {
        let now = Instant::now();
        if now.saturating_duration_since(self.last_check) < POLL_INTERVAL {
            return false;
        }
        self.last_check = now;
        self.reload()
    }

    fn reload_inner(&mut self, reusable: Option<&PluginState>) -> bool {
        let (sources, mut issues) = self.discover_sources();
        if !issues.is_empty() {
            if self.state.issues == issues {
                return false;
            }
            for issue in &issues {
                tracing::warn!("Invalid plugin manifest {:?}: {}", issue.path, issue.message);
            }
            self.state.issues = issues;
            self.state.attempted_fingerprint = None;
            return true;
        }

        let fingerprint = fingerprint_sources(&sources);
        if let Some(reusable) = reusable.filter(|state| state.fingerprint == fingerprint) {
            // Reopening under the same manifests can keep the installed native libraries.
            self.state = reusable.clone();
            self.state.issues.clear();
            self.state.attempted_fingerprint = None;
            return true;
        }
        if self.state.fingerprint == fingerprint {
            self.state.attempted_fingerprint = None;
            return !std::mem::take(&mut self.state.issues).is_empty();
        }
        if self.state.attempted_fingerprint == Some(fingerprint) {
            return false;
        }

        let (loader, plugin_names) = self.build_loader(&sources, &mut issues);

        if !issues.is_empty() {
            let state = &mut self.state;
            state.issues = issues;
            state.attempted_fingerprint = Some(fingerprint);
            return true;
        }

        let mut context = ExtensionContext::new();
        if let Err(err) = loader.install_all(&mut context) {
            issues.push(PluginIssue {
                path: None,
                message: err.to_string(),
            });
            // Keep the previous last-known-good context on install failure.
            let state = &mut self.state;
            state.issues = issues;
            state.attempted_fingerprint = Some(fingerprint);
            return true;
        }
        for name in &plugin_names {
            tracing::info!("Installed plugin '{name}' for {}", self.document_path.display());
        }

        let manifest = ExtensionManifest::merge(
            &sources.iter().map(|source| source.manifest.clone()).collect::<Vec<_>>(),
        );
        let state = &mut self.state;
        state.context = Arc::new(context);
        state.manifest = manifest;
        state.sources = sources;
        state.issues = issues;
        state.plugin_names = plugin_names;
        state.fingerprint = fingerprint;
        state.attempted_fingerprint = None;
        state.epoch = state.epoch.saturating_add(1);
        true
    }

    fn discover_sources(&self) -> (Vec<ManifestSource>, Vec<PluginIssue>) {
        let mut sources = Vec::new();
        let mut issues = Vec::new();
        for path in discover_manifest_paths(
            self.document_path.parent(),
            Some(&self.workspace_root),
            &self.explicit_plugin_paths,
        ) {
            match load_manifest_source(&path) {
                Ok(source) => sources.push(source),
                Err(issue) => issues.push(PluginIssue {
                    path: Some(issue.path),
                    message: issue.message,
                }),
            }
        }
        (sources, issues)
    }

    fn build_loader(
        &self,
        sources: &[ManifestSource],
        issues: &mut Vec<PluginIssue>,
    ) -> (PluginLoader, Vec<String>) {
        let mut loader = PluginLoader::new();
        for plugin in &self.in_process_plugins {
            loader.register_shared(Arc::clone(plugin));
        }

        #[cfg(feature = "plugin-loading")]
        for source in sources {
            let Some(library) = source.manifest.library.as_deref() else {
                continue;
            };
            let library_path = source.path.parent().unwrap_or_else(|| Path::new(".")).join(library);
            match animatix::extension_plugin::NativePlugin::load(&library_path) {
                Ok(plugin) => loader.register(Box::new(plugin)),
                Err(err) => {
                    issues.push(PluginIssue {
                        path: Some(library_path),
                        message: err.to_string(),
                    });
                },
            }
        }

        let plugin_names = loader.list().into_iter().map(|info| info.name).collect();
        (loader, plugin_names)
    }
}

/// Generate and validate a `.amx-plugin.toml` manifest from a native library.
#[cfg(feature = "plugin-loading")]
pub(crate) fn generate_manifest_for_library(
    library: &Path,
    output: &Path,
) -> Result<String, String> {
    let toml = animatix_plugin_tooling::generate_manifest_toml(library, Some(output))?;
    std::fs::write(output, &toml)
        .map_err(|err| format!("Cannot write {}: {err}", output.display()))?;
    Ok(output.display().to_string())
}

#[cfg(test)]
mod tests {
    use animatix::extension_plugin::PluginDisposer;

    use crate::app::test_support::TestTempDir;

    use super::*;

    struct DoublePlugin;

    impl ExtensionPlugin for DoublePlugin {
        fn name(&self) -> &str {
            "double"
        }

        fn install(
            &self,
            ctx: &mut ExtensionContext,
        ) -> Result<PluginDisposer, animatix::extension_plugin::PluginError> {
            ctx.register_callable(
                animatix::extension_context::CallableDescriptor {
                    namespace: "test".into(),
                    name: "double".into(),
                    params: vec![animatix::extension_context::CallableParam::required(
                        "value",
                        animatix::extension_context::CallableType::Num,
                    )],
                    return_type: animatix::extension_context::CallableType::Num,
                    phase: animatix::extension_context::CallablePhase::BuildAndFrame,
                    help: String::new(),
                    category: "Test".into(),
                },
                |args, _env| {
                    let Some(animatix::timeline::Value::Num(n)) = args.first() else {
                        return Err(animatix::timeline::EvalError::TypeMismatch(
                            "double expects one number".to_string(),
                        ));
                    };
                    Ok(animatix::timeline::Value::Num(*n * 2.0))
                },
            )
            .expect("register function");
            Ok(Box::new(|ctx| {
                ctx.remove_callable("test::double");
            }))
        }
    }

    #[test]
    fn injects_in_process_plugins_into_context() {
        let dir = TestTempDir::new("inprocess");
        let entry = dir.path().join("test.amx");
        std::fs::write(&entry, "#0s\n").expect("write source");
        let manager = DocumentPluginManager::with_plugins(
            entry,
            dir.path().to_path_buf(),
            vec![Arc::new(DoublePlugin) as Arc<dyn ExtensionPlugin>],
        );
        let context = manager.context();
        let mut env = animatix::timeline::Environment::new();
        context.install_functions(&mut env);
        let value = animatix::timeline::evaluate_expr(
            &animatix_syntax::ast::Expr::call(
                "test::double",
                vec![animatix_syntax::ast::Expr::Num(3.0)],
            ),
            &env,
        )
        .expect("registered plugin callable");
        assert_eq!(value, animatix::timeline::Value::Num(6.0));
    }

    #[test]
    fn atomic_reload_keeps_last_good_context_on_failure() {
        let dir = TestTempDir::new("atomic");
        let entry = dir.path().join("test.amx");
        std::fs::write(&entry, "#0s\n").expect("write source");
        let mut manager = DocumentPluginManager::with_plugins(
            entry.clone(),
            dir.path().to_path_buf(),
            vec![Arc::new(DoublePlugin) as Arc<dyn ExtensionPlugin>],
        );
        let before = manager.context();

        let manifest = dir.path().join("bad.amx-plugin.toml");
        std::fs::write(
            &manifest,
            "library = \"missing.so\"\n[[primitives]]\ntype_name = \"Gauge\"\n",
        )
        .expect("write manifest");
        manager.reload();

        let after = manager.context();
        assert!(
            Arc::ptr_eq(&before, &after),
            "failed reload must keep last-known-good context (before={:p}, after={:p}, issues={:?})",
            Arc::as_ptr(&before),
            Arc::as_ptr(&after),
            manager.snapshot().issues,
        );
        assert!(
            manager.snapshot().issues.iter().any(|issue| issue.path.is_some()),
            "missing library should surface an issue"
        );
    }

    #[test]
    fn failed_reload_keeps_full_active_state_and_skips_same_fingerprint() {
        let dir = TestTempDir::new("failed_state");
        let entry = dir.path().join("test.amx");
        std::fs::write(&entry, "#0s\n").expect("write source");
        let mut manager = DocumentPluginManager::with_plugins(
            entry.clone(),
            dir.path().to_path_buf(),
            vec![Arc::new(DoublePlugin) as Arc<dyn ExtensionPlugin>],
        );
        let active_sources = manager.snapshot().sources.clone();
        let active_manifest = manager.manifest();
        let active_epoch = manager.epoch();

        std::fs::write(
            dir.path().join("bad.amx-plugin.toml"),
            "library = \"missing.so\"\n[[primitives]]\ntype_name = \"Gauge\"\n",
        )
        .expect("write manifest");
        assert!(manager.reload(), "new fingerprint should be attempted");
        assert_eq!(manager.snapshot().sources, active_sources);
        assert_eq!(manager.manifest(), active_manifest);
        assert_eq!(manager.epoch(), active_epoch);
        assert!(
            manager.snapshot().issues.iter().any(|issue| issue.path.is_some()),
            "failed reload should surface an issue"
        );
        assert!(!manager.reload(), "same failed fingerprint must not be retried every call");
    }

    #[test]
    fn successful_reload_after_fix_swaps_context_and_increments_epoch() {
        let dir = TestTempDir::new("recovery");
        let entry = dir.path().join("test.amx");
        std::fs::write(&entry, "#0s\n").expect("write source");
        let mut manager = DocumentPluginManager::with_plugins(
            entry.clone(),
            dir.path().to_path_buf(),
            vec![Arc::new(DoublePlugin) as Arc<dyn ExtensionPlugin>],
        );
        let before_epoch = manager.epoch();

        std::fs::write(
            dir.path().join("bad.amx-plugin.toml"),
            "library = \"missing.so\"\n[[primitives]]\ntype_name = \"Gauge\"\n",
        )
        .expect("write manifest");
        manager.reload();
        std::fs::write(
            dir.path().join("bad.amx-plugin.toml"),
            "[[primitives]]\ntype_name = \"Gauge\"\n",
        )
        .expect("write fixed manifest");

        assert!(manager.reload(), "fixed fingerprint should be applied");
        assert!(manager.epoch() > before_epoch);
        assert!(manager.manifest().primitives.iter().any(|p| p.type_name == "Gauge"));
        assert!(manager.snapshot().issues.is_empty());
    }

    #[test]
    fn no_op_reload_keeps_epoch_unchanged() {
        let dir = TestTempDir::new("noop");
        let entry = dir.path().join("test.amx");
        std::fs::write(&entry, "#0s\n").expect("write source");
        let mut manager = DocumentPluginManager::new(entry, dir.path().to_path_buf());
        let epoch = manager.epoch();
        assert!(!manager.reload());
        assert_eq!(manager.epoch(), epoch);
    }

    #[test]
    fn malformed_manifest_is_reported_and_removal_clears_the_issue_without_reloading() {
        let dir = TestTempDir::new("malformed-plugin");
        let mut manager =
            DocumentPluginManager::new(dir.path().join("test.amx"), dir.path().into());
        let context = manager.context();
        let epoch = manager.epoch();
        let path = dir.path().join("broken.amx-plugin.toml");
        std::fs::write(&path, "[[primitives").unwrap();

        assert!(manager.reload());
        assert_eq!(manager.snapshot().issues[0].path.as_ref(), Some(&path));
        assert!(!manager.reload());

        std::fs::remove_file(&path).unwrap();
        assert!(manager.reload());
        assert!(manager.snapshot().issues.is_empty());
        assert!(!manager.reload());
        assert!(Arc::ptr_eq(&manager.context(), &context));
        assert_eq!(manager.epoch(), epoch);
    }
}
