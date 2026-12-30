//! Frame evaluation and program/frame-cache entry points.

use super::*;
use crate::timeline::utils::sample_tick_millis;

thread_local! {
    static FRAME_OVERRIDES_POOL: std::cell::RefCell<
        Vec<crate::timeline::modifiers::FrameOverrides>,
    > = const { std::cell::RefCell::new(Vec::new()) };
}

pub(super) struct PooledFrameOverrides(pub(super) crate::timeline::modifiers::FrameOverrides);

impl PooledFrameOverrides {
    fn acquire(entity_count: usize) -> Self {
        let mut buf = FRAME_OVERRIDES_POOL.with(|cell| cell.borrow_mut().pop()).unwrap_or_default();
        buf.clear();
        buf.ensure_entities(entity_count);
        Self(buf)
    }
}

impl Drop for PooledFrameOverrides {
    fn drop(&mut self) {
        self.0.clear();
        let taken = std::mem::take(&mut self.0);
        let _ = FRAME_OVERRIDES_POOL.try_with(|cell| {
            if let Ok(mut pool) = cell.try_borrow_mut()
                && pool.len() < 4
            {
                pool.push(taken);
            }
        });
    }
}

/// State shared by prepare, modifier evaluation, rendering, and storage.
pub(super) struct FrameEvaluation<'a> {
    pub(super) time_ms: u64,
    pub(super) scene_dimensions: SceneDimensions,
    pub(super) debug_options: DebugRenderOptions,
    pub(super) collect_items: bool,
    pub(super) suppressed_actors: &'a [String],
    pub(super) paint_omissions: &'a [&'a str],
    pub(super) transient_overrides:
        &'a std::collections::HashMap<String, std::collections::HashMap<String, Value>>,
    pub(super) needs_frame_env: bool,
    pub(super) has_child_orders: bool,
    pub(super) camera_follow_points: Option<crate::timeline::CameraFollowPoints>,
    pub(super) camera_follow_aim: Option<[f64; 2]>,
    pub(super) bg_color: [f32; 4],
    pub(super) runtime_input_key: u64,
    pub(super) scene: crate::scene::Scene,
    pub(super) hit_regions: Vec<crate::timeline::HitRegion<EntityId>>,
    pub(super) program_items: Option<Vec<crate::timeline::scene_program::SceneItem>>,
    pub(super) frame_overrides: PooledFrameOverrides,
    pub(super) frame_env: Option<crate::timeline::env::Environment>,
}

impl Timeline {
    /// Evaluate the timeline at `time_s` and build the renderable scene at
    /// the requested dimensions.
    ///
    /// Uses `SpatialDepthMode::Auto`, which follows `Timeline::set_gpu_spatial`.
    pub fn evaluate(&self, time_s: f64, scene_dimensions: SceneDimensions) -> crate::scene::Scene {
        let mut fb = None;
        self.evaluate_with_debug(time_s, scene_dimensions, DebugRenderOptions::default(), &mut fb)
    }

    /// Evaluate the timeline with optional debug overlays.
    pub fn evaluate_with_debug(
        &self,
        time_s: f64,
        scene_dimensions: SceneDimensions,
        debug_options: DebugRenderOptions,
        filter_backend: &mut Option<&mut dyn crate::timeline::effects::FilterBackend>,
    ) -> crate::scene::Scene {
        if let Some(program) = self.restore_frame_cache(
            time_s,
            scene_dimensions,
            debug_options,
            filter_backend,
            false,
            0,
        ) {
            return program.scene;
        }
        self.evaluate_program_inner(
            time_s,
            scene_dimensions,
            debug_options,
            filter_backend,
            false,
            &[],
            &[],
            &std::collections::HashMap::new(),
            None,
        )
        .scene
    }

