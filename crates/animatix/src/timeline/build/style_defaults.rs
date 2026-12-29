//! Resolve scene style defaults once, before an actor writes its ordinary tracks.

use std::borrow::Cow;

use animatix_core::roles::{ROLE_ACTORS, ROLES, Role, STYLE_TOKENS};

use super::*;
use crate::ast::Property;

#[derive(Clone, Copy, Default, PartialEq, Eq, Debug)]
pub(crate) enum StylePresetKind {
    #[default]
    Default,
    MathExplainer,
    Editorial,
    Compact,
}

#[derive(Clone, Default)]
pub(crate) struct StylePreset {
    pub(crate) kind: StylePresetKind,
    pub(crate) theme: Option<ActiveTheme>,
    pub(crate) appearance: Option<Appearance>,
    pub(crate) render_style: Option<&'static str>,
    pub(crate) active_render_style: Option<&'static str>,
    pub(crate) explicit_style: bool,
    pub(crate) explicit_ease: bool,
    pub(crate) explicit_render_style: bool,
}

#[derive(Clone, Copy)]
struct Typography {
    size: f64,
    weight: Option<f64>,
    ink: &'static str,
}

impl StylePreset {
    fn typography(&self, role: Role) -> Typography {
        use Role::*;
        let (size, weight, ink) = match role {
            Title => (54.0, Some(700.0), "ink"),
            Body => (34.0, None, "ink"),
            Note => (24.0, None, "ink_secondary"),
            Formula => (60.0, None, "accent"),
            Metric => (38.0, None, "ink"),
            Eyebrow => (24.0, Some(700.0), "accent"),
            Reference | Focus => unreachable!("curve roles use stroke defaults"),
        };
        let (size, weight) = match (self.kind, role) {
            (StylePresetKind::Editorial, Title) => (58.0, Some(750.0)),
            (StylePresetKind::Editorial, Body) => (32.0, None),
            (StylePresetKind::Editorial, Metric) => (64.0, Some(700.0)),
            (StylePresetKind::Compact, Title) => (46.0, Some(700.0)),
            (StylePresetKind::Compact, Body) => (28.0, None),
            (StylePresetKind::Compact, Formula) => (48.0, None),
            (StylePresetKind::Compact, Metric) => (48.0, Some(700.0)),
            (StylePresetKind::Compact, Eyebrow) => (21.0, weight),
            _ => (size, weight),
        };
        Typography { size, weight, ink }
    }

    pub(crate) fn graph_labels_at_edge(&self) -> bool {
        matches!(self.kind, StylePresetKind::Editorial | StylePresetKind::Compact)
    }

    pub(crate) fn graph_padding(&self) -> Option<f64> {
        match self.kind {
            StylePresetKind::Default => None,
            StylePresetKind::MathExplainer => Some(22.0),
            StylePresetKind::Editorial => Some(32.0),
            StylePresetKind::Compact => Some(26.0),
        }
    }

    pub(crate) fn graph_label_size(&self) -> Option<f64> {
        match self.kind {
            StylePresetKind::Default => None,
            StylePresetKind::MathExplainer => Some(26.0),
            StylePresetKind::Editorial => Some(16.0),
            StylePresetKind::Compact => Some(14.0),
        }
    }

    fn spacing(&self) -> [f64; 4] {
        if self.explicit_style {
            match self.kind {
                StylePresetKind::Compact => [40.0, 18.0, 14.0, 12.0],
                _ => [56.0, 24.0, 20.0, 18.0],
            }
        } else if let Some(theme) = &self.theme {
            theme.shape_spacing()
        } else {
            match self.kind {
                StylePresetKind::Compact => [40.0, 18.0, 14.0, 12.0],
                _ => [56.0, 24.0, 20.0, 18.0],
            }
        }
    }

    fn shape_stroke(&self) -> f64 {
        self.theme.as_ref().map_or(2.5, ActiveTheme::shape_stroke)
    }

    fn motion_timing(&self) -> (f64, f64) {
        self.theme.as_ref().map_or((0.45, 0.08), ActiveTheme::motion_timing)
    }

    pub(crate) fn effective_render_style(&self) -> Option<&'static str> {
        self.active_render_style.or(self.render_style)
    }
}

