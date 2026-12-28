//! Shape styling: style sampling, shadow, dash, gradient, and progress trimming.

use crate::primitives::commands::RenderCommand;
use crate::primitives::{EvaluateCtx, RenderCtx};
use crate::timeline::animation_track::StyleTracks;
use crate::timeline::modifiers::{NodeOverrides, hot_property_ids};
use crate::timeline::{
    ActorCaps, DEFAULT_WHITE, EntityId, TrackAccessor, Value, VectorShapeState, VectorShapeStyle,
    VelloPath, World,
};

/// Helper to read a color override from an `always` block's assignment table.
pub(crate) fn override_color(overrides: NodeOverrides<'_>, key: &str) -> Option<[f32; 4]> {
    match overrides.get(key) {
        Some(Value::Color(c) | Value::Vec4(c)) => {
            Some([c[0] as f32, c[1] as f32, c[2] as f32, c[3] as f32])
        },
        Some(other) => {
            tracing::debug!("`{key}` override is not a color: {other:?}; keeping keyframed value");
            None
        },
        None => None,
    }
}

fn override_color_by_id(
    overrides: NodeOverrides<'_>,
    id: Option<animatix_core::property::PropertyId>,
    key: &str,
) -> Option<[f32; 4]> {
    match overrides.get_by_id(id, key) {
        Some(Value::Color(c) | Value::Vec4(c)) => {
            Some([c[0] as f32, c[1] as f32, c[2] as f32, c[3] as f32])
        },
        Some(other) => {
            tracing::debug!("`{key}` override is not a color: {other:?}; keeping keyframed value");
            None
        },
        None => None,
    }
}

/// Sample the stroke reveal progress shared by shapes and plots, giving a
/// per-frame `always` override precedence over the keyframed track.
pub(crate) fn sample_stroke_progress(
    style: &StyleTracks,
    time_ms: u64,
    overrides: Option<NodeOverrides<'_>>,
) -> f64 {
    let tracked = f64::from(style.stroke_progress.get(time_ms, 1.0));
    let id = hot_property_ids().stroke_progress;
    let sampled = match overrides.and_then(|values| values.get_by_id(id, "stroke_progress")) {
        Some(Value::Num(value)) if value.is_finite() => *value,
        Some(Value::Num(_)) => {
            tracing::debug!("`stroke_progress` override is not finite; keeping keyframed value");
            tracked
        },
        Some(other) => {
            tracing::debug!(
                "`stroke_progress` override is not numeric: {other:?}; keeping keyframed value"
            );
            tracked
        },
        None => tracked,
    };

    if sampled.is_finite() {
        sampled.clamp(0.0, 1.0)
    } else {
        1.0
    }
}

/// Sample the effective bidirectional stroke range `[start, end]` by composing
/// `stroke_start` (default `0.0`), `stroke_end` (default `1.0`), and
/// `stroke_progress` (default `1.0`): `[start, end.min(progress)]`.
pub(crate) fn sample_stroke_range(ctx: &EvaluateCtx) -> (f64, f64) {
    use crate::timeline::ActorField;
    use crate::timeline::property_engine::PropertyValue;

    let progress = sample_stroke_progress(ctx.style, ctx.time_ms, ctx.overrides);
    if ctx.overrides.is_none() && ctx.property_plan.is_empty() {
        return (0.0, progress);
    }
    let ids = hot_property_ids();
    let sample_tagged = |name: &'static str,
                         id: Option<animatix_core::property::PropertyId>,
                         default: f64|
     -> f64 {
        if let Some(Value::Num(v)) = ctx.overrides.and_then(|ov| ov.get_by_id(id, name))
            && v.is_finite()
        {
            return v.clamp(0.0, 1.0);
        }
        match ctx.read_property_value(ActorField::Tagged(name), ctx.time_ms) {
            Some(PropertyValue::F32(v)) if v.is_finite() => f64::from(v).clamp(0.0, 1.0),
            _ => default,
        }
    };
    let start = sample_tagged("stroke_start", ids.stroke_start, 0.0);
    let end = sample_tagged("stroke_end", ids.stroke_end, 1.0).min(progress);
    (start, end)
}

/// Sample shape style (color, stroke_width, stroke_color, fill_opacity) from a style
/// tier at the given time, applying property overrides when present.
pub fn sample_shape_style(
    style: &StyleTracks,
    caps: ActorCaps,
    time_ms: u64,
    overrides: Option<NodeOverrides<'_>>,
) -> VectorShapeStyle {
    let mut color = style.color.get(time_ms, DEFAULT_WHITE);
    let mut stroke_width = style.stroke_width.get(time_ms, caps.default_stroke_width());
    let mut stroke_color = style.stroke_color.get(time_ms, DEFAULT_WHITE);
    let mut fill_opacity = style.fill_opacity.get(time_ms, 1.0);
    let (mut line_cap, mut line_join) = match style.extras() {
        Some(extras) => (extras.line_cap.get(time_ms, 0), extras.line_join.get(time_ms, 0)),
        None => (0, 0),
    };

    let hot = hot_property_ids();
    if let Some(node_overrides) = overrides
        && node_overrides.has_any_mask(hot.shape_style_mask)
    {
        if let Some(c) = override_color_by_id(node_overrides, hot.color, "color") {
            color = c;
        }
        if let Some(c) = override_color_by_id(node_overrides, hot.stroke, "stroke") {
            stroke_color = c;
        }
        if let Some(Value::Num(width)) =
            node_overrides.get_by_id(hot.stroke_width, "stroke_width").or_else(|| {
                caps.stroke_primary
                    .then(|| node_overrides.get_by_id(hot.width, "width"))
                    .flatten()
            })
        {
            stroke_width = *width as f32;
        }
        if let Some(Value::Num(opacity)) =
            node_overrides.get_by_id(hot.fill_opacity, "fill_opacity")
        {
            fill_opacity = *opacity as f32;
        }
        match node_overrides.get_by_id(hot.line_cap, "line_cap") {
            Some(Value::Str(s)) => {
                if let Some(cap) = animatix_core::property::parse_line_cap(s) {
                    line_cap = cap;
                }
            },
            Some(Value::Num(cap)) => {
                line_cap = *cap as u32;
            },
            _ => {},
        }
        match node_overrides.get_by_id(hot.line_join, "line_join") {
            Some(Value::Str(s)) => {
                if let Some(join) = animatix_core::property::parse_line_join(s) {
                    line_join = join;
                }
            },
            Some(Value::Num(join)) => {
                line_join = *join as u32;
            },
            _ => {},
        }
    }

    let fill_opacity = if fill_opacity.is_finite() {
        fill_opacity.clamp(0.0, 1.0)
    } else {
        1.0
    };

    VectorShapeStyle {
        color,
        stroke_width,
        stroke_color,
        fill_opacity,
        line_cap,
        line_join,
    }
}

