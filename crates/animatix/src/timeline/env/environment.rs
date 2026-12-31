use smallvec::SmallVec;

use super::value::{ENV_INSTANCE_COUNTER, EnvStamp};
use super::*;

/// Inline storage for one `LetChain` scope (the common case is 1–2 bindings).
type LetScope = SmallVec<[(String, Value); 2]>;

/// Map of Audio actor label -> `(start_time_s, AudioSpectrum)`.
pub(crate) type AudioSpectrumMap =
    HashMap<String, (f64, Arc<crate::timeline::audio_analysis::AudioSpectrum>)>;

fn fresh_env_instance() -> u32 {
    ENV_INSTANCE_COUNTER.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
}

/// Variable environment for expression evaluation.
///
/// Uses an override layer over an optional shared base to avoid copying
/// large stdlib maps on every frame.
pub struct Environment {
    pub(crate) overrides: EnvMap,
    /// Shared read-only closure capture layer; `overrides` shadows it without cloning the capture map.
    pub(crate) captured_base: Option<Arc<HashMap<String, Value>>>,
    /// Actor handles predeclared before the statement walk. Local writes shadow this layer.
    pub(super) seeded_actors: Option<Arc<EnvMap>>,
    /// Low-priority built-in canvas geometry (`w`, `h`, `center`, `scene.*`).
    pub(crate) canvas_defaults: Option<Arc<super::CanvasBuiltinValues>>,
    /// Reusable operand storage for the active prepared modifier program.
    /// Read-only numeric input layer. It sits above global mutable overrides
    /// and tracks, while lexical let scopes and function/sample bindings still
    /// shadow it normally. Frame writers therefore cannot mask an external
    /// input, and closure parameters keep their lexical meaning.
    pub(crate) runtime_inputs: Option<Arc<std::collections::BTreeMap<String, Value>>>,
    /// Baked time-series for exported `evolve` `pub state` variables, callable as `state_var(s)`.
    pub(crate) baked_signals:
        Option<Arc<HashMap<String, crate::timeline::evolve::BakedTrackState>>>,
    /// Resolved local-space `BezPath` + affine transform for `Path` actors, used by `path_point`/`path_angle`.
    pub(crate) actor_paths: Option<Arc<HashMap<String, (kurbo::BezPath, kurbo::Affine)>>>,
    /// Declared `Box3D` / `Cylinder` labels mapped to their `SpatialRole` for
    /// O(1) build-time `face(actor, slot)` checks without per-env marker keys.
    pub(crate) spatial_face_solids:
        Option<Arc<HashMap<String, animatix_core::spatial::SpatialRole>>>,
    /// Precomputed 60 Hz 3-band audio spectra keyed by Audio actor label.
    pub(crate) audio_spectra: Option<Arc<AudioSpectrumMap>>,
    /// Shared base layer. `get()` checks overrides first, then falls back to
    /// base. Keeps the ~90-entry stdlib map out of every
    /// [`Timeline::build_frame_env`] copy.
    pub(crate) base: Option<Arc<EnvMap>>,
    /// Read-only view of scene actor references available to isolated user
    /// function environments. Lookups filter this base to ActorRef values, so
    /// module functions can resolve authored scene actors without inheriting
    /// caller locals or copying the scene environment.
    pub(super) actor_ref_base: Option<Arc<EnvMap>>,
    /// Callable contracts visible in this lexical environment. The shared
    /// table avoids cloning descriptor metadata into every frame environment.
    pub(crate) callable_descriptors:
        Arc<std::collections::HashMap<String, Arc<animatix_core::callable::CallableDescriptor>>>,
    /// Build-time values may create plans and mutate the host Timeline;
    /// frame-time expressions may call only pure, frame-safe functions.
    pub(crate) evaluation_phase: EvaluationPhase,
    pub(crate) spatial_domain: animatix_core::spatial::Domain,
    /// The immutable frame clock used by internal interval guards. It stays
    /// separate from the authored `t` binding so a local variable may shadow it.
    pub(crate) frame_time_seconds: Option<f64>,
    /// Whether the current lexical environment binds authored `t` explicitly.
    /// This is metadata for plan-local clock rewriting, not a frame value.
    pub(crate) authored_t_binding: std::cell::Cell<bool>,
    /// Source module for relative assets created by build-time functions and
    /// timeline plans. Frame environments inherit this immutable origin.
    pub(crate) source_path: Option<Arc<std::path::PathBuf>>,
    /// Loaded source functions used to bind method templates captured by
    /// timeline expressions. This is compiler metadata, not frame state.
    pub(crate) function_context: Option<Arc<crate::module::FunctionContext>>,
    /// Host-level values such as configured palette entries and CLI defines.
    /// Pure functions inherit this table without inheriting caller locals.
    pub(super) host_globals: Arc<HashMap<String, Value>>,
    /// Component method templates available in the current expanded build
    /// scope. This is callable-resolution metadata, not per-actor ECS state.
    pub(super) component_methods: Arc<HashMap<String, HashMap<String, Value>>>,
    /// Immutable prebound callables addressed by the `MethodTableId` stored
    /// on the corresponding World entity. IDs index this scene-local vector;
    /// frame dispatch never resolves an actor label through `component_methods`.
    pub(crate) component_method_tables: Arc<Vec<Arc<HashMap<String, Value>>>>,
    /// Active lexical component-method scope, set only while evaluating one
    /// component method. It permits private calls from that component body.
    pub(crate) active_component_scope: Option<Arc<super::value::ComponentMethodScope>>,
    /// Dual-variable binding overlay for plot sampling.
    /// Avoids cloning the entire overrides map for every sample point.
    /// Two slots allow setting both `x` and `y` for scalar/vector field evaluation.
    pub(crate) bindings: [Option<(String, Value)>; 2],
    /// Memoization identity; see [`EnvStamp`]. Bumped on every mutation.
    stamp: EnvStamp,
    /// LetChain scoped stack (see `push_let_scope`/`pop_let_scope`): the
    /// expression cache consults `let_epoch` so values computed inside a
    /// let-scope are never reused outside it. `RefCell` keeps
    /// `evaluate_expr(&Expr, &Environment)` signatures unchanged.
    pub(crate) let_scopes: std::cell::RefCell<Vec<LetScope>>,
    /// Cache-key epoch bumped on every let-scope push/pop (see `let_epoch`).
    let_epoch: std::cell::Cell<u64>,
}