impl Timeline {
    pub(super) fn apply_style_config(&mut self, value: &Expr, diagnostics: &mut Vec<Diagnostic>) {
        let name = match value {
            Expr::Str(name) | Expr::Ident(name) => name.as_str(),
            _ => "",
        };
        let kind = match name {
            "default" => StylePresetKind::Default,
            "math_explainer" | "math-explainer" => StylePresetKind::MathExplainer,
            "editorial" => StylePresetKind::Editorial,
            "compact" => StylePresetKind::Compact,
            _ => {
                diagnostics.push(
                    Diagnostic::warning(
                        DiagnosticCode::InvalidConfigValue,
                        DiagnosticPhase::Build,
                        "Config 'style' expects 'default', 'editorial', 'compact', or 'math_explainer'.",
                    )
                    .with_subject("style"),
                );
                return;
            },
        };
        self.style_preset.kind = kind;
        self.style_preset.explicit_style = true;
    }

    pub(super) fn apply_render_style_config(
        &mut self,
        value: &Expr,
        diagnostics: &mut Vec<Diagnostic>,
    ) {
        use crate::primitives::stylize::RenderStylePreset;
        let name = match value {
            Expr::Ident(name) => name.as_str(),
            Expr::Str(raw) => {
                diagnostics.push(
                    Diagnostic::warning(
                        DiagnosticCode::InvalidConfigValue,
                        DiagnosticPhase::Build,
                        format!(
                            "Config key 'render_style' expects a bare identifier (e.g. render_style: {raw}), not a quoted string; expected none, sketch, risograph, blueprint, ink, or chalk."
                        ),
                    )
                    .with_subject("render_style"),
                );
                return;
            },
            _ => "",
        };
        let Some(preset) = RenderStylePreset::parse_strict(name) else {
            diagnostics.push(
                Diagnostic::warning(
                    DiagnosticCode::InvalidConfigValue,
                    DiagnosticPhase::Build,
                    "Config key 'render_style' expects none, sketch, risograph, blueprint, ink, or chalk.",
                )
                .with_subject("render_style"),
            );
            return;
        };
        self.style_preset.render_style = Some(preset.as_str());
        self.style_preset.explicit_render_style = true;
    }

    pub(crate) fn style_scale(&self) -> f64 {
        let SceneDimensions { width, height } = self.canvas_dimensions();
        let scale = f64::from(width.min(height)) / 720.0;
        if matches!(self.style_preset.kind, StylePresetKind::Editorial | StylePresetKind::Compact)
            && f64::from(width) < 1.25 * f64::from(height)
        {
            scale * 0.80
        } else {
            scale
        }
    }

    pub(crate) fn seed_role_values(&mut self) {
        for &(_, name) in ROLES {
            self.env.set_host_global(&format!("roles::{name}"), Value::Str(name.into()));
        }
        for icon in animatix_core::stroke_icons::STROKE_ICONS {
            let ident = animatix_core::stroke_icons::stroke_icon_ident(icon.name);
            self.env
                .set_host_global(&format!("icons::{ident}"), Value::Str(icon.name.into()));
        }
    }

    pub(crate) fn seed_style_values(&mut self) {
        let scale = self.style_scale();
        for (name, value) in STYLE_TOKENS.iter().zip(self.style_preset.spacing()) {
            let scaled = Value::Num(value * scale);
            self.env.set_host_global(&format!("theme.{name}"), scaled.clone());
            self.env.set_host_global(&format!("theme.shape.{name}"), scaled);
        }
        self.env.set_host_global(
            "theme.shape.stroke",
            Value::Num(self.style_preset.shape_stroke() * scale),
        );
        let (beat, stagger) = self.style_preset.motion_timing();
        self.env.set_host_global("theme.motion.beat", Value::Num(beat));
        self.env.set_host_global("theme.motion.stagger", Value::Num(stagger));
    }