/// Compute exact local bounds analytically for parametric shapes without
/// iterating over Bézier path segments.
pub(crate) fn analytic_shape_bounds(state: &VectorShapeState) -> Option<kurbo::Rect> {
    match state {
        VectorShapeState::Rect(rect) => Some(kurbo::Rect::new(
            -(rect.size[0] as f64),
            -(rect.size[1] as f64),
            rect.size[0] as f64,
            rect.size[1] as f64,
        )),
        VectorShapeState::Ellipse(ellipse) if ellipse.rotation == 0.0 => Some(kurbo::Rect::new(
            -(ellipse.size[0] as f64),
            -(ellipse.size[1] as f64),
            ellipse.size[0] as f64,
            ellipse.size[1] as f64,
        )),
        _ => None,
    }
}

/// Update paint fields in place on a recycled single-path shape command when
/// geometry (`epoch`, `state`) matched but style changed, avoiding all
/// allocations and path/bounds recomputation.
fn repaint_shape_commands(
    commands: &mut [RenderCommand],
    type_name: &str,
    style: &VectorShapeStyle,
) -> bool {
    let [RenderCommand::Paths { paths }] = commands else {
        return false;
    };
    let [vp] = paths.as_mut_slice() else {
        return false;
    };
    vp.line_cap = style.line_cap;
    vp.line_join = style.line_join;
    use animatix_core::caps::ShapeKind;
    match ShapeKind::from_type_name(type_name) {
        Some(ShapeKind::Rect | ShapeKind::Ellipse | ShapeKind::Polygon | ShapeKind::Path) => {
            vp.fill = if style.fill_opacity > 0.0 {
                Some(peniko::Color::from_rgba8(
                    (style.color[0] * 255.0) as u8,
                    (style.color[1] * 255.0) as u8,
                    (style.color[2] * 255.0) as u8,
                    (style.color[3] * 255.0 * style.fill_opacity) as u8,
                ))
            } else {
                None
            };
            vp.stroke =
                crate::timeline::shapes::shape_stroke(style.stroke_color, style.stroke_width);
            true
        },
        Some(ShapeKind::Line) => {
            vp.fill = None;
            vp.stroke =
                crate::timeline::shapes::shape_stroke(style.stroke_color, style.stroke_width)
                    .or_else(|| {
                        Some((
                            peniko::Color::from_rgba8(
                                (style.color[0] * 255.0) as u8,
                                (style.color[1] * 255.0) as u8,
                                (style.color[2] * 255.0) as u8,
                                (style.color[3] * 255.0) as u8,
                            ),
                            1.0,
                        ))
                    });
            true
        },
        Some(ShapeKind::Arrow) => {
            let stroke_color = peniko::Color::from_rgba8(
                (style.stroke_color[0] * 255.0) as u8,
                (style.stroke_color[1] * 255.0) as u8,
                (style.stroke_color[2] * 255.0) as u8,
                (style.stroke_color[3] * 255.0) as u8,
            );
            vp.fill = Some(stroke_color);
            vp.stroke =
                crate::timeline::shapes::shape_stroke(style.stroke_color, style.stroke_width)
                    .or(Some((stroke_color, 1.0)));
            true
        },
        None => false,
    }
}

/// True when a parametric shape has no morph, stroke progress trim, dash,
/// gradient, or drop shadow and can emit directly into `Scene`.
pub(crate) fn can_use_direct_shape_fast_path(ctx: &EvaluateCtx) -> bool {
    if !ctx.vector_paths.is_empty()
        && ctx.shape.is_some_and(|shape| {
            shape.cross_type_morph_at(ctx.time_ms) || shape.fade_morph_at(ctx.style, ctx.time_ms)
        })
    {
        return false;
    }
    let style_tracks = ctx.style;
    if style_tracks
        .extras()
        .is_some_and(|e| e.fill_gradient.is_some() || e.stroke_gradient.is_some())
    {
        return false;
    }
    let (stroke_start, stroke_end) = sample_stroke_range(ctx);
    if stroke_start > 0.0 || stroke_end < 1.0 {
        return false;
    }
    if sample_dash(ctx).is_some() {
        return false;
    }
    if sample_shape_shadow(ctx).is_some() {
        return false;
    }
    if sample_stylize_spec(ctx).is_some() {
        return false;
    }
    true
}