impl Clone for Environment {
    fn clone(&self) -> Self {
        Self {
            overrides: self.overrides.clone(),
            captured_base: self.captured_base.clone(),
            seeded_actors: self.seeded_actors.clone(),
            canvas_defaults: self.canvas_defaults.clone(),
            runtime_inputs: self.runtime_inputs.clone(),
            baked_signals: self.baked_signals.clone(),
            actor_paths: self.actor_paths.clone(),
            spatial_face_solids: self.spatial_face_solids.clone(),
            audio_spectra: self.audio_spectra.clone(),
            base: self.base.clone(),
            actor_ref_base: self.actor_ref_base.clone(),
            callable_descriptors: Arc::clone(&self.callable_descriptors),
            evaluation_phase: self.evaluation_phase,
            spatial_domain: self.spatial_domain,
            frame_time_seconds: self.frame_time_seconds,
            authored_t_binding: std::cell::Cell::new(self.authored_t_binding.get()),
            source_path: self.source_path.clone(),
            function_context: self.function_context.clone(),
            host_globals: Arc::clone(&self.host_globals),
            component_methods: Arc::clone(&self.component_methods),
            component_method_tables: Arc::clone(&self.component_method_tables),
            active_component_scope: self.active_component_scope.clone(),
            bindings: self.bindings.clone(),
            // A fresh instance id keeps the clone's cache entries from ever
            // colliding with the original's, even if both sides mutate.
            stamp: EnvStamp {
                instance: fresh_env_instance(),
                version: 0,
            },
            let_scopes: std::cell::RefCell::new(self.let_scopes.borrow().clone()),
            let_epoch: std::cell::Cell::new(self.let_epoch.get()),
        }
    }
}

impl Default for Environment {
    fn default() -> Self {
        Self::new()
    }
}

