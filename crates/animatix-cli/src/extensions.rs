use std::path::{Path, PathBuf};

#[cfg(feature = "plugin-loading")]
use animatix::extension_plugin::NativePlugin;
use animatix::extension_plugin::{PluginDisposer, PluginLoader};
use animatix_analyzer::ExtensionManifest;
pub use animatix_analyzer::is_manifest_filename as is_manifest_path;

/// Extensions loaded from CLI `--plugin` arguments.
pub struct CliExtensions {
    loader: PluginLoader,
    pub manifests: Vec<ExtensionManifest>,
}

impl Default for CliExtensions {
    fn default() -> Self {
        Self::new()
    }
}

impl CliExtensions {
    pub fn new() -> Self {
        Self {
            loader: PluginLoader::new(),
            manifests: Vec::new(),
        }
    }

    pub fn install_into(
        &self,
        ctx: &mut animatix::extension_context::ExtensionContext,
    ) -> Result<Vec<PluginDisposer>, String> {
        self.loader.install_all(ctx).map_err(|err| err.to_string())
    }

    pub fn merged_manifest(&self) -> ExtensionManifest {
        ExtensionManifest::merge(&self.manifests)
    }
}

/// Load manifests and native plugin libraries named on the command line.
pub fn load_cli_extensions(paths: &[PathBuf]) -> Result<CliExtensions, String> {
    let mut extensions = CliExtensions::new();
    for path in paths {
        if is_manifest_path(path) {
            let source = std::fs::read_to_string(path)
                .map_err(|err| format!("Cannot read {}: {err}", path.display()))?;
            let manifest = ExtensionManifest::from_toml(&source)
                .map_err(|err| format!("Invalid manifest {}: {err}", path.display()))?;
            if let Some(library) = manifest.library.as_deref() {
                let library_path = path.parent().unwrap_or_else(|| Path::new(".")).join(library);
                extensions.loader.register(load_native_plugin(&library_path)?);
            }
            extensions.manifests.push(manifest);
        } else if is_native_library_path(path) {
            extensions.loader.register(load_native_plugin(path)?);
        } else {
            return Err(format!(
                "Unsupported plugin path '{}': expected a .amx-plugin.toml manifest or native library",
                path.display()
            ));
        }
    }
    Ok(extensions)
}

#[cfg(feature = "plugin-loading")]
fn load_native_plugin(
    path: &Path,
) -> Result<Box<dyn animatix::extension_plugin::ExtensionPlugin>, String> {
    NativePlugin::load(path)
        .map(|plugin| Box::new(plugin) as Box<dyn animatix::extension_plugin::ExtensionPlugin>)
        .map_err(|err| err.to_string())
}

#[cfg(not(feature = "plugin-loading"))]
fn load_native_plugin(
    _path: &Path,
) -> Result<Box<dyn animatix::extension_plugin::ExtensionPlugin>, String> {
    Err("native plugin loading is unavailable in this build; rebuild with the `plugin-loading` feature"
        .to_string())
}

pub fn is_native_library_path(path: &Path) -> bool {
    matches!(path.extension().and_then(|ext| ext.to_str()), Some("so" | "dylib" | "dll"))
}