/// Memoized single-command output for the six vector-shape primitives.
#[derive(Default, Clone, Debug)]
pub(crate) struct ShapeCommandMemo {
    epoch: u64,
    stylize_key: u64,
    style: Option<VectorShapeStyle>,
    state: Option<VectorShapeState>,
    commands: Option<Vec<RenderCommand>>,
    cached_bounds: Option<Option<kurbo::Rect>>,
}

impl ShapeCommandMemo {
    /// True when the memo holds commands built from `(epoch, state, stylize_key)`.
    fn matches_geometry(&self, epoch: u64, state: &VectorShapeState, stylize_key: u64) -> bool {
        self.epoch == epoch && self.stylize_key == stylize_key && self.state.as_ref() == Some(state)
    }

    /// Record the memo key and bounds while the command `Vec` is checked out by
    /// the caller; [`World::recycle_shape_commands`] returns the `Vec` after draw
    /// without cloning on build.
    fn store_checked_out(
        &mut self,
        epoch: u64,
        stylize_key: u64,
        style: VectorShapeStyle,
        state: &VectorShapeState,
        bounds: Option<kurbo::Rect>,
    ) {
        self.epoch = epoch;
        self.stylize_key = stylize_key;
        self.style = Some(style);
        self.state = Some(state.clone());
        self.commands = None;
        self.cached_bounds = Some(bounds);
    }

    fn clear(&mut self) {
        self.stylize_key = 0;
        self.style = None;
        self.state = None;
        self.commands = None;
        self.cached_bounds = None;
    }
}

impl World {
    /// Look up or store geometry-only memo bounds for the direct-to-`Scene` fast path.
    pub(crate) fn memoize_direct_shape_bounds(
        &self,
        id: EntityId,
        epoch: u64,
        state: &VectorShapeState,
        compute_bounds: impl FnOnce() -> kurbo::Rect,
    ) -> kurbo::Rect {
        let mut slot = self.shape_memos.get(id).lock();
        let memo = slot.get_or_insert_with(|| Box::new(ShapeCommandMemo::default()));
        if memo.matches_geometry(epoch, state, 0)
            && let Some(Some(bounds)) = memo.cached_bounds
        {
            return bounds;
        }
        let bounds = compute_bounds();
        memo.epoch = epoch;
        memo.stylize_key = 0;
        memo.style = None;
        memo.state = Some(state.clone());
        memo.commands = None;
        memo.cached_bounds = Some(Some(bounds));
        bounds
    }

    /// Take the memoized command `Vec` out of the slot for reuse by the
    /// caller (see [`ShapeCommandMemo`]). When geometry `(epoch, state)` matches
    /// but paint (`style`) changed, repaints the recycled command in place
    /// without allocating or recomputing bounds.
    pub(crate) fn take_shape_commands(
        &self,
        id: EntityId,
        epoch: u64,
        stylize_key: u64,
        style: &VectorShapeStyle,
        state: &VectorShapeState,
        type_name: &str,
    ) -> Option<(Vec<RenderCommand>, Option<kurbo::Rect>)> {
        let mut slot = self.shape_memos.get(id).lock();
        let memo = slot.as_deref_mut()?;
        if memo.matches_geometry(epoch, state, stylize_key)
            && let Some(mut commands) = memo.commands.take()
        {
            if memo.style.as_ref() == Some(style) {
                return Some((commands, memo.cached_bounds.unwrap_or(None)));
            }
            // Only repaint unstylized single-path shapes in place; stylized multi-pass
            // or ribbon outputs rebuild cleanly on paint changes.
            if stylize_key == 0 && repaint_shape_commands(&mut commands, type_name, style) {
                memo.style = Some(*style);
                return Some((commands, memo.cached_bounds.unwrap_or(None)));
            }
            // Could not repaint in place; drop and rebuild below.
        }
        if memo.epoch != epoch {
            // Stale epoch: drop the payload AND the key, so a recycle of a
            // post-bump build can never later match against the pre-bump key.
            memo.epoch = epoch;
            memo.clear();
        }
        None
    }

