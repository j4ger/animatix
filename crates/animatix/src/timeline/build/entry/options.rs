//! Optional inputs for the timeline build entry point.
//!
//! [`BuildOptions`] is the single carrier for everything the build accepts
//! beyond the AST and the namespace map. Every public build entry point builds
//! one of these and delegates to [`Timeline::build_with_options`], so the
//! lowering pass has exactly one signature to thread.

use std::path::Path;
use std::sync::Arc;

use super::*;

/// A predecessor scene's carried state plus what re-rooting it needs.
///
/// Bundled as one value because the four fields only make sense together: a
/// carry bag without its source timeline cannot resolve layout-managed world
/// positions, and `source_duration_ms`/`dims` are sampled from that timeline.
#[derive(Clone, Copy)]
pub struct CarryInput<'a> {
    /// Actors (and camera) to thread into the scene being built.
    pub bag: &'a crate::timeline::persistence::CarryBag,
    /// The predecessor timeline the bag was computed from.
    pub source_timeline: &'a Timeline,
    /// Duration of the predecessor scene in milliseconds.
    pub source_duration_ms: u64,
    /// Scene pixel dimensions `[width, height]`.
    pub dims: [f64; 2],
}

/// Optional inputs for [`Timeline::build_with_options`].
///
/// `..Default::default()` reproduces [`Timeline::build_with_diagnostics`]:
/// fresh font context, production quality, no carry, no asset cache, the
/// built-in primitive registry, no extensions, no `--set` overrides and
/// persistence warnings enabled.
///
/// Cheap to clone: the heavy inputs are `Arc`s and the rest are references.
#[derive(Clone, Default)]
pub struct BuildOptions<'a> {
    /// Shared font database. `None` creates a fresh one for this build.
    pub font_context: Option<Arc<crate::renderer::text::FontContext>>,
    /// Build fidelity. `None` is [`BuildQuality::Production`].
    pub quality: Option<BuildQuality>,
    /// Previously resolved narration cues for this document's draft preview.
    pub draft_cue_times: crate::narration::DraftCueTimes<'a>,
    /// Carried state from a predecessor scene (multi-scene composition).
    pub carry: Option<CarryInput<'a>>,
    /// Asset cache carried from a previous build.
    pub asset_cache: Option<Arc<super::assets::AssetCache>>,
    /// Keep native asset revisions for live reload, including attempted reads.
    pub observe_disk_sources: bool,
    /// Primitive registry to install. `None` keeps the timeline's default, or
    /// the one carried by [`Self::extensions`] when an extension context is set.
    pub primitive_registry: Option<Arc<crate::primitives::PrimitiveRegistry>>,
    /// Extension context installed into the timeline and its build environment.
    pub extensions: Option<Arc<crate::extension_context::ExtensionContext>>,
    /// `--set NAME=VALUE` overrides applied to the build environment.
    pub defines: &'a [(String, String)],
    /// Pre-validated typed work-level parameter values injected directly without string round-tripping.
    pub input_values: Option<&'a std::collections::BTreeMap<String, Value>>,
    /// Optional logical canvas override `(width, height)` supplied via CLI `--canvas`.
    pub canvas_override: Option<(u32, u32)>,
    /// Suppress the `PersistTargetNotCarried` warning that
    /// [`crate::composition::BuildTarget::build_with_options`] emits for persisted actors in a
    /// single-scene program.
    ///
    /// Defaults to `false` (warning emitted). The web player sets it because
    /// its single-scene documents have no successor scene by construction and
    /// it renders the diagnostic list to the user — it reports persistence
    /// resetting between loops instead.
    pub skip_persist_target_warning: bool,
    /// Loaded-module lexical functions and source declarations.
    pub function_context: Option<&'a crate::module::FunctionContext>,
    /// Source module whose lexical scope should seed this build.
    pub function_scope: Option<&'a Path>,
    /// Bound component method templates retained by component expansion.
    pub instance_methods: Option<&'a crate::module::InstanceFnRegistry>,
    /// Per-scene component method registries from component expansion.
    pub scene_methods:
        Option<&'a std::collections::HashMap<String, crate::module::InstanceFnRegistry>>,
    /// Component template origins retained by component expansion.
    pub component_origins: Option<&'a crate::module::ComponentOriginRegistry>,
    /// Per-scene component template origins from component expansion.
    pub scene_component_origins:
        Option<&'a std::collections::HashMap<String, crate::module::ComponentOriginRegistry>>,
    /// Scene-independent modifier block caches from the prior successful build.
    pub modifier_caches: &'a [Arc<crate::timeline::modifiers::ModifierCache>],
    /// Optional content-hashed cache of baked `evolve` simulation blocks
    /// shared across incremental/hot-reload rebuilds.
    pub evolve_bake_cache: Option<Arc<crate::timeline::evolve::EvolveBakeCache>>,
    /// Optional catalog of user-defined custom themes loaded from `animatix.toml` / `themes/*.toml`.
    pub theme_catalog: Option<Arc<crate::timeline::colorscheme::ThemeCatalog>>,
    /// Force synthesizing empty solid face slots even when this scene's own AST does not
    /// reference `.faces` (used by multi-scene compositions when another scene references `.faces`).
    pub(crate) force_synthesize_faces: bool,
}

