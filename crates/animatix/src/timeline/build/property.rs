//! Property resolution: extract actor properties, warn about dropped declaration
//! properties, map math coordinates to screen pixels for graph children.

use super::*;
use crate::ast::Property;
use crate::timeline::plot::{
    DEFAULT_AXIS_DOMAIN, DEFAULT_PARAMETER_DOMAIN, DEFAULT_PLOT_MAX_DEPTH, DEFAULT_PLOT_RESOLUTION,
    DEFAULT_PLOT_TOLERANCE,
};

/// Evaluate a single scalar size dimension (`width`, `height`, or one tuple axis) into a half-extent.
/// Relative keywords and percentages belong to layout and return `None`.
pub(super) fn evaluate_numeric_size_axis(
    item: &Expr,
    eval_env: &Environment,
    diagnostics: &mut Vec<Diagnostic>,
    subject: &str,
) -> Option<f32> {
    let is_percent = match item {
        Expr::Percent(_) => true,
        Expr::Str(value) => value.strip_suffix('%').is_some_and(|pct| pct.parse::<f32>().is_ok()),
        _ => false,
    };
    let is_auto_keyword = matches!(
        item,
        Expr::Ident(value) | Expr::Str(value)
            if matches!(value.as_str(), "auto" | "fit" | "fill")
    );
    if is_percent || is_auto_keyword {
        return None;
    }
    match evaluate_expr_with_lookup_diagnostic(item, eval_env, diagnostics, subject) {
        Some(Value::Num(value)) => Some(value as f32 / 2.0),
        Some(value) => {
            tracing::warn!(
                "{}: numeric size dimension expected a number, got {:?}",
                subject,
                value
            );
            None
        },
        None => None,
    }
}

/// Evaluate only the authored numeric axes of one size property.
/// Relative keywords and percentages belong to layout and leave their axis unchanged.
pub(super) fn evaluate_numeric_size_axes(
    value: &Expr,
    eval_env: &Environment,
    diagnostics: &mut Vec<Diagnostic>,
    subject: &str,
) -> [Option<f32>; 2] {
    let mut axes = [None; 2];
    if let Expr::Tuple(items) = value
        && items.len() == 2
    {
        for (axis, item) in items.iter().enumerate() {
            axes[axis] = evaluate_numeric_size_axis(item, eval_env, diagnostics, subject);
        }
    } else if let Some(Value::Vec2([w, h])) =
        evaluate_expr_with_lookup_diagnostic(value, eval_env, diagnostics, subject)
    {
        axes = [Some(w as f32 / 2.0), Some(h as f32 / 2.0)];
    }
    axes
}

/// The plot-family declaration keys both property walkers parse identically.
///
/// `extract_actor_properties` feeds the generic actor path (graph hosts,
/// plot curves) and `parse_plot_props` feeds the plot-family builders. Keeping
/// one parser for the shared keys stops their defaults, value handling and
/// diagnostics from drifting apart; each caller then parses only the keys that
/// are specific to it.
pub(super) struct PlotPropBag {
    pub initial_size: [f32; 2],
    /// Which axes evaluate numerically, so expressions and literals have the
    /// same fixed-size semantics while keywords and percentages stay dynamic.
    pub numeric_size_axes: [bool; 2],
    pub x_domain: [f64; 2],
    pub y_domain: [f64; 2],
    pub t_domain: [f64; 2],
    pub func: Option<(Vec<String>, std::sync::Arc<crate::ast::Expr>, CapturedEnv)>,
    pub tolerance: f64,
    pub max_depth: f64,
    pub resolution: f64,
    /// `None` leaves the caller's default in place.
    pub kind: Option<PlotCurveKind>,
}

impl Default for PlotPropBag {
    fn default() -> Self {
        Self {
            initial_size: DEFAULT_LAYOUT_HALF_SIZE,
            numeric_size_axes: [false, false],
            x_domain: DEFAULT_AXIS_DOMAIN,
            y_domain: DEFAULT_AXIS_DOMAIN,
            t_domain: DEFAULT_PARAMETER_DOMAIN,
            func: None,
            tolerance: DEFAULT_PLOT_TOLERANCE,
            max_depth: DEFAULT_PLOT_MAX_DEPTH,
            resolution: DEFAULT_PLOT_RESOLUTION,
            kind: None,
        }
    }
}