    /// Build the fresh command `Vec` for this shape actor via a direct render function pointer.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn build_shape_commands(
        &self,
        id: EntityId,
        epoch: u64,
        style: VectorShapeStyle,
        state: &VectorShapeState,
        render_fn: fn(&RenderCtx) -> Option<Vec<VelloPath>>,
        type_name: &str,
        time_ms: u64,
        shape: &crate::timeline::animation_track::ShapeTracks,
        stylize: Option<(super::stylize::StylizeSpec, u64)>,
        cacheable: bool,
    ) -> Result<(Vec<RenderCommand>, Option<kurbo::Rect>), crate::renderer::error::RenderError>
    {
        let mut paths = render_fn(&RenderCtx {
            state,
            style,
            time_ms,
            id,
            shape: Some(shape),
        })
        .unwrap_or_default();
        if style.line_cap != 0 || style.line_join != 0 {
            for path in &mut paths {
                if path.line_cap == 0 {
                    path.line_cap = style.line_cap;
                }
                if path.line_join == 0 {
                    path.line_join = style.line_join;
                }
            }
        }
        if paths.is_empty() {
            tracing::debug!("shape primitive '{type_name}' produced no paths at t={time_ms}ms");
        }
        let mut commands = vec![RenderCommand::Paths { paths }];
        let stylize_key = if let Some((spec, key)) = stylize {
            super::stylize::apply_stylize_to_commands(&mut commands, spec, time_ms);
            key
        } else {
            0
        };
        // Stylized shapes can expand beyond raw Rect/Ellipse bounds (fill_offset,
        // stroke_overshoot, roughness, brush half-width), so compute true bounds once.
        let bounds = if stylize_key == 0 {
            analytic_shape_bounds(state)
        } else {
            None
        }
        .or_else(|| {
            commands
                .iter()
                .filter_map(|cmd| cmd.local_bounds(None))
                .reduce(|acc, rect| acc.union(rect))
        });
        {
            let mut slot = self.shape_memos.get(id).lock();
            if cacheable {
                // Store the key and bounds with `commands: None` (checked out).
                // `recycle_shape_commands` returns the single `Vec` after draw,
                // avoiding a duplicate allocation on every animated shape frame.
                let memo = slot.get_or_insert_with(|| Box::new(ShapeCommandMemo::default()));
                memo.store_checked_out(epoch, stylize_key, style, state, bounds);
            } else if let Some(memo) = slot.as_deref_mut() {
                // Decorated paths (progress trim, dash, gradient) bypass the memo;
                // clear any prior key so recycling decorated commands is a no-op.
                memo.epoch = epoch;
                memo.clear();
            }
        }
        Ok((commands, bounds))
    }

    /// Return a consumed command `Vec` to the memo slot so the next frame's
    /// hit can take it again (see [`ShapeCommandMemo`]). A `Vec` that did not
    /// come from the slot (non-shape, decorated build, double recycle) is dropped.
    pub(crate) fn recycle_shape_commands(&self, id: EntityId, commands: Vec<RenderCommand>) {
        let mut slot = self.shape_memos.get(id).lock();
        if let Some(memo) = slot.as_deref_mut()
            && memo.style.is_some()
            && memo.commands.is_none()
        {
            memo.commands = Some(commands);
        }
    }
}

/// Helper: sample style, render shape via function pointer, wrap in RenderCommand::Paths.
pub(crate) fn evaluate_shape_render(
    render_fn: fn(&RenderCtx) -> Option<Vec<VelloPath>>,
    type_name: &str,
    ctx: &EvaluateCtx,
    state: &VectorShapeState,
) -> Result<Option<Vec<RenderCommand>>, crate::renderer::error::RenderError> {
    // Cross-type morphs use the interpolated vector path, and fades use both
    // endpoint paths with independent alpha. A single sampled shape state
    // cannot represent either result.
    if !ctx.vector_paths.is_empty()
        && ctx.shape.is_some_and(|shape| {
            shape.cross_type_morph_at(ctx.time_ms) || shape.fade_morph_at(ctx.style, ctx.time_ms)
        })
        // A frame-authored path replaces even an in-flight keyframed morph.
        && !(animatix_core::caps::ShapeKind::from_type_name(type_name) == Some(animatix_core::caps::ShapeKind::Path) && ctx.overrides.is_some_and(|values| values.contains_key("commands")))
    {
        let mut morph_cmds = vec![RenderCommand::Paths {
            paths: ctx.vector_paths.to_vec(),
        }];
        if let Some(stylize_spec) = sample_stylize_spec(ctx) {
            super::stylize::apply_stylize_to_commands(&mut morph_cmds, stylize_spec, ctx.time_ms);
        }
        return Ok(Some(morph_cmds));
    }

    let world = ctx.world.expect("shape memo requires a world");
    let style_tracks = ctx.style;
    let style = sample_shape_style(style_tracks, ctx.caps, ctx.time_ms, ctx.overrides);
    let shape = ctx.shape.expect("shape styling requires shape component");
    let epoch = world.shape_epoch();

    let (stroke_start, stroke_end) = sample_stroke_range(ctx);
    let is_trimmed = stroke_start > 0.0 || stroke_end < 1.0;
    let dash = sample_dash(ctx);
    let has_gradient = style_tracks
        .extras()
        .is_some_and(|e| e.fill_gradient.is_some() || e.stroke_gradient.is_some());
    let stylize = sample_stylize_spec(ctx);
    let stylize_key = stylize.map_or(0, |spec| spec.cache_key(ctx.time_ms));
    let shadow = sample_shape_shadow(ctx);
    let bounds_changed =
        is_trimmed || shadow.is_some() || ((dash.is_some() || has_gradient) && stylize.is_some());
    let mut commands = if is_trimmed {
        let (built, _built_bounds) = world.build_shape_commands(
            ctx.id,
            epoch,
            style,
            state,
            render_fn,
            type_name,
            ctx.time_ms,
            shape,
            None,
            false,
        )?;
        let mut trimmed = trim_shape_stroke_range(&built, type_name, stroke_start, stroke_end);
        if let Some((pattern, offset)) = dash {
            stamp_shape_dash(&mut trimmed, &pattern, offset);
        }
        stamp_shape_gradient(&mut trimmed, ctx);
        if let Some(spec) = stylize {
            super::stylize::apply_stylize_to_commands(&mut trimmed, spec, ctx.time_ms);
        }
        trimmed
    } else if dash.is_some() || has_gradient {
        // Cache settled (non-marching) decorated stylized paths to avoid re-running
        // stylize geometry generation on every static frame.
        let dash_settled = dash.as_ref().is_none_or(|(_, offset)| offset.abs() < 1e-6);
        let dash_pattern: Option<smallvec::SmallVec<[f32; 4]>> =
            dash.as_ref().map(|(pattern, _)| pattern.iter().copied().collect());
        let settled_cache_key = if stylize.is_some() && dash_settled && !has_gradient {
            use std::hash::{Hash, Hasher};
            let mut h = std::collections::hash_map::DefaultHasher::new();
            world.instance_id.0.hash(&mut h);
            ctx.id.0.hash(&mut h);
            epoch.hash(&mut h);
            stylize_key.hash(&mut h);
            type_name.hash(&mut h);
            if let Some(pattern) = &dash_pattern {
                for &v in pattern {
                    v.to_bits().hash(&mut h);
                }
            }
            Some(h.finish())
        } else {
            None
        };
        if let Some(key) = settled_cache_key
            && let Some(cached) =
                take_settled_decorated_cache(key, &style, state, dash_pattern.as_deref())
        {
            cached
        } else {
            let (mut built, built_bounds) = world.build_shape_commands(
                ctx.id,
                epoch,
                style,
                state,
                render_fn,
                type_name,
                ctx.time_ms,
                shape,
                None,
                false,
            )?;
            ctx.shape_bounds_hint.set(Some(built_bounds));
            if let Some((pattern, offset)) = dash {
                stamp_shape_dash(&mut built, &pattern, offset);
            }
            if has_gradient {
                stamp_shape_gradient(&mut built, ctx);
            }
            if let Some(spec) = stylize {
                super::stylize::apply_stylize_to_commands(&mut built, spec, ctx.time_ms);
            }
            if let Some(key) = settled_cache_key {
                insert_settled_decorated_cache(key, &style, state, dash_pattern.as_ref(), &built);
            }
            built
        }
    } else if let Some((commands, bounds)) =
        world.take_shape_commands(ctx.id, epoch, stylize_key, &style, state, type_name)
    {
        ctx.shape_bounds_hint.set(Some(bounds));
        if shadow.is_some() {
            // The take emptied the memo. Restore its undecorated payload
            // before inserting a shadow; recycling the decorated Vec would
            // accumulate another shadow on every subsequent cache hit.
            world.recycle_shape_commands(ctx.id, commands.clone());
        }
        commands
    } else {
        let (built, built_bounds) = world.build_shape_commands(
            ctx.id,
            epoch,
            style,
            state,
            render_fn,
            type_name,
            ctx.time_ms,
            shape,
            stylize.map(|spec| (spec, stylize_key)),
            true,
        )?;
        ctx.shape_bounds_hint.set(Some(built_bounds));
        if shadow.is_some() {
            // Store the undecorated payload before inserting the shadow so
            // recycling the shadowed Vec drops cleanly and hits stay undecorated.
            world.recycle_shape_commands(ctx.id, built.clone());
        }
        built
    };

    if let Some((params, color)) = shadow
        && let Some(shadow) = super::shadow::command(state, &commands, params, color)
    {
        commands.insert(0, shadow);
    }
    if bounds_changed {
        // The memo stores undecorated geometry. Picking and filter ROI need
        // the final command envelope after trimming and shadow insertion.
        let bounds = commands
            .iter()
            .filter_map(|cmd| cmd.local_bounds(None))
            .reduce(|a, b| a.union(b));
        ctx.shape_bounds_hint.set(Some(bounds));
    }
    Ok(Some(commands))
}