    /// Evaluate the timeline with optional debug overlays and transient property overrides.
    pub fn evaluate_with_transient_overrides(
        &self,
        time_s: f64,
        scene_dimensions: SceneDimensions,
        debug_options: DebugRenderOptions,
        filter_backend: &mut Option<&mut dyn crate::timeline::effects::FilterBackend>,
        transient_overrides: &std::collections::HashMap<
            String,
            std::collections::HashMap<String, Value>,
        >,
    ) -> crate::scene::Scene {
        if transient_overrides.is_empty()
            && let Some(program) = self.restore_frame_cache(
                time_s,
                scene_dimensions,
                debug_options,
                filter_backend,
                false,
                0,
            )
        {
            return program.scene;
        }
        self.evaluate_program_inner(
            time_s,
            scene_dimensions,
            debug_options,
            filter_backend,
            false,
            &[],
            &[],
            transient_overrides,
            None,
        )
        .scene
    }

    /// Evaluate the timeline straight into a [`crate::scene::Scene`] for presentation.
    ///
    /// The web hot path moves the encoded scene out instead of cloning it or
    /// writing the time-keyed frame cache. Return it via
    /// [`Self::recycle_presentation_scene`] after rasterizing to reuse its buffer;
    /// ordinary preview/export entry points continue using the frame cache.
    pub fn evaluate_for_presentation(
        &self,
        time_s: f64,
        scene_dimensions: SceneDimensions,
        filter_backend: &mut Option<&mut dyn crate::timeline::effects::FilterBackend>,
    ) -> crate::scene::Scene {
        self.evaluate_for_presentation_internal(time_s, scene_dimensions, filter_backend, None)
    }

    /// Evaluate a presentation frame with a previously validated numeric input
    /// snapshot. Runtime inputs use a read-only environment layer and therefore
    /// remain visible to plots and readouts after `always` writes.
    pub fn evaluate_for_presentation_with_inputs(
        &self,
        time_s: f64,
        scene_dimensions: SceneDimensions,
        filter_backend: &mut Option<&mut dyn crate::timeline::effects::FilterBackend>,
        runtime_inputs: &crate::timeline::RuntimeInputs,
    ) -> Result<crate::scene::Scene, crate::timeline::RuntimeInputError> {
        self.validate_runtime_input_snapshot(runtime_inputs)?;
        Ok(self.evaluate_for_presentation_internal(
            time_s,
            scene_dimensions,
            filter_backend,
            Some(runtime_inputs),
        ))
    }

    /// Evaluate a scene with a previously validated runtime input snapshot.
    pub fn evaluate_with_inputs(
        &self,
        time_s: f64,
        scene_dimensions: SceneDimensions,
        runtime_inputs: &crate::timeline::RuntimeInputs,
    ) -> Result<crate::scene::Scene, crate::timeline::RuntimeInputError> {
        self.validate_runtime_input_snapshot(runtime_inputs)?;
        let mut filter_backend = None;
        Ok(self
            .evaluate_program_inner(
                time_s,
                scene_dimensions,
                DebugRenderOptions::default(),
                &mut filter_backend,
                false,
                &[],
                &[],
                &std::collections::HashMap::new(),
                Some(runtime_inputs),
            )
            .scene)
    }

    fn evaluate_for_presentation_internal(
        &self,
        time_s: f64,
        scene_dimensions: SceneDimensions,
        filter_backend: &mut Option<&mut dyn crate::timeline::effects::FilterBackend>,
        runtime_inputs: Option<&crate::timeline::RuntimeInputs>,
    ) -> crate::scene::Scene {
        let empty_overrides = std::collections::HashMap::new();
        self.prepare_snapshots(time_s, scene_dimensions, runtime_inputs);
        let mut state = self.prepare_frame(
            time_s,
            scene_dimensions,
            DebugRenderOptions::default(),
            filter_backend,
            false,
            &[],
            &[],
            &empty_overrides,
            true,
            runtime_inputs,
        );
        self.run_frame_modifiers(&mut state);
        self.render_frame_roots(&mut state, filter_backend);
        self.store_frame_presentation(state)
    }

    /// Park a presentation scene back for reuse on the next frame.
    ///
    /// Return the scene after rasterizing so [`Self::evaluate_for_presentation`]
    /// can reuse its allocation. Skipping this only costs a new buffer next frame.
    pub fn recycle_presentation_scene(&self, mut scene: crate::scene::Scene) {
        scene.reset();
        *self.eval_caches.scene_buffer.borrow_mut() = Some(scene);
    }