impl Environment {
    /// Create an empty environment with no base layer.
    pub fn new() -> Self {
        Environment {
            overrides: EnvMap::default(),
            captured_base: None,
            seeded_actors: None,
            canvas_defaults: None,
            runtime_inputs: None,
            baked_signals: None,
            actor_paths: None,
            spatial_face_solids: None,
            audio_spectra: None,
            base: None,
            actor_ref_base: None,
            callable_descriptors: Arc::new(std::collections::HashMap::new()),
            evaluation_phase: EvaluationPhase::Build,
            spatial_domain: Default::default(),
            frame_time_seconds: None,
            authored_t_binding: std::cell::Cell::new(false),
            source_path: None,
            function_context: None,
            host_globals: Arc::new(HashMap::new()),
            component_methods: Arc::new(HashMap::new()),
            component_method_tables: Arc::new(Vec::new()),
            active_component_scope: None,
            bindings: [None, None],
            stamp: EnvStamp {
                instance: fresh_env_instance(),
                version: 0,
            },
            let_scopes: std::cell::RefCell::new(Vec::new()),
            let_epoch: std::cell::Cell::new(0),
        }
    }

    /// Shallowly clone read-only layers without copying `overrides` or `let_scopes`.
    pub(crate) fn clone_without_overrides(&self) -> Self {
        Environment {
            overrides: EnvMap::default(),
            captured_base: None,
            seeded_actors: self.seeded_actors.clone(),
            canvas_defaults: self.canvas_defaults.clone(),
            runtime_inputs: self.runtime_inputs.clone(),
            baked_signals: self.baked_signals.clone(),
            actor_paths: self.actor_paths.clone(),
            spatial_face_solids: self.spatial_face_solids.clone(),
            audio_spectra: self.audio_spectra.clone(),
            base: self.base.clone(),
            actor_ref_base: self.actor_ref_base.clone(),
            callable_descriptors: Arc::clone(&self.callable_descriptors),
            evaluation_phase: self.evaluation_phase,
            spatial_domain: self.spatial_domain,
            frame_time_seconds: self.frame_time_seconds,
            authored_t_binding: std::cell::Cell::new(self.authored_t_binding.get()),
            source_path: self.source_path.clone(),
            function_context: self.function_context.clone(),
            host_globals: Arc::clone(&self.host_globals),
            component_methods: Arc::clone(&self.component_methods),
            component_method_tables: Arc::clone(&self.component_method_tables),
            active_component_scope: self.active_component_scope.clone(),
            bindings: self.bindings.clone(),
            stamp: EnvStamp {
                instance: fresh_env_instance(),
                version: 0,
            },
            let_scopes: std::cell::RefCell::new(Vec::new()),
            let_epoch: std::cell::Cell::new(0),
        }
    }

    /// Create an empty environment with the given initial capacity.
    pub fn with_capacity(capacity: usize) -> Self {
        Environment {
            overrides: HashMap::with_capacity_and_hasher(capacity, Default::default()),
            captured_base: None,
            seeded_actors: None,
            canvas_defaults: None,
            runtime_inputs: None,
            baked_signals: None,
            actor_paths: None,
            spatial_face_solids: None,
            audio_spectra: None,
            base: None,
            actor_ref_base: None,
            callable_descriptors: Arc::new(std::collections::HashMap::new()),
            evaluation_phase: EvaluationPhase::Build,
            spatial_domain: Default::default(),
            frame_time_seconds: None,
            authored_t_binding: std::cell::Cell::new(false),
            source_path: None,
            function_context: None,
            host_globals: Arc::new(HashMap::new()),
            component_methods: Arc::new(HashMap::new()),
            component_method_tables: Arc::new(Vec::new()),
            active_component_scope: None,
            bindings: [None, None],
            stamp: EnvStamp {
                instance: fresh_env_instance(),
                version: 0,
            },
            let_scopes: std::cell::RefCell::new(Vec::new()),
            let_epoch: std::cell::Cell::new(0),
        }
    }

    /// Create an environment with a shared base layer.
    pub fn with_base(base: Arc<EnvMap>) -> Self {
        Environment {
            overrides: EnvMap::default(),
            captured_base: None,
            seeded_actors: None,
            canvas_defaults: None,
            runtime_inputs: None,
            baked_signals: None,
            actor_paths: None,
            spatial_face_solids: None,
            audio_spectra: None,
            base: Some(base),
            actor_ref_base: None,
            callable_descriptors: Arc::new(std::collections::HashMap::new()),
            evaluation_phase: EvaluationPhase::Build,
            spatial_domain: Default::default(),
            frame_time_seconds: None,
            authored_t_binding: std::cell::Cell::new(false),
            source_path: None,
            function_context: None,
            host_globals: Arc::new(HashMap::new()),
            component_methods: Arc::new(HashMap::new()),
            component_method_tables: Arc::new(Vec::new()),
            active_component_scope: None,
            bindings: [None, None],
            stamp: EnvStamp {
                instance: fresh_env_instance(),
                version: 0,
            },
            let_scopes: std::cell::RefCell::new(Vec::new()),
            let_epoch: std::cell::Cell::new(0),
        }
    }