pub(super) fn sample_shape_shadow(ctx: &EvaluateCtx) -> Option<([f32; 4], [f32; 4])> {
    if ctx.overrides.is_none() && ctx.property_plan.is_empty() {
        return None;
    }
    use crate::timeline::ActorField;
    use crate::timeline::property_engine::PropertyValue;
    let params = ctx
        .overrides
        .and_then(|overrides| overrides.get("shadow"))
        .and_then(|value| {
            if let Value::Vec4(components) | Value::Color(components) = value {
                let params = components.map(|component| component as f32);
                if params.iter().all(|value| value.is_finite()) {
                    return Some(params);
                }
            }
            tracing::debug!("`shadow` override requires four finite numbers: {value:?}");
            None
        })
        .or_else(|| match ctx.read_property_value(ActorField::Tagged("shadow"), ctx.time_ms) {
            Some(PropertyValue::Vec4(params)) => Some(params),
            _ => None,
        })?;
    if !(params[2] > 0.0 || params[3] != 0.0 || params[0] != 0.0 || params[1] != 0.0) {
        return None;
    }
    let color = ctx
        .overrides
        .and_then(|overrides| override_color(overrides, "shadow_color"))
        .unwrap_or_else(|| {
            match ctx.read_property_value(ActorField::Tagged("shadow_color"), ctx.time_ms) {
                Some(PropertyValue::Vec4(c) | PropertyValue::Color(c)) => c,
                _ => [0.0, 0.0, 0.0, 0.25],
            }
        });
    Some((params, color))
}