impl PlotPropBag {
    /// Whether [`Self::parse_prop`] consumes this declaration key.
    pub(super) fn handles(name: &str) -> bool {
        matches!(
            name,
            "size"
                | "radius"
                | "x_domain"
                | "y_domain"
                | "domain"
                | "func"
                | "tolerance"
                | "max_depth"
                | "resolution"
                | "kind"
        )
    }

    /// Parse every shared plot key from `props`, in declaration order.
    pub(super) fn from_props(
        props: &[Property],
        label: &str,
        stroke_primary: bool,
        eval_env: &Environment,
        diagnostics: &mut Vec<Diagnostic>,
    ) -> Self {
        let mut bag = Self::default();
        for prop in props {
            bag.parse_prop(prop, label, stroke_primary, eval_env, diagnostics);
        }
        bag
    }

    fn parse_prop(
        &mut self,
        prop: &Property,
        label: &str,
        stroke_primary: bool,
        eval_env: &Environment,
        diagnostics: &mut Vec<Diagnostic>,
    ) {
        let prop_subject = format!("{}.{}", label, prop.name);
        let mut evaluate = || {
            evaluate_expr_with_lookup_diagnostic(&prop.value, eval_env, diagnostics, &prop_subject)
        };
        let mut set_domain = |domain: &mut [f64; 2], allow_step: bool| match evaluate() {
            Some(Value::Vec2(bounds)) => *domain = bounds,
            Some(Value::Vec3([min, max, _step])) if allow_step => *domain = [min, max],
            Some(value) => tracing::warn!(
                "{}: '{}' expects a (min, max){} tuple, got {:?}",
                prop_subject,
                prop.name,
                if allow_step {
                    " or (min, max, step)"
                } else {
                    ""
                },
                value
            ),
            None => {}, // Evaluation already reported the error.
        };
        match prop.name.as_str() {
            "size" => {
                for (axis, value) in
                    evaluate_numeric_size_axes(&prop.value, eval_env, diagnostics, &prop_subject)
                        .into_iter()
                        .enumerate()
                {
                    if let Some(value) = value {
                        self.initial_size[axis] = value;
                        self.numeric_size_axes[axis] = true;
                    }
                }
            },
            "width" if !stroke_primary => {
                if let Some(half_w) =
                    evaluate_numeric_size_axis(&prop.value, eval_env, diagnostics, &prop_subject)
                {
                    self.initial_size[0] = half_w;
                    self.numeric_size_axes[0] = true;
                }
            },
            "height" if !stroke_primary => {
                if let Some(half_h) =
                    evaluate_numeric_size_axis(&prop.value, eval_env, diagnostics, &prop_subject)
                {
                    self.initial_size[1] = half_h;
                    self.numeric_size_axes[1] = true;
                }
            },
            "radius" => {
                let v = evaluate().unwrap_or(Value::Num(0.0));
                let r = v.as_num() as f32;
                self.initial_size = [r, r];
                self.numeric_size_axes = [true, true];
            },
            "x_domain" => set_domain(&mut self.x_domain, true),
            "y_domain" => set_domain(&mut self.y_domain, true),
            "domain" => set_domain(&mut self.t_domain, false),
            "func" => match evaluate() {
                Some(Value::Closure(args, body, captures)) => {
                    self.func = Some((args, body, captures))
                },
                Some(v) => {
                    tracing::warn!("{}: 'func' expects a closure, got {:?}", prop_subject, v)
                },
                None => {}, // eval error already reported as a diagnostic
            },
            "tolerance" => self.tolerance = evaluate().unwrap_or(Value::Num(0.0)).as_num(),
            "max_depth" => self.max_depth = evaluate().unwrap_or(Value::Num(0.0)).as_num(),
            "resolution" => self.resolution = evaluate().unwrap_or(Value::Num(96.0)).as_num(),
            "kind" => {
                if let Some(raw) = crate::timeline::lookup::eval_enum_prop(
                    "kind",
                    &prop.value,
                    eval_env,
                    diagnostics,
                    &prop_subject,
                ) {
                    if let Some(kind) = PlotCurveKind::from_str(&raw.to_lowercase()) {
                        self.kind = Some(kind);
                    } else {
                        diagnostics.push(
                            Diagnostic::warning(
                                DiagnosticCode::InvalidPropertyValue,
                                DiagnosticPhase::Build,
                                format!("Invalid plot kind: '{}'", raw),
                            )
                            .with_subject(&prop_subject),
                        );
                    }
                }
            },
            _ => {}, // not a shared plot key; the caller's own loop handles it
        }
    }
}