    /// Record a content mutation for cache identity (see [`EnvStamp`]).
    ///
    /// Must be called by every path that mutates `overrides` or `bindings`
    /// directly instead of going through the mutating methods.
    #[inline]
    pub(crate) fn mark_mutated(&mut self) {
        self.stamp.version += 1;
    }

    /// Push a LetChain scope: a set of `let` bindings visible until the
    /// matching [`Self::pop_let_scope`]. Innermost scope wins lookups (see
    /// `get`). Uses interior mutability so expression evaluation can open a
    /// scope through a shared `&Environment` reference.
    pub(crate) fn push_let_scope(&self, bindings: impl IntoIterator<Item = (String, Value)>) {
        self.let_scopes.borrow_mut().push(bindings.into_iter().collect());
        self.let_epoch.set(self.let_epoch.get() + 1);
    }

    /// Insert or replace a name in the innermost lexical scope.
    pub(crate) fn set_let_binding(&self, name: &str, value: Value) {
        let mut scopes = self.let_scopes.borrow_mut();
        let scope = scopes.last_mut().expect("lexical bindings require an active let scope");
        if let Some((_, existing)) = scope.iter_mut().find(|(key, _)| key == name) {
            *existing = value;
        } else {
            scope.push((name.to_string(), value));
        }
        self.let_epoch.set(self.let_epoch.get() + 1);
    }

    /// Current depth of active lexical let scopes.
    #[inline]
    pub(crate) fn let_scope_depth(&self) -> usize {
        self.let_scopes.borrow().len()
    }

    /// Rebind a function-local name starting at `base_depth`, updating its
    /// nearest existing lexical binding in `scopes[base_depth..]` or inserting
    /// it into `scopes[base_depth]`. Isolates nested function calls sharing
    /// the caller's `Environment` without cloning.
    pub(crate) fn set_function_local_binding_from(
        &self,
        base_depth: usize,
        name: &str,
        value: Value,
    ) {
        let mut scopes = self.let_scopes.borrow_mut();
        assert!(
            scopes.len() > base_depth,
            "function-local bindings require an active function scope"
        );
        let scope_index = scopes[base_depth..]
            .iter()
            .rposition(|scope| scope.iter().any(|(key, _)| key == name))
            .map_or(base_depth, |offset| base_depth + offset);
        let scope = &mut scopes[scope_index];
        if let Some((_, existing)) = scope.iter_mut().find(|(key, _)| key == name) {
            *existing = value;
        } else {
            scope.push((name.to_string(), value));
        }
        self.let_epoch.set(self.let_epoch.get() + 1);
    }

    /// Pop the innermost LetChain scope pushed by [`Self::push_let_scope`].
    pub(crate) fn pop_let_scope(&self) {
        self.let_scopes.borrow_mut().pop();
        self.let_epoch.set(self.let_epoch.get() + 1);
    }

    /// Monotonic epoch that changes on every let-scope push/pop. Part of the
    /// expression-cache key (see `utils::evaluate_expr`): a cached value
    /// computed under one let-scope must never be reused under another.
    pub(crate) fn let_epoch(&self) -> u64 {
        self.let_epoch.get()
    }

    /// Cache identity for expression memoization (see [`EnvStamp`]).
    #[inline]
    pub(crate) fn stamp(&self) -> EnvStamp {
        self.stamp
    }

    /// Reserve additional capacity in the override layer.
    pub fn reserve_overrides(&mut self, additional: usize) {
        self.overrides.reserve(additional);
    }