/// Stamp the shared stroke decorations (dash, gradient) onto a plot's commands.
///
/// `PlotCurve` assembles its own `RenderCommand` instead of going through
/// `evaluate_shape_render`, so it has to ask for the decorations the vector
/// shapes get by hand: `dash_pattern:` and `stroke_gradient:` are declared
/// `Applicable::AllStrokePaths`, which includes `PlotCurve`.
pub(crate) fn sample_stylize_spec(ctx: &EvaluateCtx) -> Option<super::stylize::StylizeSpec> {
    use super::stylize::{FillStyle, RenderStylePreset, StrokeBrush};
    use crate::timeline::ActorField;
    use crate::timeline::property_engine::PropertyValue;

    let hot = crate::timeline::modifiers::hot_property_ids();
    let has_override = ctx.overrides.is_some_and(|ov| ov.has_any_mask(hot.stylize_mask));
    if !ctx.property_plan.has_stylize() && !has_override {
        return None;
    }

    let preset = match ctx.overrides.and_then(|ov| ov.get("render_style")) {
        Some(Value::Str(s)) => RenderStylePreset::from_str_opt(s),
        _ => match ctx.read_property_value(ActorField::Tagged("render_style"), ctx.time_ms) {
            Some(PropertyValue::String(s) | PropertyValue::Enum(s)) => {
                RenderStylePreset::from_str_opt(&s)
            },
            _ => RenderStylePreset::None,
        },
    };

    let mut spec = preset.default_spec();

    // Explicit per-actor overrides take precedence over preset defaults.
    if let Some(Value::Num(v)) = ctx.overrides.and_then(|ov| ov.get("sketch_roughness"))
        && v.is_finite()
    {
        spec.roughness = (*v).max(0.0);
    } else if let Some(PropertyValue::F32(v)) =
        ctx.read_property_value(ActorField::Tagged("sketch_roughness"), ctx.time_ms)
        && v.is_finite()
    {
        spec.roughness = f64::from(v).max(0.0);
    }

    if let Some(Value::Str(s)) = ctx.overrides.and_then(|ov| ov.get("fill_style")) {
        spec.fill_style = FillStyle::from_str_opt(s);
    } else if let Some(PropertyValue::String(s) | PropertyValue::Enum(s)) =
        ctx.read_property_value(ActorField::Tagged("fill_style"), ctx.time_ms)
    {
        spec.fill_style = FillStyle::from_str_opt(&s);
    }

    let mut explicit_seed = false;
    if let Some(Value::Num(v)) = ctx.overrides.and_then(|ov| ov.get("sketch_seed"))
        && v.is_finite()
        && *v >= 0.0
    {
        spec.seed = *v as u64;
        explicit_seed = true;
    } else {
        match ctx.read_property_value(ActorField::Tagged("sketch_seed"), ctx.time_ms) {
            Some(PropertyValue::U32(v)) => {
                spec.seed = u64::from(v);
                explicit_seed = true;
            },
            Some(PropertyValue::F32(v)) if v.is_finite() && v >= 0.0 => {
                spec.seed = v as u64;
                explicit_seed = true;
            },
            _ => {},
        }
    }

    if let Some(Value::Num(v)) = ctx.overrides.and_then(|ov| ov.get("sketch_passes"))
        && v.is_finite()
        && *v >= 1.0
    {
        spec.passes = (*v as u32).clamp(1, 4);
    } else {
        match ctx.read_property_value(ActorField::Tagged("sketch_passes"), ctx.time_ms) {
            Some(PropertyValue::U32(v)) => spec.passes = v.clamp(1, 4),
            Some(PropertyValue::F32(v)) if v.is_finite() && v >= 1.0 => {
                spec.passes = (v as u32).clamp(1, 4)
            },
            _ => {},
        }
    }

    if let Some(Value::Num(v)) = ctx.overrides.and_then(|ov| ov.get("boil_fps"))
        && v.is_finite()
    {
        spec.boil_fps = (*v).max(0.0);
    } else if let Some(PropertyValue::F32(v)) =
        ctx.read_property_value(ActorField::Tagged("boil_fps"), ctx.time_ms)
        && v.is_finite()
    {
        spec.boil_fps = f64::from(v).max(0.0);
    }

    if let Some(Value::Str(s)) = ctx.overrides.and_then(|ov| ov.get("stroke_brush")) {
        spec.stroke_brush = StrokeBrush::from_str_opt(s);
    } else if let Some(PropertyValue::String(s) | PropertyValue::Enum(s)) =
        ctx.read_property_value(ActorField::Tagged("stroke_brush"), ctx.time_ms)
    {
        spec.stroke_brush = StrokeBrush::from_str_opt(&s);
    }

    if let Some(Value::Num(v)) = ctx.overrides.and_then(|ov| ov.get("stroke_overshoot"))
        && v.is_finite()
    {
        spec.stroke_overshoot = (*v).max(0.0);
    } else if let Some(PropertyValue::F32(v)) =
        ctx.read_property_value(ActorField::Tagged("stroke_overshoot"), ctx.time_ms)
        && v.is_finite()
    {
        spec.stroke_overshoot = f64::from(v).max(0.0);
    }

    if let Some(Value::Vec2(v)) = ctx.overrides.and_then(|ov| ov.get("fill_offset"))
        && v[0].is_finite()
        && v[1].is_finite()
    {
        spec.fill_offset = [v[0], v[1]];
    } else if let Some(PropertyValue::Vec2(v)) =
        ctx.read_property_value(ActorField::Tagged("fill_offset"), ctx.time_ms)
        && v[0].is_finite()
        && v[1].is_finite()
    {
        spec.fill_offset = [f64::from(v[0]), f64::from(v[1])];
    }

    if let Some(Value::Num(v)) = ctx.overrides.and_then(|ov| ov.get("fill_density"))
        && v.is_finite()
    {
        spec.fill_density = (*v).clamp(0.2, 3.0);
    } else if let Some(PropertyValue::F32(v)) =
        ctx.read_property_value(ActorField::Tagged("fill_density"), ctx.time_ms)
        && v.is_finite()
    {
        spec.fill_density = f64::from(v).clamp(0.2, 3.0);
    }

    if !spec.is_active() {
        return None;
    }
    if !explicit_seed && spec.boil_fps > 0.0 && spec.boil_fps.is_finite() {
        // Stagger boil transitions per entity when no explicit shared seed was authored.
        let h = (ctx.id.0 as u64).wrapping_add(1).wrapping_mul(0x9e37_79b9_7f4a_7c15);
        let z = (h ^ (h >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        spec.phase_jitter = ((z ^ (z >> 27)) & 0xffff) as f64 / 65536.0;
    }
    Some(spec)
}

pub(crate) fn stamp_stroke_decoration(commands: &mut [RenderCommand], ctx: &EvaluateCtx) {
    if let Some((pattern, offset)) = sample_dash(ctx) {
        stamp_shape_dash(commands, &pattern, offset);
    }
    stamp_shape_gradient(commands, ctx);
    if let Some(spec) = sample_stylize_spec(ctx) {
        super::stylize::apply_stylize_to_commands(commands, spec, ctx.time_ms);
    }
}

fn sample_dash(ctx: &EvaluateCtx) -> Option<(Vec<f32>, f32)> {
    if ctx.overrides.is_none() && ctx.style.extras().is_none() {
        return None;
    }
    let pattern = ctx
        .overrides
        .and_then(|values| values.get("dash_pattern"))
        .and_then(|value| {
            if let Some(values) = value.to_f64_vec() {
                let pattern: Vec<_> = values.into_iter().map(|value| value as f32).collect();
                if pattern.iter().all(|value| value.is_finite() && *value > 0.0) {
                    return Some(pattern);
                }
            }
            tracing::debug!(
                "`dash_pattern` override requires positive, finite dash lengths: {value:?}"
            );
            None
        })
        .unwrap_or_else(|| {
            ctx.style
                .extras()
                .map_or_else(Vec::new, |e| e.dash_pattern.get(ctx.time_ms, Vec::new()))
        });
    if pattern.is_empty() {
        return None;
    }
    let offset = ctx
        .overrides
        .and_then(|values| values.get("dash_offset"))
        .and_then(|value| match value {
            Value::Num(number) if (*number as f32).is_finite() => Some(*number as f32),
            _ => {
                tracing::debug!("`dash_offset` override requires a finite number: {value:?}");
                None
            },
        })
        .unwrap_or_else(|| ctx.style.extras().map_or(0.0, |e| e.dash_offset.get(ctx.time_ms, 0.0)));
    Some((pattern, offset))
}

/// Stamp the sampled dash pattern and offset after any stroke trimming.
fn stamp_shape_dash(commands: &mut [RenderCommand], pattern: &[f32], offset: f32) {
    for cmd in commands.iter_mut() {
        if let RenderCommand::Paths { paths } = cmd {
            for vp in paths.iter_mut() {
                if vp.stroke.is_some() {
                    vp.dash_pattern = Some(pattern.to_vec());
                    vp.dash_offset = offset;
                }
            }
        }
    }
}

/// Stamp the sampled `fill_gradient:` / `stroke_gradient:` paints onto every
/// path in `commands`, applying the shared `gradient_extend:` /
/// `gradient_space:` settings.
fn stamp_shape_gradient(commands: &mut [RenderCommand], ctx: &EvaluateCtx) {
    use crate::renderer::types::{GradientExtend, GradientSpace, GradientSpec};
    use crate::timeline::TrackAccessor;

    let style = ctx.style;
    let Some(extras) = style.extras() else {
        return;
    };
    let fill = extras.fill_gradient.get(ctx.time_ms, GradientSpec::default());
    let stroke = extras.stroke_gradient.get(ctx.time_ms, GradientSpec::default());
    if fill.stops.is_empty() && stroke.stops.is_empty() {
        return;
    }

    let extend = match extras.gradient_extend.get(ctx.time_ms, "pad".to_string()).as_str() {
        "repeat" => GradientExtend::Repeat,
        "reflect" => GradientExtend::Reflect,
        "pad" | "" => GradientExtend::Pad,
        other => {
            tracing::warn!(
                "gradient_extend: unknown extend '{other}' (expected pad, repeat or reflect); using pad"
            );
            GradientExtend::Pad
        },
    };
    let space = match extras.gradient_space.get(ctx.time_ms, "oklab".to_string()).as_str() {
        "srgb" => GradientSpace::Srgb,
        "oklab" | "" => GradientSpace::Oklab,
        other => {
            tracing::warn!(
                "gradient_space: unknown color space '{other}' (expected oklab or srgb); using oklab"
            );
            GradientSpace::Oklab
        },
    };

    for cmd in commands.iter_mut() {
        if let RenderCommand::Paths { paths } = cmd {
            for vp in paths.iter_mut() {
                if !fill.stops.is_empty() {
                    let mut g = fill.clone();
                    g.extend = extend;
                    g.space = space;
                    vp.fill_gradient = Some(Box::new(g));
                }
                if !stroke.stops.is_empty() {
                    let mut g = stroke.clone();
                    g.extend = extend;
                    g.space = space;
                    vp.stroke_gradient = Some(Box::new(g));
                }
            }
        }
    }
}

/// Apply bidirectional stroke trim (`[start, end]`) to built shape commands.
///
/// For `Arrow` (split into a stroked shaft + fill-only arrowhead), omit the
/// filled arrowhead while the advancing tip is trimmed back (`end < 1.0`) or
/// the active range is empty (`start >= end`).
fn trim_shape_stroke_range(
    commands: &[RenderCommand],
    type_name: &str,
    start: f64,
    end: f64,
) -> Vec<RenderCommand> {
    use crate::timeline::path_progress::trim_path_by_range;

    let hide_arrow_head = animatix_core::caps::ShapeKind::from_type_name(type_name)
        == Some(animatix_core::caps::ShapeKind::Arrow)
        && (end < 1.0 - 1e-6 || start >= end);
    commands
        .iter()
        .map(|cmd| match cmd {
            RenderCommand::Paths { paths } => RenderCommand::Paths {
                paths: paths
                    .iter()
                    .filter_map(|vp| {
                        if hide_arrow_head && vp.fill.is_some() && vp.stroke.is_none() {
                            return None;
                        }
                        let mut trimmed = vp.clone();
                        if trimmed.fill.is_none() && trimmed.stroke.is_some() {
                            trimmed.path =
                                std::sync::Arc::new(trim_path_by_range(&vp.path, start, end));
                            if start >= end {
                                trimmed.stroke = None;
                            }
                        } else if hide_arrow_head
                            && trimmed.fill.is_some()
                            && trimmed.stroke.is_some()
                        {
                            trimmed.path = std::sync::Arc::new(kurbo::BezPath::new());
                            trimmed.fill = None;
                            trimmed.stroke = None;
                        }
                        Some(trimmed)
                    })
                    .collect(),
            },
            other => other.clone(),
        })
        .collect()
}

struct DecoratedCacheEntry {
    style: VectorShapeStyle,
    state: VectorShapeState,
    dash_pattern: Option<smallvec::SmallVec<[f32; 4]>>,
    commands: Vec<RenderCommand>,
}

thread_local! {
    static SETTLED_DECORATED_CACHE: std::cell::RefCell<std::collections::HashMap<u64, DecoratedCacheEntry>> =
        std::cell::RefCell::new(std::collections::HashMap::new());
}

fn take_settled_decorated_cache(
    key: u64,
    style: &VectorShapeStyle,
    state: &VectorShapeState,
    dash_pattern: Option<&[f32]>,
) -> Option<Vec<RenderCommand>> {
    SETTLED_DECORATED_CACHE.with(|cache| {
        let cache = cache.borrow();
        cache
            .get(&key)
            .filter(|entry| {
                entry.style == *style
                    && entry.state == *state
                    && entry.dash_pattern.as_deref() == dash_pattern
            })
            .map(|entry| entry.commands.clone())
    })
}

fn insert_settled_decorated_cache(
    key: u64,
    style: &VectorShapeStyle,
    state: &VectorShapeState,
    dash_pattern: Option<&smallvec::SmallVec<[f32; 4]>>,
    commands: &[RenderCommand],
) {
    SETTLED_DECORATED_CACHE.with(|cache| {
        let mut cache = cache.borrow_mut();
        if cache.len() >= 256 {
            cache.clear();
        }
        cache.insert(
            key,
            DecoratedCacheEntry {
                style: *style,
                state: state.clone(),
                dash_pattern: dash_pattern.cloned(),
                commands: commands.to_vec(),
            },
        );
    });
}

#[cfg(test)]
mod settled_cache_tests {
    use super::*;
    use std::hash::{Hash, Hasher};

    fn cache_key(world: &World, id: EntityId, epoch: u64, dash: Option<&[f32]>) -> u64 {
        let mut h = std::collections::hash_map::DefaultHasher::new();
        world.instance_id.0.hash(&mut h);
        id.0.hash(&mut h);
        epoch.hash(&mut h);
        if let Some(pattern) = dash {
            for &v in pattern {
                v.to_bits().hash(&mut h);
            }
        }
        h.finish()
    }

    #[test]
    fn cloned_worlds_at_same_epoch_do_not_collide_in_settled_cache() {
        let world_a = World::default();
        let world_b = world_a.clone();
        assert_ne!(
            world_a.instance_id.0, world_b.instance_id.0,
            "World::clone must allocate a fresh instance_id"
        );
        let id = EntityId(0);
        let epoch = world_a.shape_epoch();
        assert_eq!(epoch, world_b.shape_epoch());

        let style = VectorShapeStyle {
            color: [1.0, 1.0, 1.0, 1.0],
            stroke_width: 0.0,
            stroke_color: [1.0, 1.0, 1.0, 1.0],
            fill_opacity: 1.0,
            line_cap: 0,
            line_join: 0,
        };
        let state = VectorShapeState::new(crate::timeline::ShapeType::Rect, [40.0, 20.0]);
        let dash: smallvec::SmallVec<[f32; 4]> = smallvec::smallvec![4.0, 2.0];
        let key_a = cache_key(&world_a, id, epoch, Some(&dash));
        let key_b = cache_key(&world_b, id, epoch, Some(&dash));
        assert_ne!(key_a, key_b);

        insert_settled_decorated_cache(key_a, &style, &state, Some(&dash), &[]);
        assert!(take_settled_decorated_cache(key_a, &style, &state, Some(&dash)).is_some());
        assert!(take_settled_decorated_cache(key_b, &style, &state, Some(&dash)).is_none());
    }

    #[test]
    fn settled_cache_rejects_mismatched_dash_pattern_on_hash_hit() {
        let style = VectorShapeStyle {
            color: [1.0, 1.0, 1.0, 1.0],
            stroke_width: 0.0,
            stroke_color: [1.0, 1.0, 1.0, 1.0],
            fill_opacity: 1.0,
            line_cap: 0,
            line_join: 0,
        };
        let state = VectorShapeState::new(crate::timeline::ShapeType::Rect, [40.0, 20.0]);
        let dash_a: smallvec::SmallVec<[f32; 4]> = smallvec::smallvec![6.0, 3.0];
        let dash_b: smallvec::SmallVec<[f32; 4]> = smallvec::smallvec![2.0, 2.0];
        let key = 0xDEAD_BEEF_CAFE_BABEu64;

        insert_settled_decorated_cache(key, &style, &state, Some(&dash_a), &[]);
        assert!(take_settled_decorated_cache(key, &style, &state, Some(&dash_a)).is_some());
        assert!(take_settled_decorated_cache(key, &style, &state, Some(&dash_b)).is_none());
        assert!(take_settled_decorated_cache(key, &style, &state, None).is_none());
    }
}