impl<'a> BuildOptions<'a> {
    /// Use a loaded program's private and public function scopes.
    #[must_use]
    pub fn with_function_context(
        mut self,
        function_context: &'a crate::module::FunctionContext,
    ) -> Self {
        self.function_context = Some(function_context);
        self
    }

    /// Seed names from `source_path`'s lexical module for an imported scene.
    #[must_use]
    pub fn with_function_scope(mut self, source_path: &'a Path) -> Self {
        self.function_scope = Some(source_path);
        self
    }

    /// Install the component method definitions produced with expanded AST.
    #[must_use]
    pub fn with_instance_methods(mut self, methods: &'a crate::module::InstanceFnRegistry) -> Self {
        self.instance_methods = Some(methods);
        self
    }

    /// Use a syntax layer's fully expanded statements and method scopes.
    #[must_use]
    pub fn with_expanded(mut self, expanded: &'a crate::module::ExpandedProgram) -> Self {
        self.instance_methods = Some(&expanded.instance_methods);
        self.scene_methods = Some(&expanded.scene_methods);
        self.component_origins = Some(&expanded.component_origins);
        self.scene_component_origins = Some(&expanded.scene_component_origins);
        if let Some(function_context) = expanded.expanded_function_context.as_ref() {
            self.function_context = Some(function_context);
        }
        self
    }

    /// Install scene-scoped component method registries during composition.
    #[must_use]
    pub fn with_scene_methods(
        mut self,
        methods: &'a std::collections::HashMap<String, crate::module::InstanceFnRegistry>,
    ) -> Self {
        self.scene_methods = Some(methods);
        self
    }

    /// Use `font_context` instead of creating a fresh one.
    #[must_use]
    pub fn with_font_context(
        mut self,
        font_context: Arc<crate::renderer::text::FontContext>,
    ) -> Self {
        self.font_context = Some(font_context);
        self
    }

    /// Build at `quality` instead of [`BuildQuality::Production`].
    #[must_use]
    pub fn with_quality(mut self, quality: BuildQuality) -> Self {
        self.quality = Some(quality);
        self
    }

    /// Carry `input` from a predecessor scene into this build.
    #[must_use]
    pub fn with_carry(mut self, input: CarryInput<'a>) -> Self {
        self.carry = Some(input);
        self
    }

    /// Reuse `asset_cache` (and make it the timeline's cache).
    #[must_use]
    pub fn with_asset_cache(mut self, asset_cache: Arc<super::assets::AssetCache>) -> Self {
        self.asset_cache = Some(asset_cache);
        self
    }

    /// Reuse `evolve_bake_cache` across rebuilds to skip re-integrating
    /// unchanged `evolve` simulation blocks.
    #[must_use]
    pub fn with_evolve_bake_cache(
        mut self,
        evolve_bake_cache: Arc<crate::timeline::evolve::EvolveBakeCache>,
    ) -> Self {
        self.evolve_bake_cache = Some(evolve_bake_cache);
        self
    }

    /// Install `primitive_registry` for this build.
    #[must_use]
    pub fn with_primitive_registry(
        mut self,
        primitive_registry: Arc<crate::primitives::PrimitiveRegistry>,
    ) -> Self {
        self.primitive_registry = Some(primitive_registry);
        self
    }

    /// Install an extension context (its primitives and functions included).
    #[must_use]
    pub fn with_context(
        mut self,
        context: Arc<crate::extension_context::ExtensionContext>,
    ) -> Self {
        self.extensions = Some(context);
        self
    }

    /// Apply `--set NAME=VALUE` overrides to the build environment.
    #[must_use]
    pub fn with_defines(mut self, defines: &'a [(String, String)]) -> Self {
        self.defines = defines;
        self
    }

    /// Inject pre-validated typed work-level input values directly into the build environment.
    #[must_use]
    pub fn with_input_values(
        mut self,
        values: &'a std::collections::BTreeMap<String, Value>,
    ) -> Self {
        self.input_values = Some(values);
        self
    }

    /// Override the logical canvas dimensions `(width, height)` for this build.
    #[must_use]
    pub fn with_canvas_override(mut self, canvas: (u32, u32)) -> Self {
        self.canvas_override = Some(canvas);
        self
    }

    /// Install a catalog of resolved user-defined custom themes for this build.
    #[must_use]
    pub fn with_theme_catalog(
        mut self,
        theme_catalog: Arc<crate::timeline::colorscheme::ThemeCatalog>,
    ) -> Self {
        self.theme_catalog = Some(theme_catalog);
        self
    }

    /// The registry this build should install, if any.
    ///
    /// An explicit registry wins; otherwise the extension context's registry is
    /// used so extension primitives stay resolvable when only a context was set.
    pub(super) fn selected_primitive_registry(
        &self,
    ) -> Option<Arc<crate::primitives::PrimitiveRegistry>> {
        self.primitive_registry
            .clone()
            .or_else(|| self.extensions.as_ref().map(|context| context.primitive_registry()))
    }
}