impl Timeline {
    pub(super) fn extract_actor_properties(
        &self,
        label: &str,
        stroke_primary: bool,
        props: &[Property],
        initial_eval_env: &Environment,
        diagnostics: &mut Vec<Diagnostic>,
    ) -> ExtractedActorProperties {
        let PlotPropBag {
            initial_size,
            numeric_size_axes,
            x_domain,
            y_domain,
            t_domain,
            func,
            tolerance,
            max_depth,
            resolution,
            kind,
        } = PlotPropBag::from_props(props, label, stroke_primary, initial_eval_env, diagnostics);
        let mut at_expr: Option<Expr> = None;
        let mut anchor_expr: Option<Expr> = None;
        let mut offset_expr: Option<Expr> = None;
        let mut size_decl: Option<ParsedSizeDecl> = None;

        for prop in props {
            match prop.name.as_str() {
                "at" => at_expr = Some(prop.value.clone()),
                "anchor" => anchor_expr = Some(prop.value.clone()),
                "offset" => offset_expr = Some(prop.value.clone()),
                // Layout spec and numeric half-size come from the same
                // expression; parse the spec here so the declaration tail only
                // consumes the prepared value. Repeated keys keep the first
                // declaration, like the old single-pass apply loop.
                "size" if size_decl.is_none() => {
                    let mut spec = crate::timeline::taffy_layout::parse_size_spec(&prop.value);
                    if numeric_size_axes[0] {
                        spec.width =
                            crate::timeline::taffy_layout::SizeSpec::Fixed(initial_size[0] * 2.0);
                    }
                    if numeric_size_axes[1] {
                        spec.height =
                            crate::timeline::taffy_layout::SizeSpec::Fixed(initial_size[1] * 2.0);
                    }
                    size_decl = Some(ParsedSizeDecl {
                        spec,
                        value: prop.value.clone(),
                    });
                },
                "width" if !stroke_primary => {
                    let axis_spec = if numeric_size_axes[0] {
                        crate::timeline::taffy_layout::SizeSpec::Fixed(initial_size[0] * 2.0)
                    } else {
                        crate::timeline::taffy_layout::parse_dimension_spec(&prop.value)
                    };
                    let entry = size_decl.get_or_insert_with(|| ParsedSizeDecl {
                        spec: crate::timeline::taffy_layout::ChildSizeSpec::fixed(initial_size),
                        value: Expr::Tuple(vec![
                            Expr::Num(f64::from(initial_size[0] * 2.0)),
                            Expr::Num(f64::from(initial_size[1] * 2.0)),
                        ]),
                    });
                    entry.spec.width = axis_spec;
                },
                "height" if !stroke_primary => {
                    let axis_spec = if numeric_size_axes[1] {
                        crate::timeline::taffy_layout::SizeSpec::Fixed(initial_size[1] * 2.0)
                    } else {
                        crate::timeline::taffy_layout::parse_dimension_spec(&prop.value)
                    };
                    let entry = size_decl.get_or_insert_with(|| ParsedSizeDecl {
                        spec: crate::timeline::taffy_layout::ChildSizeSpec::fixed(initial_size),
                        value: Expr::Tuple(vec![
                            Expr::Num(f64::from(initial_size[0] * 2.0)),
                            Expr::Num(f64::from(initial_size[1] * 2.0)),
                        ]),
                    });
                    entry.spec.height = axis_spec;
                },
                _ => {}, // shared plot keys and the generic pipeline handle the rest
            }
        }

        ExtractedActorProperties {
            initial_size,
            size_decl,
            x_domain,
            y_domain,
            t_domain,
            func,
            tolerance,
            max_depth,
            resolution,
            kind,
            at_expr,
            anchor_expr,
            offset_expr,
            graph_padding: {
                // Parse graph padding directly from props so it's available before
                // process_plot_actor runs (which stores it in env).
                let mut gp = [0.0f64; 4];
                for prop in props {
                    if prop.name == "padding" {
                        if let Some(v) = evaluate_expr_with_lookup_diagnostic(
                            &prop.value,
                            initial_eval_env,
                            diagnostics,
                            &format!("{}.padding", label),
                        ) {
                            gp = match v {
                                Value::Vec4([l, r, t, b]) => [l, r, t, b],
                                Value::Num(n) => [n, n, n, n],
                                _ => [0.0; 4],
                            };
                        }
                        break;
                    }
                }
                gp
            },
            x_scale: props
                .iter()
                .find(|p| p.name == "x_scale")
                .and_then(|p| {
                    crate::timeline::lookup::eval_enum_prop(
                        "x_scale",
                        &p.value,
                        initial_eval_env,
                        diagnostics,
                        &format!("{}.x_scale", label),
                    )
                })
                .map(|v| super::utils::ScaleType::from_str(&v))
                .unwrap_or(super::utils::ScaleType::Linear),
            y_scale: props
                .iter()
                .find(|p| p.name == "y_scale")
                .and_then(|p| {
                    crate::timeline::lookup::eval_enum_prop(
                        "y_scale",
                        &p.value,
                        initial_eval_env,
                        diagnostics,
                        &format!("{}.y_scale", label),
                    )
                })
                .map(|v| super::utils::ScaleType::from_str(&v))
                .unwrap_or(super::utils::ScaleType::Linear),
        }
    }