    /// Insert or overwrite a variable in the override layer.
    ///
    /// On a pooled environment (see `Timeline::build_frame_env`) the
    /// key already exists, so `get_mut`-first overwrites the stored value in
    /// place — no key copy at all. The `insert` path only fires for keys the
    /// pool has not seen.
    pub fn set(&mut self, name: &str, value: Value) {
        self.mark_mutated();
        match self.overrides.get_mut(name) {
            Some(slot) => *slot = value,
            None => {
                self.overrides.insert(name.to_string(), value);
            },
        }
    }

    /// [`Self::set`] taking an owned key: callers that already built a `String`
    /// key move it in instead of paying a second copy inside `set`.
    pub fn set_owned(&mut self, name: String, value: Value) {
        self.mark_mutated();
        match self.overrides.get_mut(name.as_str()) {
            Some(slot) => *slot = value,
            None => {
                self.overrides.insert(name, value);
            },
        }
    }

    /// Set an authored lexical `t` binding and record its source-level origin.
    pub(crate) fn set_authored_t(&mut self, value: Value) {
        self.set("t", value);
        self.authored_t_binding.set(true);
    }

    /// Restore the authored-`t` metadata captured at a lexical scope boundary.
    pub(crate) fn set_authored_t_binding(&self, bound: bool) {
        self.authored_t_binding.set(bound);
    }

    /// Whether `t` is currently supplied by a source binding.
    pub(crate) fn has_authored_t_binding(&self) -> bool {
        self.authored_t_binding.get()
    }

    /// Set the source module used by values created in this lexical scope.
    pub(crate) fn set_source_path(&mut self, source_path: Option<Arc<std::path::PathBuf>>) {
        self.source_path = source_path;
        self.mark_mutated();
    }

    /// Install the loaded module context for plans and component-method
    /// templates created in this lexical environment.
    pub(crate) fn set_function_context(
        &mut self,
        context: Option<Arc<crate::module::FunctionContext>>,
    ) {
        self.function_context = context;
        self.mark_mutated();
    }

    /// Source module associated with this lexical scope, when file-backed.
    pub(crate) fn source_path(&self) -> Option<&std::path::Path> {
        self.source_path.as_deref().map(std::path::PathBuf::as_path)
    }

    /// Set a host-controlled global and remember it for isolated function scopes.
    pub fn set_host_global(&mut self, name: &str, value: Value) {
        self.set(name, value.clone());
        Arc::make_mut(&mut self.host_globals).insert(name.to_string(), value);
    }

    /// Whether a host value is explicitly retained across isolated scopes.
    pub(crate) fn has_host_global(&self, name: &str) -> bool {
        !self.host_globals.is_empty() && self.host_globals.contains_key(name)
    }

    /// Borrow the immutable host-global table pointer for cache keying.
    pub(crate) fn host_globals_arc(&self) -> &Arc<HashMap<String, Value>> {
        &self.host_globals
    }

    /// Materialize this environment's base + overrides into a frozen shared map.
    pub(crate) fn freeze_bindings_arc(&self) -> Arc<EnvMap> {
        let mut merged = self.base.as_ref().map_or_else(EnvMap::default, |base| (**base).clone());
        for (k, v) in &self.overrides {
            merged.insert(k.clone(), v.clone());
        }
        Arc::new(merged)
    }

    /// Instantiate a lightweight frame-time environment backed by a cached frozen
    /// module base map without cloning HashMaps or re-evaluating module `let`s.
    pub(crate) fn from_cached_module_base(
        base: Arc<EnvMap>,
        source_path: Option<Arc<std::path::PathBuf>>,
        caller_env: &Environment,
        context: &Arc<crate::module::FunctionContext>,
    ) -> Self {
        let mut local = Environment::with_base(base);
        local.callable_descriptors = Arc::clone(&caller_env.callable_descriptors);
        local.host_globals = Arc::clone(&caller_env.host_globals);
        local.component_method_tables = Arc::clone(&caller_env.component_method_tables);
        local.actor_ref_base =
            caller_env.actor_ref_base.clone().or_else(|| caller_env.base.clone());
        local.function_context = Some(Arc::clone(context));
        local.evaluation_phase = caller_env.evaluation_phase;
        local.spatial_domain = caller_env.spatial_domain;
        local.spatial_face_solids = caller_env.spatial_face_solids.clone();
        local.canvas_defaults = caller_env.canvas_defaults.clone();
        local.frame_time_seconds = caller_env.frame_time_seconds;
        local.source_path = source_path;
        local
    }