    /// Whether effect-scope actors can reach the supplied filter backend.
    ///
    /// A backend alone (e.g. on every web frame) does not disable caching.
    /// Frames that can use it bypass the whole-frame cache because pending
    /// composites live outside the encoded scene. Static-root caching can
    /// still decide per subtree (`frame_render::render_frame_roots`).
    pub(super) fn backend_can_run(
        &self,
        filter_backend: &Option<&mut dyn crate::timeline::effects::FilterBackend>,
    ) -> bool {
        filter_backend.is_some() && self.needs_filter_backend()
    }

    /// Restore cache-derived frame state when a frame cache entry matches.
    fn restore_frame_cache(
        &self,
        time_s: f64,
        scene_dimensions: SceneDimensions,
        debug_options: DebugRenderOptions,
        filter_backend: &mut Option<&mut dyn crate::timeline::effects::FilterBackend>,
        collect_items: bool,
        runtime_input_key: u64,
    ) -> Option<crate::timeline::scene_program::SceneProgram> {
        if self.eval_caches.force_slow_paths()
            || self.backend_can_run(filter_backend)
            || !allows_frame_cache(debug_options)
        {
            return None;
        }
        let time_ms = sample_tick_millis(time_s);
        let needs_frame_env = self.needs_frame_env();
        let has_child_orders = self.world.has_child_orders();
        let cached = self.eval_caches.frame_cache.borrow();
        let cached = cached.as_ref()?;
        let needs_sub_ms = self.asset_cache.has_video_assets() || self.has_evolve_tracks;
        if cached.time_ms != time_ms
            || (needs_sub_ms && cached.time_s != time_s)
            || cached.runtime_input_key != runtime_input_key
            || cached.dimensions != scene_dimensions
            || cached.spatial_depth != debug_options.spatial_depth
            || cached.transparent_background != self.transparent_background()
            || cached.has_modifiers != needs_frame_env
            || cached.has_child_orders != has_child_orders
            || cached.collect_items != collect_items
        {
            return None;
        }
        // Scene-only cache entries restore flat slot/rect pairs without label
        // lookups; observable entries recover slots from the program bounds map.
        {
            let mut table = self.eval_caches.precise_bounds.borrow_mut();
            table.clear_frame();
            if collect_items {
                drop(table);
                self.ensure_bounds_registry();
                let pairs: Vec<(u32, kurbo::Rect)> = {
                    cached
                        .program
                        .precise_bounds
                        .iter()
                        .filter_map(|(label, rect)| {
                            let id = self.world.get_id(label)?;
                            Some((id.0, *rect))
                        })
                        .collect()
                };
                let mut table = self.eval_caches.precise_bounds.borrow_mut();
                for (slot, rect) in pairs {
                    table.write(slot, rect);
                }
            } else {
                for &(slot, rect) in &cached.precise_bounds {
                    table.write(slot, rect);
                }
            }
        }
        *self.eval_caches.runtime_diagnostics.borrow_mut() = cached.program.diagnostics.clone();
        self.eval_caches.hit_regions.borrow_mut().clear();
        // Scene-only hits clone the scene, not tooling data already restored to the caches.
        if collect_items {
            Some((*cached.program).clone())
        } else {
            Some(crate::timeline::scene_program::SceneProgram {
                camera_follow_aim: cached.program.camera_follow_aim,
                camera_follow_points: None,
                dimensions: cached.dimensions,
                background: cached.program.background,
                scene: cached.program.scene.clone(),
                items: Vec::new(),
                suppressed_items: Vec::new(),
                precise_bounds: std::collections::HashMap::new(),
                diagnostics: Vec::new(),
            })
        }
    }