    /// When an actor is declared inside a Graph, map its position properties
    /// from math coordinates to screen pixels based on the parent's domain and size.
    pub(super) fn map_props_to_graph_parent(
        &self,
        parent_label: &str,
        props: &[Property],
        time_ms: f64,
        diagnostics: &mut Vec<Diagnostic>,
    ) -> Vec<Property> {
        let eval_env = self.build_eval_env(time_ms as u64);

        // The host's coordinate frame component is the only source for the
        // domain, padding and scales used to map child positions.
        let mut x_domain = [-10.0, 10.0];
        let mut y_domain = [-10.0, 10.0];
        let mut p_padding = [0.0; 4];
        let mut p_x_scale = super::utils::ScaleType::Linear;
        let mut p_y_scale = super::utils::ScaleType::Linear;

        if let Some(frame) = self.coordinate_frame_for(parent_label) {
            x_domain = frame.x_domain;
            y_domain = frame.y_domain;
            p_padding = frame.padding;
            p_x_scale = frame.x_scale;
            p_y_scale = frame.y_scale;
        }

        let p_size = self
            .env
            .get(&format!("{}_size", parent_label))
            .or_else(|| {
                self.env
                    .get(crate::timeline::env_keys::side_channel(parent_label, "size").as_str())
            })
            .and_then(|v| match v {
                Value::Vec2(s) => Some(s),
                _ => None,
            })
            .unwrap_or([500.0, 500.0]);
        let parent_pos = self
            .world
            .get_id(parent_label)
            .map(|id| self.world.geometry(id).position.last([0.0, 0.0]))
            .unwrap_or([0.0, 0.0]);

        props
            .iter()
            .map(|prop| {
                let needs_mapping = prop.name == "at"
                    || prop.name == "position"
                    || prop.name == "from"
                    || prop.name == "to";
                if !needs_mapping {
                    return prop.clone();
                }

                let val = evaluate_expr_with_lookup_diagnostic(
                    &prop.value,
                    &eval_env,
                    diagnostics,
                    &format!("{}.{}", parent_label, prop.name),
                );
                let (mx, my) = match val {
                    Some(Value::Vec2([x, y])) => (x, y),
                    _ => return prop.clone(),
                };

                let ctx = super::utils::GraphContext::new(
                    super::utils::GraphScaleConfig::new(x_domain, y_domain, p_x_scale, p_y_scale),
                    super::utils::GraphGeometry::new(
                        p_size,
                        [parent_pos[0] as f64, parent_pos[1] as f64],
                        p_padding,
                    ),
                );
                let [screen_x, screen_y] = super::utils::graph_math_to_screen(
                    mx, my, &ctx.scale, &ctx.geo,
                    false, // absolute coordinates for actor properties
                );

                Property::new(
                    &prop.name,
                    Expr::Tuple(vec![Expr::Num(screen_x), Expr::Num(screen_y)]),
                )
            })
            .collect()
    }
    /// Warn about declaration properties no build path consumes.
    ///
    /// A name is known when the property registry binds it, the actor type's
    /// primitive declares it, or an extension registry declares it for the
    /// type; everything else is dropped silently by every consumer, which is
    /// how a typo'd property (`colour:`) ships as a scene that "works" without
    /// the value. The known sets are the single-source tables, so this warning
    /// cannot drift from what the build actually reads.
    ///
    /// A property name the registry knows, but which this actor's primitive
    /// never reads, is the sibling check below.
    pub(crate) fn warn_unknown_declaration_properties(
        &self,
        label: &str,
        ty: &str,
        props: &[Property],
        diagnostics: &mut Vec<Diagnostic>,
    ) {
        let declared = self
            .primitive_registry
            .find(ty)
            .map(|primitive| primitive.declared_property_names());
        let caps = animatix_core::builtins::caps_for_type(ty).map(|caps| {
            self.world
                .get_id(label)
                .filter(|&id| self.world.actor_type(id) == ty)
                .map_or(caps, |id| self.world.caps(id))
        });
        for prop in props {
            if crate::timeline::property_registry::lookup_property(&prop.name).is_some()
                || declared
                    .as_ref()
                    .is_some_and(|names| names.iter().any(|name| *name == prop.name))
                || self
                    .extensions
                    .as_ref()
                    .is_some_and(|registry| registry.property_spec(ty, &prop.name).is_some())
            {
                continue;
            }
            let hint = property_suggestion_hint(&prop.name, ty, caps.as_ref(), declared.as_deref());
            diagnostics.push(
                Diagnostic::warning(
                    DiagnosticCode::UnknownProperty,
                    DiagnosticPhase::Build,
                    format!(
                        "Actor '{label}' ({ty}) declares '{}' which no build path consumes; \
                         the property is dropped.{hint} Check the spelling against the property \
                         registry or the primitive's declared properties.",
                        prop.name
                    ),
                )
                .with_presentation(
                    crate::diagnostics::DiagnosticPresentation::UnknownDeclarationProperty {
                        actor: label.to_owned(),
                        actor_type: ty.to_owned(),
                        property: prop.name.clone(),
                    },
                )
                .with_subject(format!("{label}.{}", prop.name)),
            );
        }
        // Same call sites, same coverage: a name that exists but is ignored by
        // this primitive is the sibling of a name that does not exist at all.
        self.warn_inapplicable_declaration_properties(label, ty, props, diagnostics);
    }