    /// Retain callable and lexical metadata when constructing a frame over a
    /// shared value base. This borrows immutable tables without copying their
    /// values into the pooled frame override map.
    pub(crate) fn inherit_frame_metadata_from(&mut self, source: &Environment) {
        self.callable_descriptors = Arc::clone(&source.callable_descriptors);
        self.host_globals = Arc::clone(&source.host_globals);
        self.component_method_tables = Arc::clone(&source.component_method_tables);
        self.actor_ref_base = source.actor_ref_base.clone();
        self.canvas_defaults = source.canvas_defaults.clone();
        self.function_context = source.function_context.clone();
        self.source_path = source.source_path.clone();
        self.baked_signals = source.baked_signals.clone();
        self.actor_paths = source.actor_paths.clone();
        self.audio_spectra = source.audio_spectra.clone();
        self.active_component_scope = None;
    }

    /// Inherit host globals and frame-only inputs without copying caller locals.
    pub(crate) fn inherit_host_context_from(&mut self, source: &Environment) {
        self.host_globals = Arc::clone(&source.host_globals);
        self.component_methods = if source.is_frame_phase() {
            Arc::new(HashMap::new())
        } else {
            Arc::clone(&source.component_methods)
        };
        self.component_method_tables = Arc::clone(&source.component_method_tables);
        self.actor_ref_base = source.actor_ref_base.clone().or_else(|| source.base.clone());
        self.function_context = source.function_context.clone();
        self.evaluation_phase = source.evaluation_phase;
        self.spatial_domain = source.spatial_domain;
        self.spatial_face_solids = source.spatial_face_solids.clone();
        if !self.host_globals.is_empty() {
            let globals = self
                .host_globals
                .iter()
                .map(|(name, value)| (name.clone(), value.clone()))
                .collect::<Vec<_>>();
            for (name, value) in globals {
                self.set(&name, value);
            }
        }
        self.set_runtime_inputs(source.runtime_inputs.clone());
        self.baked_signals = source.baked_signals.clone();
        self.actor_paths = source.actor_paths.clone();
        self.audio_spectra = source.audio_spectra.clone();
        self.canvas_defaults = source.canvas_defaults.clone();
        self.frame_time_seconds = source.frame_time_seconds;
    }

    /// Register a 60 Hz 3-band spectrum for an Audio actor label.
    pub(crate) fn insert_audio_spectrum(
        &mut self,
        label: String,
        start_time_s: f64,
        spectrum: Arc<crate::timeline::audio_analysis::AudioSpectrum>,
    ) {
        let mut map = self.audio_spectra.as_deref().cloned().unwrap_or_default();
        map.insert(label, (start_time_s, spectrum));
        self.audio_spectra = Some(Arc::new(map));
        self.stamp.version += 1;
    }

    /// Sample normalized audio band energy in `[0.0, 1.0]` at the current frame/build clock.
    pub(crate) fn sample_audio_band(&self, target: &str, band: usize) -> f64 {
        let Some((start_s, spec)) = self.audio_spectra.as_deref().and_then(|m| m.get(target))
        else {
            return 0.0;
        };
        let t = self.frame_time_seconds.unwrap_or_else(|| match self.get("t") {
            Some(Value::Num(n)) if n.is_finite() => n,
            _ => 0.0,
        });
        spec.sample((t - start_s).max(0.0), band)
    }

    /// Mark this environment as evaluating a frame-time expression.
    pub(crate) fn set_frame_phase(&mut self) {
        self.evaluation_phase = EvaluationPhase::Frame;
    }

    /// Set the internal frame clock independently of the script-visible `t`.
    pub(crate) fn set_frame_time_seconds(&mut self, seconds: f64) {
        self.frame_time_seconds = Some(seconds);
    }

    /// Replace the map of callable baked `evolve` `pub state` time signals.
    pub(crate) fn set_baked_signals(
        &mut self,
        signals: Option<Arc<HashMap<String, crate::timeline::evolve::BakedTrackState>>>,
    ) {
        self.baked_signals = signals;
        self.stamp.version += 1;
    }