    pub(super) fn style_declaration_props<'a>(
        &self,
        label: &str,
        ty: &str,
        props: &'a [Property],
        time_ms: f64,
        diagnostics: &mut Vec<Diagnostic>,
    ) -> Cow<'a, [Property]> {
        let role_prop = if ROLE_ACTORS.contains(&ty) {
            props.iter().rev().find(|prop| prop.name == "role")
        } else {
            None
        };
        let is_plot_host = animatix_core::builtins::caps_for_type(ty).is_some_and(|c| c.plot_host);
        if !is_plot_host && role_prop.is_none() && self.world.get_id(label).is_some() {
            return Cow::Borrowed(props);
        }
        let selection = role_prop.and_then(|prop| {
            let env = self.build_eval_env(time_ms as u64);
            let value = match &prop.value {
                Expr::Ident(name) => match env.get(name) {
                    Some(Value::ActorRef(_)) | None => Some(Value::Str(name.clone())),
                    binding => binding,
                },
                other => evaluate_expr_with_lookup_diagnostic(other, &env, diagnostics, label),
            }?;
            let name = match value {
                Value::Str(name) => name,
                other => format!("{other:?}"),
            };
            if let Some(role) = Role::from_name(&name).filter(|role| role.applies_to(ty)) {
                return Some((role, name));
            }
            let choices = ROLES
                .iter()
                .filter_map(|(role, name)| role.applies_to(ty).then_some(*name))
                .collect::<Vec<_>>()
                .join(", ");
            let message = if choices.is_empty() {
                format!("'{label}': {ty} does not accept visual roles.")
            } else {
                format!("'{label}': role '{name}' is invalid for {ty}. Choose {choices}.")
            };
            diagnostics.push(
                Diagnostic::warning(
                    DiagnosticCode::InvalidPropertyValue,
                    DiagnosticPhase::Build,
                    message,
                )
                .with_subject(label)
                .with_byte_span(prop.value_span),
            );
            None
        });

        let mut defaults = Vec::new();
        if !matches!(self.style_preset.kind, StylePresetKind::Default) || selection.is_some() {
            self.add_style_defaults(
                label,
                ty,
                props,
                selection.as_ref().map(|(role, _)| *role),
                &mut defaults,
            );
        }
        if !props.iter().any(|prop| prop.name == "render_style")
            && let Some(style) = self.style_preset.effective_render_style()
            && style != "none"
            && animatix_core::builtins::catalog::caps_for_type(ty)
                .is_some_and(|caps| caps.stroke_path)
        {
            defaults.push(Property::new("render_style", Expr::Ident(style.into())));
        }
        if defaults.is_empty() && role_prop.is_none() {
            return Cow::Borrowed(props);
        }
        defaults.extend(
            props.iter().filter(|prop| role_prop.is_none() || prop.name != "role").cloned(),
        );
        if let Some((_, name)) = selection {
            defaults.push(Property::new("role", Expr::Str(name)));
        }
        Cow::Owned(defaults)
    }

    fn add_style_defaults(
        &self,
        label: &str,
        ty: &str,
        props: &[Property],
        role: Option<Role>,
        defaults: &mut Vec<Property>,
    ) {
        let scale = self.style_scale();
        let mut add = |name: &str, value| {
            if !props.iter().any(|prop| prop.name == name) {
                defaults.push(Property::new(name, value));
            }
        };
        let caps = animatix_core::builtins::caps_for_type(ty).unwrap_or_default();
        if caps.is_graph_host() {
            let previous = self.coordinate_frame_for(label);
            add("grid", Expr::Bool(previous.is_none_or(|frame| frame.grid)));
            add("ticks", Expr::Bool(previous.is_none_or(|frame| frame.ticks)));
            add(
                "tick_labels",
                Expr::Str(
                    previous.map_or_else(|| "auto".into(), |frame| frame.tick_labels.clone()),
                ),
            );
            if previous.is_none() && !has_authored_stroke(props) {
                add("stroke", token("ink_muted"));
            }
        } else if caps.is_plot_curve() {
            let (width, color) = if role == Some(Role::Reference) {
                (2.5, "ink_secondary")
            } else {
                (
                    if matches!(self.style_preset.kind, StylePresetKind::Compact) {
                        4.0
                    } else {
                        5.0
                    },
                    "accent",
                )
            };
            add("stroke_width", Expr::Num(width * scale));
            if !has_authored_stroke(props) {
                add("stroke", token(color));
            }
        } else if ROLE_ACTORS.contains(&ty) {
            use animatix_core::caps::TextKind;
            let mut typography = self.style_preset.typography(role.unwrap_or(
                if caps.text == Some(TextKind::Counter) {
                    Role::Metric
                } else {
                    Role::Body
                },
            ));
            if role.is_none() && caps.text == Some(TextKind::Math) {
                typography.size = 42.0;
            }
            add("font_size", Expr::Num(typography.size * scale));
            add("color", token(typography.ink));
            if let Some(weight) = typography.weight {
                add("font_weight", Expr::Num(weight));
            }
            if matches!(
                self.style_preset.kind,
                StylePresetKind::Editorial | StylePresetKind::Compact
            ) {
                add(
                    "line_height",
                    Expr::Num(if role == Some(Role::Title) {
                        1.04
                    } else {
                        1.16
                    }),
                );
            }
        }
    }
}

fn token(name: &str) -> Expr {
    Expr::Path(vec!["theme".into(), "color".into(), name.into()])
}

fn has_authored_stroke(props: &[Property]) -> bool {
    props.iter().any(|prop| {
        matches!(prop.name.as_str(), "color" | "stroke" | "stroke_color" | "stroke_gradient")
    })
}