    /// Evaluate the timeline into an observable [`crate::timeline::scene_program::SceneProgram`].
    ///
    /// The program carries the authoritative encoded scene plus the structured
    /// frame data used by tooling/tests. Filter and mask paths remain encoded
    /// directly into the authoritative scene; ordinary primitive actors are also
    /// collected as [`SceneItem`](crate::timeline::scene_program::SceneItem)s.
    pub fn evaluate_program_with_debug(
        &self,
        time_s: f64,
        scene_dimensions: SceneDimensions,
        debug_options: DebugRenderOptions,
        filter_backend: &mut Option<&mut dyn crate::timeline::effects::FilterBackend>,
    ) -> crate::timeline::scene_program::SceneProgram {
        self.evaluate_program_inner(
            time_s,
            scene_dimensions,
            debug_options,
            filter_backend,
            true,
            &[],
            &[],
            &std::collections::HashMap::new(),
            None,
        )
    }

    /// Evaluate an observable scene program with a validated runtime input
    /// snapshot. This is useful to tooling that needs both rendered output and
    /// frame items while testing a particular input state.
    pub fn evaluate_program_with_inputs(
        &self,
        time_s: f64,
        scene_dimensions: SceneDimensions,
        debug_options: DebugRenderOptions,
        filter_backend: &mut Option<&mut dyn crate::timeline::effects::FilterBackend>,
        runtime_inputs: &crate::timeline::RuntimeInputs,
    ) -> Result<crate::timeline::scene_program::SceneProgram, crate::timeline::RuntimeInputError>
    {
        self.validate_runtime_input_snapshot(runtime_inputs)?;
        Ok(self.evaluate_program_inner(
            time_s,
            scene_dimensions,
            debug_options,
            filter_backend,
            true,
            &[],
            &[],
            &std::collections::HashMap::new(),
            Some(runtime_inputs),
        ))
    }

    /// Evaluates scene program while suppressing specified actor labels (e.g. for FLIP
    /// transitions).
    pub fn evaluate_program_with_suppressed(
        &self,
        time_s: f64,
        scene_dimensions: SceneDimensions,
        debug_options: DebugRenderOptions,
        filter_backend: &mut Option<&mut dyn crate::timeline::effects::FilterBackend>,
        suppressed_actors: &[String],
    ) -> crate::timeline::scene_program::SceneProgram {
        self.evaluate_program_inner(
            time_s,
            scene_dimensions,
            debug_options,
            filter_backend,
            true,
            suppressed_actors,
            &[],
            &std::collections::HashMap::new(),
            None,
        )
    }

    /// Evaluates scene program with transient property overrides (e.g. interactive inspector sliders).
    pub fn evaluate_program_with_transient_overrides(
        &self,
        time_s: f64,
        scene_dimensions: SceneDimensions,
        debug_options: DebugRenderOptions,
        filter_backend: &mut Option<&mut dyn crate::timeline::effects::FilterBackend>,
        transient_overrides: &std::collections::HashMap<
            String,
            std::collections::HashMap<String, Value>,
        >,
    ) -> crate::timeline::scene_program::SceneProgram {
        self.evaluate_program_inner(
            time_s,
            scene_dimensions,
            debug_options,
            filter_backend,
            true,
            &[],
            &[],
            transient_overrides,
            None,
        )
    }

    /// Evaluate an audit variant that omits only the named primitive draws.
    /// Layout and modifier values are evaluated normally. The existing
    /// transition suppression inputs, if any, stay identical to the base frame.
    #[doc(hidden)]
    pub fn evaluate_program_with_paint_omissions(
        &self,
        time_s: f64,
        dimensions: SceneDimensions,
        debug_options: DebugRenderOptions,
        filter_backend: &mut Option<&mut dyn crate::timeline::effects::FilterBackend>,
        suppressed_actors: &[String],
        paint_omissions: &[&str],
    ) -> crate::timeline::scene_program::SceneProgram {
        self.evaluate_program_inner(
            time_s,
            dimensions,
            debug_options,
            filter_backend,
            true,
            suppressed_actors,
            paint_omissions,
            &std::collections::HashMap::new(),
            None,
        )
    }

