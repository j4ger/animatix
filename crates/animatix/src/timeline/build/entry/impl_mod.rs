//! The lowering pass itself: one orchestration function over the named stages.
//!
//! Stage order is load-bearing: seed the environment, walk statements, lower
//! the `always` bodies, validate, then finalize derived state.

use super::*;

impl Timeline {
    /// Internal build implementation shared by all public build entry points.
    pub(super) fn build_impl(
        ast: &[Stmt],
        namespaces: &std::collections::HashMap<String, crate::module::Namespace>,
        options: BuildOptions<'_>,
    ) -> BuildReport<Self> {
        let _rebuild_stage = crate::perf::ScopedStage::new(crate::perf::stage::REBUILD);
        // Clear expression evaluation and text anchor-shift caches at the start of each build.
        crate::timeline::utils::clear_eval_cache();
        crate::primitives::clear_anchor_shift_cache();

        let font_context = options
            .font_context
            .clone()
            .unwrap_or_else(|| std::sync::Arc::new(crate::renderer::text::FontContext::new()));
        let mut timeline = Self::new_with_font_context(font_context);
        let mut diagnostics = Vec::new();

        // 1. Seed the build environment and lower speech-anchored keyframe times.
        let seeded = super::seed::seed_environment(
            &mut timeline,
            ast,
            namespaces,
            &options,
            &mut diagnostics,
        );

        // 2. Validate format templates before evaluation silently mishandles
        //    an unsupported placeholder.
        super::format_specs::validate_format_specs(&seeded.ast, &mut diagnostics);

        // Runtime inputs may affect frame-time expressions, but compilation
        // fixes the actor tree, build-time branches, loops and static config.
        super::validate::validate_runtime_input_uses(&seeded.ast, &mut timeline, &mut diagnostics);

        // 3. Lower declarations, keyframes and actions into tracks. Transcript
        //    data is attached by the actual transcript-capable actor build.
        super::walk::walk_statements(&mut timeline, &seeded.ast, &mut diagnostics);

        // Resolve component public-property aliases and direct `value_prop` /
        // `pub default` assignments before baking handoffs and `evolve` blocks.
        super::modifier_rewrite::rewrite_modifiers(&mut timeline, &mut diagnostics);
        crate::timeline::actions::handoff::bake(&mut timeline, &mut diagnostics);

        // Bake deferred `evolve` simulation blocks once authored duration and
        // tracks are complete, then refresh frame-written vars unconditionally.
        if !timeline.deferred_build.pending_evolve_blocks.is_empty() {
            let pending = std::mem::take(&mut timeline.deferred_build.pending_evolve_blocks);
            let config =
                crate::timeline::evolve::EvolveBakeConfig::for_quality(timeline.build_quality);
            crate::timeline::evolve::bake_evolve_blocks(
                &pending,
                &mut timeline,
                &config,
                options.evolve_bake_cache.as_deref(),
                &mut diagnostics,
            );
        }
        super::walk::refresh_baked_signals(&mut timeline);
        super::walk::refresh_frame_written_vars(&mut timeline);
        timeline.invalidate_frame_cache();

        // Actor labels and values declared after the prelude can collide with
        // configured numeric inputs only now that declaration lowering and
        // `evolve` baking have produced the complete environment and tracks.
        super::validate::validate_runtime_input_values(&mut timeline, &mut diagnostics);
        super::validate::validate_work_inputs(&mut timeline, &mut diagnostics);

        // 4. Lower `always` bodies to IR and validate their property references.
        super::walk::lower_modifiers(&mut timeline, options.modifier_caches, &mut diagnostics);

        // 5. Post-walk validation: reveals, duration/loop seam, registrations.
        super::validate::validate_reveals(&timeline, &mut diagnostics);
        // Bake statistics before checking the seam and freezing `env_base`.
        if timeline.stats_used {
            crate::timeline::scene_stats::bake_scene_stats(&mut timeline);
        }
        super::validate::validate_actors(&mut timeline, &mut diagnostics);
        timeline.validate_math(&mut diagnostics);

        // 6. Freeze the environment and derive legend/idle/audio state.
        super::finalize::finalize_assets_legend(&mut timeline, &mut diagnostics);

        // Construction uses the same cache-invalidating mutation paths as
        // edits, but a newly built document starts its edit history at zero.
        timeline.eval_caches.content_epoch.set(0);
        if let Some(context) = &timeline.env.function_context {
            for diagnostic in &mut diagnostics {
                if diagnostic.location.path.is_none()
                    && let Some(file) = diagnostic.location.source_file
                {
                    diagnostic.location.path = context.source_files.get(&file).cloned();
                }
            }
        }
        BuildReport::new(timeline, diagnostics)
    }
}