    /// Warn about a property name the registry knows, but which this actor's
    /// primitive never reads.
    ///
    /// `unknown-property` above catches a typo; this catches the worse case,
    /// because a misspelling is at least visibly wrong while this one is
    /// indistinguishable from correct source — `stroke_width: 6` on a `Text`
    /// names a real property that `Text` ignores, and the value disappears with
    /// no diagnostic anywhere. It is the same class as the plot-family `opacity`
    /// and `Arrow` `color` drops, found by eye this round.
    ///
    /// The predicate is `Applicable::includes`, the table the inspector already
    /// filters its property list with, so the editor and the build cannot
    /// disagree about what a type takes. Two honest limits:
    ///
    /// - Rows declared `Applicable::Everything` (`color`, `opacity`, `at`, …) pass unconditionally,
    ///   so a primitive that ignores one of those is invisible here. That is a defect in the table,
    ///   not in this check, and the fix is to narrow the row.
    /// - Coverage matches `warn_unknown_declaration_properties`' exactly, which means the
    ///   plot-family dispatch is not covered at all (it never calls either function). Its runtime
    ///   parameters are the reason: `freq: 2` on `func: (x) => sin(freq * x)` is read by the
    ///   author's closure, not by a primitive, and the exemption would have to be
    ///   `plot_runtime_params`.
    pub(super) fn warn_inapplicable_declaration_properties(
        &self,
        label: &str,
        ty: &str,
        props: &[Property],
        diagnostics: &mut Vec<Diagnostic>,
    ) {
        let Some(caps) = animatix_core::builtins::caps_for_type(ty).map(|caps| {
            self.world
                .get_id(label)
                .filter(|&id| self.world.actor_type(id) == ty)
                .map_or(caps, |id| self.world.caps(id))
        }) else {
            // Extension primitives have no catalog caps; their property surface
            // is the extension registry, which `warn_unknown_declaration_
            // properties` already consults.
            return;
        };
        let declared = self
            .primitive_registry
            .find(ty)
            .map(|primitive| primitive.declared_property_names());
        let has_relative = crate::timeline::relative_layout::has_relative_placement_prop(props);
        for prop in props {
            let Some(descriptor) = animatix_core::property::descriptor(&prop.name) else {
                continue; // an unknown name is the other warning's subject
            };
            if descriptor.applies_to(&caps, ty)
                || (has_relative && prop.name == "gap")
                || self
                    .extensions
                    .as_ref()
                    .is_some_and(|registry| registry.property_spec(ty, &prop.name).is_some())
            {
                continue;
            }
            let hint = property_suggestion_hint(&prop.name, ty, Some(&caps), declared.as_deref());
            diagnostics.push(
                Diagnostic::warning(
                    DiagnosticCode::InapplicableProperty,
                    DiagnosticPhase::Build,
                    format!(
                        "Actor '{label}' ({ty}) declares '{}' but {ty} never reads it, so the \
                         value is dropped.{hint} Check the primitive's property list, or move the \
                         value to a property {ty} consumes.",
                        prop.name
                    ),
                )
                .with_subject(format!("{label}.{}", prop.name))
                .with_byte_span(prop.value_span),
            );
        }
    }
}