    fn evaluate_program_inner(
        &self,
        time_s: f64,
        scene_dimensions: SceneDimensions,
        debug_options: DebugRenderOptions,
        filter_backend: &mut Option<&mut dyn crate::timeline::effects::FilterBackend>,
        collect_items: bool,
        suppressed_actors: &[String],
        paint_omissions: &[&str],
        transient_overrides: &std::collections::HashMap<
            String,
            std::collections::HashMap<String, Value>,
        >,
        runtime_inputs: Option<&crate::timeline::RuntimeInputs>,
    ) -> crate::timeline::scene_program::SceneProgram {
        let runtime_input_key = runtime_inputs.map_or(0, crate::timeline::RuntimeInputs::cache_key);
        if suppressed_actors.is_empty()
            && paint_omissions.is_empty()
            && transient_overrides.is_empty()
            && let Some(program) = self.restore_frame_cache(
                time_s,
                scene_dimensions,
                debug_options,
                filter_backend,
                collect_items,
                runtime_input_key,
            )
        {
            return program;
        }
        self.prepare_snapshots(time_s, scene_dimensions, runtime_inputs);
        let mut state = self.prepare_frame(
            time_s,
            scene_dimensions,
            debug_options,
            filter_backend,
            collect_items,
            suppressed_actors,
            paint_omissions,
            transient_overrides,
            false,
            runtime_inputs,
        );
        self.run_frame_modifiers(&mut state);
        self.render_frame_roots(&mut state, filter_backend);
        self.store_frame(state, filter_backend)
    }