    /// Register a walk-time `Pending` baked signal so build-time probes resolve cleanly.
    pub(crate) fn insert_pending_baked_signal(
        &mut self,
        name: String,
        state: crate::timeline::evolve::BakedTrackState,
    ) {
        let mut map = self.baked_signals.as_deref().cloned().unwrap_or_default();
        map.insert(name, state);
        self.baked_signals = Some(Arc::new(map));
        self.stamp.version += 1;
    }

    /// Look up a callable `pub state` signal by name.
    pub(crate) fn baked_signal(
        &self,
        name: &str,
    ) -> Option<&crate::timeline::evolve::BakedTrackState> {
        self.baked_signals.as_deref()?.get(name)
    }

    /// Whether this environment exposes any baked `evolve` `pub state` signals.
    pub(crate) fn has_baked_signals(&self) -> bool {
        self.baked_signals.as_deref().is_some_and(|m| !m.is_empty())
    }

    /// Register or update a `Path` actor's local `BezPath` and world affine transform.
    pub(crate) fn set_actor_path(
        &mut self,
        label: String,
        path: kurbo::BezPath,
        affine: kurbo::Affine,
    ) {
        let mut map = self.actor_paths.as_deref().cloned().unwrap_or_default();
        map.insert(label, (path, affine));
        self.actor_paths = Some(Arc::new(map));
        self.stamp.version += 1;
    }

    /// Look up a `Path` actor's `(BezPath, Affine)` for `path_point`/`path_angle`.
    pub(crate) fn actor_path(&self, label: &str) -> Option<&(kurbo::BezPath, kurbo::Affine)> {
        self.actor_paths.as_deref()?.get(label)
    }

    /// Whether this environment is currently used by frame-time evaluation.
    pub(crate) fn is_frame_phase(&self) -> bool {
        self.evaluation_phase == EvaluationPhase::Frame
    }

    /// Install a read-only caller-supplied numeric input layer for this frame.
    /// Frame builders pass `None` on the legacy path so scenes without runtime
    /// inputs keep their prior lookup cost.
    pub(crate) fn set_runtime_inputs(
        &mut self,
        values: Option<Arc<std::collections::BTreeMap<String, Value>>>,
    ) {
        self.mark_mutated();
        self.runtime_inputs = values;
    }

    /// Reset a pooled environment so it is indistinguishable from a freshly
    /// built one: a new memoization identity (see [`EnvStamp`]) and cleared
    /// plot-sampling bindings. The overrides map is deliberately *not*
    /// cleared — its table capacity and key `String` allocations are the
    /// whole point of pooling; the frame-env rebuild overwrites every key it
    /// needs in place via `set`'s `get_mut` fast path.
    pub(crate) fn reset_for_reuse(&mut self) {
        self.stamp = EnvStamp {
            instance: fresh_env_instance(),
            version: 0,
        };
        self.bindings = [None, None];
        self.captured_base = None;
        self.runtime_inputs = None;
        self.actor_ref_base = None;
        self.canvas_defaults = None;
        self.frame_time_seconds = None;
        self.authored_t_binding.set(false);
        self.let_scopes.borrow_mut().clear();
        self.let_epoch.set(0);
    }
}

/// Evaluation stage for expression calls.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum EvaluationPhase {
    /// Build-time evaluation can create and lower timeline plans.
    #[default]
    Build,
    /// Frame-time evaluation is pure and cannot create/execute plans.
    Frame,
}

#[cfg(test)]
mod seeded_actor_tests {
    use super::*;

    #[test]
    fn shared_handles_keep_shadowing_and_lexical_capture() {
        let target = Value::ActorRef(crate::timeline::plan_value::ActorRef::caller("target"));
        let mut env = Environment::new();
        env.set("target", Value::Num(1.0));
        env.share_seeded_actors([("target".to_owned(), target.clone())].into_iter().collect());
        let mut local = env.clone();
        local.set("target", Value::Num(2.0));
        assert!(matches!(local.get("target"), Some(Value::Num(2.0))));
        assert!(matches!(env.get("target"), Some(Value::ActorRef(_))));
        local.overrides.remove("target");

        let captured = crate::timeline::CapturedEnv::snapshot(&local);
        let mut restored = Environment::new();
        captured.merge_into(&mut restored);
        assert!(matches!(restored.get("target"), Some(Value::ActorRef(_))));
        local.materialize_seeded_actors();
        assert!(matches!(local.overrides.get("target"), Some(Value::ActorRef(_))));
    }
}