/// Format a concise ` Did you mean ...?` hint for an unknown or inapplicable property.
fn property_suggestion_hint(
    prop_name: &str,
    ty: &str,
    caps: Option<&animatix_core::caps::ActorCaps>,
    declared: Option<&[&str]>,
) -> String {
    let mut candidates: Vec<&str> = Vec::new();
    if let Some(caps) = caps {
        for descriptor in animatix_core::property::PROPERTY_DESCRIPTORS {
            if descriptor.applies_to(caps, ty) {
                candidates.push(descriptor.name);
            }
        }
    } else {
        for descriptor in animatix_core::property::PROPERTY_DESCRIPTORS {
            candidates.push(descriptor.name);
        }
    }
    if let Some(names) = declared {
        for &name in names {
            if !candidates.contains(&name) {
                candidates.push(name);
            }
        }
    }

    if let Some(hint) = common_property_alias_hint(prop_name, &candidates) {
        return hint;
    }

    if let Some(best) = best_property_edit_match(prop_name, &candidates) {
        return format!(" Did you mean '{best}'?");
    }

    String::new()
}

/// Map commonly confused property names to the valid property the author likely meant.
fn common_property_alias_hint(prop_name: &str, candidates: &[&str]) -> Option<String> {
    if prop_name == "stroke_opacity" {
        return Some(" Use the alpha channel on 'stroke' or 'opacity' instead.".to_string());
    }
    let aliases: &[&str] = match prop_name {
        "start" => &["from"],
        "end" => &["to"],
        "from" => &["start"],
        "to" => &["end"],
        "stroke_color" | "border" | "border_color" => &["stroke"],
        "fill" | "fill_color" | "colour" => &["color"],
        "font" => &["font_family"],
        "size" => &["font_size"],
        "thickness" | "weight" | "line_width" | "border_width" => &["stroke_width"],
        "border_radius" => &["corner_radius"],
        "pos" | "center" => &["at"],
        "alpha" => &["opacity"],
        "bg" | "background" => &["backdrop_color", "background_color"],
        "angle" | "rotation" | "rotate_deg" | "rotate_x" | "rotate_y" => &["rotate"],
        "scale_x" | "scale_y" => &["scale"],
        "dash" | "dasharray" => &["dash_pattern"],
        "linecap" => &["line_cap"],
        "linejoin" => &["line_join"],
        _ => return None,
    };
    aliases
        .iter()
        .find(|&&alias| candidates.contains(&alias))
        .map(|alias| format!(" Did you mean '{alias}'?"))
}

/// Return the closest candidate within a small Levenshtein edit distance.
fn best_property_edit_match<'a>(query: &str, candidates: &[&'a str]) -> Option<&'a str> {
    let max_dist = if query.len() <= 4 { 1 } else { 2 };
    let mut best: Option<(&'a str, usize)> = None;
    for &candidate in candidates {
        if candidate == query || candidate.len().abs_diff(query.len()) > max_dist {
            continue;
        }
        let dist = property_levenshtein(query, candidate);
        if dist > max_dist {
            continue;
        }
        match best {
            None => best = Some((candidate, dist)),
            Some((prev, prev_dist))
                if dist < prev_dist || (dist == prev_dist && candidate < prev) =>
            {
                best = Some((candidate, dist));
            },
            _ => {},
        }
    }
    best.map(|(candidate, _)| candidate)
}

fn property_levenshtein(a: &str, b: &str) -> usize {
    let b_chars: Vec<char> = b.chars().collect();
    let mut prev: Vec<usize> = (0..=b_chars.len()).collect();
    let mut curr = vec![0; b_chars.len() + 1];
    for (i, a_ch) in a.chars().enumerate() {
        curr[0] = i + 1;
        for (j, &b_ch) in b_chars.iter().enumerate() {
            let cost = usize::from(a_ch != b_ch);
            curr[j + 1] = (prev[j + 1] + 1).min(curr[j] + 1).min(prev[j] + cost);
        }
        std::mem::swap(&mut prev, &mut curr);
    }
    prev[b_chars.len()]
}