    /// Prepare the frame: reuse the encoded-scene buffers, reset per-frame
    /// state, stamp bounds slots, resolve solo/hit-region scratch, and build
    /// the frame env.
    pub(super) fn prepare_frame<'a>(
        &self,
        time_s: f64,
        scene_dimensions: SceneDimensions,
        debug_options: DebugRenderOptions,
        filter_backend: &mut Option<&mut dyn crate::timeline::effects::FilterBackend>,
        collect_items: bool,
        suppressed_actors: &'a [String],
        paint_omissions: &'a [&'a str],
        transient_overrides: &'a std::collections::HashMap<
            String,
            std::collections::HashMap<String, Value>,
        >,
        presentation: bool,
        runtime_inputs: Option<&crate::timeline::RuntimeInputs>,
    ) -> FrameEvaluation<'a> {
        let time_ms = sample_tick_millis(time_s);
        let runtime_input_key = runtime_inputs.map_or(0, crate::timeline::RuntimeInputs::cache_key);
        let needs_frame_env = self.needs_frame_env();
        let has_child_orders = self.world.has_child_orders();

        self.eval_caches.frame_time_s.set(time_s);

        self.clear_runtime_diagnostics();

        // On an ordinary cache miss, recycle the stale entry’s scene without cloning.
        // Alternate draws, such as presentation, filters, or paint-only audit variants,
        // recycle via `scene_buffer` so they do not consume another path’s cache entry.
        let bypass_frame_cache = self.eval_caches.force_slow_paths()
            || presentation
            || self.backend_can_run(filter_backend)
            || !allows_frame_cache(debug_options)
            || !suppressed_actors.is_empty()
            || !paint_omissions.is_empty()
            || !transient_overrides.is_empty();
        let mut scene = if bypass_frame_cache {
            self.eval_caches.scene_buffer.borrow_mut().take().unwrap_or_default()
        } else {
            self.eval_caches
                .frame_cache
                .borrow_mut()
                .take()
                .map(|entry| {
                    let mut bounds_buf = entry.precise_bounds;
                    bounds_buf.clear();
                    *self.eval_caches.precise_bounds_buffer.borrow_mut() = bounds_buf;
                    std::sync::Arc::try_unwrap(entry.program)
                        .map(|program| program.scene)
                        .unwrap_or_else(|_| {
                            self.eval_caches.scene_buffer.borrow_mut().take().unwrap_or_default()
                        })
                })
                .unwrap_or_else(|| {
                    self.eval_caches.scene_buffer.borrow_mut().take().unwrap_or_default()
                })
        };
        scene.reset();
        // Clear only slots written last frame; rebuild the slot registry after invalidation.
        self.eval_caches.precise_bounds.borrow_mut().clear_frame();
        self.ensure_bounds_registry();
        let bg_color = if self.transparent_background() {
            [0.0, 0.0, 0.0, 0.0]
        } else {
            self.background_color.evaluate_copy(time_ms)
        };
        // Share the sampled backdrop with per-node legend contrast evaluation.
        self.eval_caches.background_color.set(bg_color);
        let solo_state = self.resolve_solo_state(time_ms);
        self.eval_caches.solo_active.set(solo_state.is_active());
        self.eval_caches.solo.replace(solo_state);

        let mut hit_regions: Vec<crate::timeline::HitRegion<EntityId>> =
            if debug_options.compute_hit_regions {
                self.eval_caches.hit_regions.take()
            } else {
                Vec::new()
            };
        hit_regions.clear();

        let mut frame_overrides = PooledFrameOverrides::acquire(self.world.tracks.len());
        for label in suppressed_actors {
            frame_overrides
                .0
                .set_by_world_label(&self.world, label, "opacity", Value::Num(0.0));
        }
        for (label, props) in transient_overrides {
            for (prop, val) in props {
                frame_overrides.0.set_by_world_label(&self.world, label, prop, val.clone());
            }
        }

        // Static scenes avoid building an environment unless modifiers or procedural plots need it.
        let frame_env = if needs_frame_env {
            Some(self.build_frame_env_with_overrides_ref(
                time_ms,
                scene_dimensions,
                crate::timeline::modifiers::FrameOverridesRef::from(&frame_overrides.0),
                runtime_inputs,
            ))
        } else {
            None
        };

        FrameEvaluation {
            time_ms,
            scene_dimensions,
            debug_options,
            collect_items,
            suppressed_actors,
            paint_omissions,
            transient_overrides,
            needs_frame_env,
            has_child_orders,
            bg_color,
            runtime_input_key,
            scene,
            hit_regions,
            program_items: None,
            camera_follow_aim: None,
            camera_follow_points: None,
            frame_overrides,
            frame_env,
        }
    }

    /// Execute compiled modifier VM programs, re-apply transient overrides, and
    /// record modifier errors as runtime diagnostics.
    pub(super) fn run_frame_modifiers(&self, state: &mut FrameEvaluation<'_>) {
        let mut modifier_errors: Vec<EvalError> = Vec::new();
        if !self.modifier_programs.is_empty() {
            if let Some(env) = state.frame_env.as_mut() {
                for program in &self.modifier_programs {
                    if let Err(e) = self.apply_modifier_program(
                        program,
                        state.time_ms,
                        state.scene_dimensions,
                        env,
                        &mut state.frame_overrides.0,
                    ) {
                        modifier_errors.push(e);
                    }
                }
            }
        } else if !self.modifiers.is_empty() {
            tracing::warn!(
                "No compiled modifier program is available for {} modifier statement(s); skipping modifier execution",
                self.modifiers.len()
            );
        }

        // Layer 6.5: apply active/blending `pose` overrides on top of `always` modifiers.
        if !self.pose_defs.is_empty()
            && let Some(env) = state.frame_env.as_ref()
        {
            self.apply_pose_overrides(env, &mut state.frame_overrides.0);
        }

        // Re-apply suppressed/transient overrides so user interaction wins over modifier execution.
        for label in state.suppressed_actors {
            state.frame_overrides.0.set_by_world_label(
                &self.world,
                label,
                "opacity",
                Value::Num(0.0),
            );
        }
        for (label, props) in state.transient_overrides {
            for (prop, val) in props {
                state
                    .frame_overrides
                    .0
                    .set_by_world_label(&self.world, label, prop, val.clone());
            }
        }

        for err in &modifier_errors {
            tracing::warn!("Modifier evaluation error at t={}ms: {err}", state.time_ms);
            let mut diagnostic = crate::diagnostics::Diagnostic::error(
                crate::diagnostics::DiagnosticCode::ModifierRuntimeError,
                crate::diagnostics::DiagnosticPhase::Render,
                format!("Modifier evaluation error at t={}ms: {err}", state.time_ms),
            );
            if let EvalError::ModifierAssignment { subject, .. } = err {
                diagnostic = diagnostic.with_subject(subject.clone());
            }
            self.eval_caches.runtime_diagnostics.borrow_mut().push(diagnostic);
        }
    }

    /// Build the observable program, stash bounds, and publish the frame cache
    /// or scene buffer.
    fn store_frame(
        &self,
        mut state: FrameEvaluation<'_>,
        filter_backend: &Option<&mut dyn crate::timeline::effects::FilterBackend>,
    ) -> crate::timeline::scene_program::SceneProgram {
        if state.debug_options.compute_hit_regions {
            *self.eval_caches.hit_regions.borrow_mut() = std::mem::take(&mut state.hit_regions);
        } else {
            self.eval_caches.hit_regions.borrow_mut().clear();
        }

        let can_cache = !self.backend_can_run(filter_backend)
            && allows_frame_cache(state.debug_options)
            && state.suppressed_actors.is_empty()
            && state.paint_omissions.is_empty()
            && state.transient_overrides.is_empty();

        // Only observable programs materialize label-keyed bounds for tooling/tests.
        // Scene-only cache entries keep flat slot/rect pairs (reusing the pooled
        // buffer); bypassed frames skip collecting cache pairs altogether.
        let (program_bounds, cached_bounds) = if state.collect_items {
            let table = self.eval_caches.precise_bounds.borrow();
            let mut b = std::collections::HashMap::with_capacity(table.written.len());
            for &slot in &table.written {
                if let Some(rect) = table.slots[slot as usize]
                    && let Some(label) = self.world.tracks.get_label(EntityId(slot))
                {
                    b.insert(label.to_string(), rect);
                }
            }
            (b, Vec::new())
        } else if can_cache {
            let mut buf = self.eval_caches.precise_bounds_buffer.take();
            self.eval_caches.precise_bounds.borrow().fill_pairs_from(0, &mut buf);
            (std::collections::HashMap::new(), buf)
        } else {
            (std::collections::HashMap::new(), Vec::new())
        };
        let program = crate::timeline::scene_program::SceneProgram {
            dimensions: state.scene_dimensions,
            background: state.bg_color,
            scene: state.scene,
            camera_follow_aim: state.camera_follow_aim,
            camera_follow_points: state.camera_follow_points,
            items: state.program_items.take().unwrap_or_default(),
            suppressed_items: Vec::new(),
            precise_bounds: program_bounds,
            diagnostics: {
                let diags = self.eval_caches.runtime_diagnostics.borrow();
                if diags.is_empty() {
                    Vec::new()
                } else {
                    diags.clone()
                }
            },
        };
        if can_cache {
            *self.eval_caches.frame_cache.borrow_mut() = Some(crate::timeline::FrameCacheEntry {
                time_ms: state.time_ms,
                time_s: self.eval_caches.frame_time_s.get(),
                runtime_input_key: state.runtime_input_key,
                dimensions: state.scene_dimensions,
                spatial_depth: state.debug_options.spatial_depth,
                has_modifiers: state.needs_frame_env,
                has_child_orders: state.has_child_orders,
                program: std::sync::Arc::new(program.clone()),
                precise_bounds: cached_bounds,
                collect_items: state.collect_items,
                transparent_background: self.transparent_background(),
            });
        } else {
            // Bypass draws keep the ordinary frame cache intact and recycle separately.
            *self.eval_caches.scene_buffer.borrow_mut() = Some(program.scene.clone());
        }

        // Return pooled environments with their override keys/capacity intact.
        // Plot-local clones and on-demand environments do not use this pool.
        if let Some(env) = state.frame_env {
            *self.env_pool.borrow_mut() = Some(env);
        }

        program
    }

    /// Clone-free publish step for [`Self::evaluate_for_presentation`].
    ///
    /// Recycle scratch state, but move the scene out without publishing a
    /// frame-cache copy. The caller returns the buffer after rasterizing.
    fn store_frame_presentation(&self, mut state: FrameEvaluation<'_>) -> crate::scene::Scene {
        self.eval_caches.hit_regions.borrow_mut().clear();
        if let Some(env) = state.frame_env.take() {
            *self.env_pool.borrow_mut() = Some(env);
        }
        state.scene
    }
}

fn allows_frame_cache(options: DebugRenderOptions) -> bool {
    DebugRenderOptions {
        spatial_depth: crate::timeline::SpatialDepthMode::Auto,
        ..options
    } == DebugRenderOptions::default()
}
