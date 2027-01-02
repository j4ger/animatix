//! Placement checks use the receiving container's coordinate domain. Component
//! definitions can be instantiated in either domain; their resolved bodies are
//! checked again by the builder after expansion.
use crate::ast::{ByteSpan, Expr, InlineItem, Property, Span, Stmt, TargetSegment, UnaryOp};
use crate::diagnostics::{Diagnostic, DiagnosticCode, DiagnosticPhase};
use crate::module::ComponentEntry;
use crate::symbol_table::SymbolTable;
use crate::typing::{self, Type};
use crate::visit::{AstVisitor, walk_expr, walk_inline_item, walk_stmt};
use animatix_core::actor_query::{Access, Actor, Operation, Restriction, Slot, Support};
use animatix_core::spatial::{Domain, FACES, SpatialRole, role_for_type};
use std::collections::{HashMap, HashSet};

#[derive(Clone)]
struct Target {
    domain: Domain,
    ty: String,
    has_section: bool,
}

fn number(v: &Expr) -> Option<f64> {
    match v {
        Expr::Num(n) => Some(*n),
        Expr::Unary(UnaryOp::Neg, v) => number(v).map(|n| -n),
        _ => None,
    }
}

fn angle_rad(v: &Expr) -> Option<f64> {
    match v {
        Expr::Num(n) => Some(*n),
        Expr::Angle(deg) => Some(deg.to_radians()),
        Expr::Unary(UnaryOp::Neg, v) => angle_rad(v).map(|n| -n),
        _ => None,
    }
}

fn property_range_error(v: &Expr) -> bool {
    match v {
        Expr::Tuple(values) if values.len() != 2 => true,
        Expr::Tuple(values) => match (number(&values[0]), number(&values[1])) {
            (Some(lo), Some(hi)) => !lo.is_finite() || !hi.is_finite() || lo >= hi,
            (lo, hi) => lo.into_iter().chain(hi).any(|n| !n.is_finite()),
        },
        _ => false,
    }
}

fn value_error(
    ty: &str,
    domain: Option<Domain>,
    n: &str,
    v: &Expr,
    symbols: Option<&SymbolTable>,
) -> Option<&'static str> {
    let role = role_for_type(ty);
    if domain == Some(Domain::Model) {
        match (role, n) {
            (SpatialRole::Curve, "kind") if matches!(v, Expr::Str(value) if value != "parametric") =>
            {
                return Some("A model PlotCurve uses kind:\"parametric\"");
            },
            (SpatialRole::Curve, "domain") if property_range_error(v) => {
                return Some("domain must have two increasing finite values");
            },
            (SpatialRole::Tube, "domain") if property_range_error(v) => {
                return Some("domain must have two increasing finite values");
            },
            (SpatialRole::Curve, "tolerance")
                if number(v).is_some_and(|n| !n.is_finite() || n <= 0.) =>
            {
                return Some("Curve tolerance must be positive and finite");
            },
            (SpatialRole::Curve, "max_depth")
                if number(v).is_some_and(|n| n.fract() != 0. || !(0. ..=6.).contains(&n)) =>
            {
                return Some("A model PlotCurve accepts max_depth from 0 to 6");
            },
            (SpatialRole::HeightField, "x_domain" | "y_domain") if property_range_error(v) => {
                return Some("SurfacePlot domains must have two increasing finite values");
            },
            (SpatialRole::HeightField, "resolution")
                if number(v).is_some_and(|n| n.fract() != 0. || !(2. ..=65.).contains(&n)) =>
            {
                return Some("SurfacePlot resolution must be an integer between 2 and 65");
            },
            _ => {},
        }
    }
    match (role, n, v) {
        (SpatialRole::Space, "view", Expr::Ident(s))
            if s != "iso"
                && !FACES.contains(&s.as_str())
                && !symbols.is_some_and(|table| table.labels.contains_key(s.as_str())) =>
        {
            Some("Unknown orthographic view preset")
        },
        (SpatialRole::Mesh, "unit_scale", v)
            if number(v).is_some_and(|n| !((n as f32).is_finite() && n as f32 > 0.)) =>
        {
            Some("Mesh3D unit_scale must be finite and positive")
        },
        (SpatialRole::Sphere, "radius", v)
            if number(v).is_some_and(|n| !n.is_finite() || n <= 0.) =>
        {
            Some("Sphere radius must be finite and positive")
        },
        (SpatialRole::Cylinder, "radius", v)
            if number(v).is_some_and(|n| !((2. * n) as f32).is_finite() || n as f32 <= 0.) =>
        {
            Some("Cylinder radius must be finite and positive")
        },
        (SpatialRole::Tube, "radius", v)
            if number(v).is_some_and(|n| !(n as f32).is_finite() || n as f32 <= 0.) =>
        {
            Some("Tube radius must be finite and positive")
        },
        (SpatialRole::Cylinder, "top_radius", v)
            if number(v).is_some_and(|n| !((2. * n) as f32).is_finite() || (n as f32) < 0.) =>
        {
            Some("Cylinder top_radius must be finite and non-negative")
        },
        (SpatialRole::Cylinder, "height", v)
            if number(v).is_some_and(|n| !(n as f32).is_finite() || n as f32 <= 0.) =>
        {
            Some("Cylinder height must be finite and positive")
        },
        (SpatialRole::Torus, "radius", v)
            if number(v).is_some_and(|n| !(n as f32).is_finite() || n as f32 <= 0.) =>
        {
            Some("Torus radius must be finite and positive")
        },
        (SpatialRole::Torus, "tube_radius", v)
            if number(v).is_some_and(|n| !(n as f32).is_finite() || n as f32 <= 0.) =>
        {
            Some("Torus tube_radius must be finite and positive")
        },
        (SpatialRole::Torus | SpatialRole::Lathe, "segments", v)
            if number(v).is_some_and(|n| !(n as f32).is_finite() || n < 3.) =>
        {
            Some("segments must be finite and at least 3")
        },
        (SpatialRole::Sweep | SpatialRole::Loft, "segments", v)
            if number(v).is_some_and(|n| !(n as f32).is_finite() || n < 1.) =>
        {
            Some("segments must be finite and at least 1")
        },
        (SpatialRole::Sweep, "taper", v)
            if number(v).is_some_and(|n| !(n as f32).is_finite() || (n as f32) < 0.) =>
        {
            Some("Sweep taper must be finite and non-negative")
        },
        (SpatialRole::Sweep, "twist", v)
            if angle_rad(v).is_some_and(|n| !(n as f32).is_finite()) =>
        {
            Some("Sweep twist must be a finite angle")
        },
        (SpatialRole::Extrude, "depth", v)
            if number(v).is_some_and(|n| !(n as f32).is_finite() || n as f32 <= 0.) =>
        {
            Some("Extrude depth must be finite and positive")
        },
        (SpatialRole::Extrude | SpatialRole::Box, "bevel", v)
            if number(v).is_some_and(|n| !(n as f32).is_finite() || (n as f32) < 0.) =>
        {
            Some("bevel must be finite and non-negative")
        },
        (SpatialRole::Group, "scale", v)
            if domain == Some(Domain::Model)
                && number(v).is_some_and(|n| !(n as f32).is_finite() || (n as f32) <= 0.) =>
        {
            Some("Group scale in Space3D must be finite and positive")
        },
        (SpatialRole::Lathe, "sweep", v)
            if angle_rad(v).is_some_and(|n| {
                !(n as f32).is_finite() || n <= 0. || n > std::f64::consts::TAU + 1e-6
            }) =>
        {
            Some("Lathe sweep must be within (0, 360deg]")
        },
        (SpatialRole::Box, "size", Expr::Tuple(values))
            if values.len() != 3
                || values.iter().filter_map(number).any(|n| !n.is_finite() || n <= 0.) =>
        {
            Some("Box3D size requires three positive model dimensions")
        },
        (SpatialRole::Space, "light_dir", Expr::Tuple(values))
            if values.len() != 3 || values.iter().all(|v| number(v) == Some(0.)) =>
        {
            Some("light_dir requires a nonzero three-dimensional vector")
        },
        (SpatialRole::Space | SpatialRole::Group, "section_normal", Expr::Tuple(values))
            if values.len() != 3
                || values.iter().all(|value| number(value) == Some(0.))
                || values.iter().filter_map(number).any(|value| !value.is_finite()) =>
        {
            Some("section_normal requires a finite nonzero Vec3 in local model coordinates")
        },
        (SpatialRole::Space | SpatialRole::Group, "section_offset", value)
            if number(value).is_some_and(|n| !(n as f32).is_finite()) =>
        {
            Some("section_offset requires a finite model distance")
        },
        (SpatialRole::Space, "view", Expr::Call(f, args))
            if matches!(f.as_ref(),Expr::Ident(n) if matches!(n.as_str(), "ortho" | "perspective"))
                && args.iter().enumerate().any(|(i, arg)| {
                    (arg.name.as_deref() == Some("pitch") || (i == 1 && arg.name.is_none()))
                        && angle_rad(&arg.value)
                            .is_some_and(|n| n.abs() > std::f64::consts::FRAC_PI_2 + 1e-6)
                }) =>
        {
            Some("Camera pitch must be within -90deg..90deg (-pi/2..pi/2)")
        },
        (SpatialRole::Space, "view", Expr::Call(f, args))
            if matches!(f.as_ref(), Expr::Ident(n) if n == "perspective")
                && args.iter().enumerate().any(|(i, arg)| {
                    (arg.name.as_deref() == Some("distance") || (i == 2 && arg.name.is_none()))
                        && number(&arg.value).is_some_and(|n| {
                            n <= 0. || !(n as f32).is_finite() || !(n.recip() as f32).is_finite()
                        })
                }) =>
        {
            Some("Perspective distance must be positive and finite")
        },
        _ => None,
    }
}

pub(super) type ContextualTypes = HashMap<usize, Type>;

#[derive(Default)]
pub(super) struct Placement<'s> {
    components: HashMap<String, ComponentEntry>,
    imports: Option<&'s crate::symbol_table::ImportedComponentScopes>,
    symbols: Option<&'s SymbolTable>,
    expanded: bool,
    in_always: bool,
    domain: Option<Domain>,
    targets: HashMap<String, Target>,
    path: Vec<String>,
    span: Option<Span>,
    pub diagnostics: Vec<Diagnostic>,
    pub types: ContextualTypes,
}
impl<'s> Placement<'s> {
    pub(super) fn check(
        stmts: &[Stmt],
        symbols: &'s SymbolTable,
        tokens: &[crate::token::Token],
    ) -> (Vec<Diagnostic>, ContextualTypes) {
        let imports = symbols.spatial_imports.as_deref();
        static SPATIAL_TYPES: std::sync::LazyLock<HashSet<&'static str>> =
            std::sync::LazyLock::new(|| {
                animatix_core::builtins::CATALOG
                    .iter()
                    .filter_map(|info| {
                        (info.spatial == SpatialRole::Space || info.spatial.model_only())
                            .then(|| info.static_type_name())
                            .flatten()
                    })
                    .collect()
            });
        // Plain 2D files need no component expansion. Local component bodies are
        // in this token stream, including indirectly referenced spatial types.
        let spatial = imports.is_some_and(|i| i.has_models)
            || tokens.iter().any(|t| {
                matches!(&t.kind, crate::token::TokenKind::Ident(n)
                    if matches!(n.as_str(), "rotate" | "offset" | "orient")
                        || SPATIAL_TYPES.contains(n.as_str())
                        || !animatix_core::builtins::named_content_slots_for_type(n.as_str()).is_empty())
            });
        if !spatial
            && !tokens.is_empty()
            && !tokens.iter().any(|t| {
                matches!(&t.kind, crate::token::TokenKind::Keyword(n) if n=="always")
                    || t.kind == crate::token::TokenKind::ReactiveAssign
            })
        {
            return (Vec::new(), ContextualTypes::new());
        }
        let mut components = HashMap::new();
        if spatial {
            if let Some(imports) = imports {
                components.clone_from(&imports.visible);
            }
            for (n, def) in &symbols.component_defs {
                let is_imported = imports.is_some()
                    && symbols.components.get(n).is_some_and(|info| info.line == 0);
                if is_imported && components.contains_key(n) {
                    continue;
                }
                components.insert(
                    n.clone(),
                    ComponentEntry {
                        definition: def.clone(),
                        source_path: Default::default(),
                        methods: Default::default(),
                    },
                );
            }
        }
        let mut v = Self {
            imports,
            symbols: Some(symbols),
            components,
            domain: Some(Domain::Canvas),
            ..Self::default()
        };
        for stmt in stmts {
            v.visit_stmt(stmt);
        }
        (v.diagnostics, v.types)
    }

    fn check_action(&mut self, callee: &Expr, args: &[crate::ast::CallArgument]) {
        use animatix_core::builtins::callable::TimelineBuiltin;
        let Some(name) = callee.callable_name() else {
            return;
        };
        let (receiver, action_name) = if let Some((receiver, method)) = name.rsplit_once('.') {
            (Some(receiver.to_owned()), method)
        } else {
            if self.symbols.is_some_and(|symbols| {
                symbols.function_defs.contains_key(&name)
                    || symbols.resolve_namespaced_function(&name).is_some()
            }) {
                return;
            }
            let target = args
                .iter()
                .find(|arg| arg.name.as_deref() == Some("target"))
                .or_else(|| args.first().filter(|arg| arg.name.is_none()));
            (
                target.and_then(|arg| arg.value.callable_name()),
                name.strip_prefix("std::").unwrap_or(&name),
            )
        };
        let (Some(receiver), Some(action)) = (receiver, TimelineBuiltin::from_name(action_name))
        else {
            return;
        };
        let Some(info) = self.targets.get(&receiver) else {
            return;
        };
        if animatix_core::builtins::caps_for_type(&info.ty).is_none() {
            return;
        }
        if let Support::Denied(Restriction::Spatial(reason)) =
            Actor::builtin(&info.ty, Some(info.domain)).supports(Operation::Action(action))
        {
            self.diagnostics.push(
                Diagnostic::error(
                    DiagnosticCode::UnsupportedActionTarget,
                    DiagnosticPhase::Build,
                    format!(
                        "Function '{action_name}' does not support target '{receiver}': {reason}"
                    ),
                )
                .with_subject(format!("{action_name} {receiver}"))
                .with_ast_span(self.span),
            );
        }
    }

    fn record_property_type(
        &mut self,
        domain: Option<Domain>,
        ty: &str,
        name: &str,
        span: Option<ByteSpan>,
    ) {
        if let Some(span) = span
            && !self.expanded
            && let Some(expected) = match domain {
                Some(domain) => typing::spatial_property_type(domain, ty, name),
                None => typing::spatial_property_type(Domain::Model, ty, name).map(|_| Type::Any),
            }
        {
            self.types.insert(span.start, expected);
        }
    }
    fn report(&mut self, actor: &str, message: &str, p: Option<&Property>) {
        self.diagnostics.push(
            Diagnostic::error(
                DiagnosticCode::InvalidPropertyValue,
                DiagnosticPhase::Build,
                message,
            )
            .with_subject(actor)
            .with_ast_span(self.span)
            .with_byte_span(p.and_then(|p| p.value_span)),
        );
    }
    fn assignment(
        &mut self,
        target: &[TargetSegment],
        property: &str,
        value: &Expr,
        span: Option<Span>,
        value_span: Option<ByteSpan>,
    ) {
        let (path, resolved_prop) = if target.is_empty() {
            let Some(info) = self.targets.get(property) else {
                return;
            };
            let Some(value_prop) = animatix_core::builtins::value_prop_for_type(&info.ty) else {
                return;
            };
            (property.to_string(), value_prop)
        } else if property.is_empty() {
            let path = target.iter().map(TargetSegment::label_str).collect::<Vec<_>>().join(".");
            let Some(info) = self.targets.get(&path) else {
                return;
            };
            let Some(value_prop) = animatix_core::builtins::value_prop_for_type(&info.ty) else {
                return;
            };
            (path, value_prop)
        } else {
            (
                target.iter().map(TargetSegment::label_str).collect::<Vec<_>>().join("."),
                property,
            )
        };
        let Some(info) = self.targets.get(&path).cloned() else {
            if let Some(space_path) = path.strip_suffix(".view")
                && let Some(space_info) = self.targets.get(space_path).cloned()
            {
                self.check_view_subfield_assignment(
                    space_path,
                    &space_info,
                    resolved_prop,
                    value,
                    span,
                    value_span,
                );
            }
            return;
        };
        let property = animatix_core::builtins::canonical_property_alias(&info.ty, resolved_prop);
        self.record_property_type(Some(info.domain), &info.ty, property, value_span);
        let actor = Actor::builtin(&info.ty, Some(info.domain));
        let access = if self.in_always {
            Access::FrameWrite
        } else {
            Access::KeyframeWrite
        };
        let support = actor.supports(Operation::Property(property, access));
        let info_role = animatix_core::spatial::role_for_type(&info.ty);
        if matches!(info_role, SpatialRole::Group | SpatialRole::Space)
            && property == "section_normal"
            && !matches!(support, Support::Denied(Restriction::Spatial(_)))
            && let Some(target) = self.targets.get_mut(&path)
        {
            target.has_section = true;
        }
        if matches!(info_role, SpatialRole::Group | SpatialRole::Space)
            && matches!(property, "section_offset" | "section_cap_color" | "section_hatch")
            && !info.has_section
            && !matches!(support, Support::Denied(Restriction::Spatial(_)))
        {
            self.diagnostics.push(
                Diagnostic::error(
                    DiagnosticCode::InvalidPropertyValue,
                    DiagnosticPhase::Build,
                    format!("Declare section_normal before animating {property}"),
                )
                .with_subject(format!("{path}.{property}"))
                .with_ast_span(span)
                .with_byte_span(value_span),
            );
            return;
        }
        if self.in_always {
            if let Support::Denied(reason @ (Restriction::Spatial(_) | Restriction::AccessMode)) =
                support
            {
                self.diagnostics.push(
                    Diagnostic::warning(
                        DiagnosticCode::AlwaysWriteNotAnimatable,
                        DiagnosticPhase::Build,
                        format!(
                            "Always block writes `{property}` on `{path}` ({}); {}.",
                            info.ty,
                            reason.message()
                        ),
                    )
                    .with_subject(property)
                    .with_ast_span(span)
                    .with_byte_span(value_span),
                );
            }
            return;
        }
        let message = match support {
            Support::Denied(Restriction::Spatial(message)) => Some(message),
            _ => None,
        }
        .or_else(|| {
            if animatix_core::spatial::role_for_type(&info.ty).has_decl_only_spatial_props()
                && animatix_core::spatial::is_decl_only_spatial_prop(property)
            {
                Some("This spatial property must be specified on the declaration")
            } else if info_role == SpatialRole::HeightField
                && matches!(property, "x_domain" | "y_domain" | "resolution")
            {
                Some("SurfacePlot sampling domains and resolution are fixed at declaration")
            } else if info_role == SpatialRole::Mesh
                && matches!(property, "source" | "texture" | "unit_scale" | "node")
            {
                Some("Mesh3D source, texture, node and unit_scale are fixed at declaration")
            } else {
                value_error(&info.ty, Some(info.domain), property, value, self.symbols)
            }
        });
        if let Some(message) = message {
            self.diagnostics.push(
                Diagnostic::error(
                    DiagnosticCode::InvalidPropertyValue,
                    DiagnosticPhase::Build,
                    message,
                )
                .with_subject(format!("{path}.{property}"))
                .with_ast_span(span)
                .with_byte_span(value_span),
            );
        }
    }

    fn check_view_subfield_assignment(
        &mut self,
        space_path: &str,
        info: &Target,
        subfield: &str,
        value: &Expr,
        span: Option<Span>,
        value_span: Option<ByteSpan>,
    ) {
        let subject = format!("{space_path}.view.{subfield}");
        if animatix_core::spatial::role_for_type(&info.ty) != SpatialRole::Space {
            self.diagnostics.push(
                Diagnostic::error(
                    DiagnosticCode::InvalidPropertyValue,
                    DiagnosticPhase::Build,
                    format!("view.{subfield} requires a Space3D actor, found {}", info.ty),
                )
                .with_subject(subject)
                .with_ast_span(span)
                .with_byte_span(value_span),
            );
            return;
        }
        if !matches!(subfield, "azimuth" | "pitch" | "distance") {
            self.diagnostics.push(
                Diagnostic::error(
                    DiagnosticCode::InvalidPropertyValue,
                    DiagnosticPhase::Build,
                    format!(
                        "Space3D.view has no sub-field '{subfield}'; expected azimuth, pitch, or distance"
                    ),
                )
                .with_subject(subject)
                .with_ast_span(span)
                .with_byte_span(value_span),
            );
            return;
        }
        if let Some(vspan) = value_span
            && !self.expanded
        {
            self.types.insert(vspan.start, Type::Num);
        }
        let message = match subfield {
            "azimuth" if angle_rad(value).is_some_and(|n| !(n as f32).is_finite()) => {
                Some("Camera azimuth must be finite")
            },
            "pitch"
                if angle_rad(value).is_some_and(|n| {
                    !(n as f32).is_finite() || n.abs() > std::f64::consts::FRAC_PI_2 + 1e-6
                }) =>
            {
                Some("Camera pitch must be within -90deg..90deg (-pi/2..pi/2)")
            },
            "distance"
                if number(value).is_some_and(|n| {
                    n <= 0. || !(n as f32).is_finite() || !(n.recip() as f32).is_finite()
                }) =>
            {
                Some("Perspective distance must be positive and finite")
            },
            _ => None,
        };
        if let Some(message) = message {
            self.diagnostics.push(
                Diagnostic::error(
                    DiagnosticCode::InvalidPropertyValue,
                    DiagnosticPhase::Build,
                    message,
                )
                .with_subject(subject)
                .with_ast_span(span)
                .with_byte_span(value_span),
            );
        }
    }
    fn declaration(
        &mut self,
        label: Option<&str>,
        ty: &str,
        positional_args: &[crate::ast::PositionalArg],
        props: &[Property],
        children: &[InlineItem],
    ) {
        if !self.expanded && self.domain.is_some() && self.components.contains_key(ty) {
            let instance = label.unwrap_or("__anonymous_component");
            let stmt = Stmt::ActorDecl {
                label: instance.into(),
                ty: ty.into(),
                positional_args: positional_args.to_vec(),
                props: props.to_vec(),
                children: children.to_vec(),
                is_pub: false,
                is_anonymous: label.is_none(),
                array_index: None,
                modifiers: Vec::new(),
                span: self.span,
            };
            let mut expansion_errors = Vec::new();
            let scopes =
                std::sync::Arc::new(self.imports.map(|i| i.scopes.clone()).unwrap_or_default());
            let resolved = crate::module::expand::expand_statements_in_domain(
                &[stmt],
                &self.components,
                scopes,
                &mut expansion_errors,
                self.domain.unwrap_or_default(),
            );
            self.expanded = true;
            let start = self.diagnostics.len();
            self.diagnostics.extend(expansion_errors);
            for root in &resolved.statements {
                self.visit_stmt(root);
            }
            for error in &mut self.diagnostics[start..] {
                // Expanded bodies can originate in another file. The editor's
                // span belongs to the calling document, so highlight the instance.
                error.message = format!("{instance} ({ty}): {}", error.message);
                error.location = Diagnostic::error(error.code, error.phase, "")
                    .with_subject(instance)
                    .with_ast_span(self.span)
                    .location;
            }
            self.expanded = false;
            return;
        }
        let (resolved_props, _) = crate::positional::resolve_actor_positional_args(
            ty,
            positional_args,
            props,
            None,
            label.unwrap_or(ty),
            self.span,
            DiagnosticPhase::Build,
        );
        let (canonical_ty, normalized_props) =
            crate::positional::normalize_actor_decl_type_and_props(ty, resolved_props);
        let ty = canonical_ty.as_str();
        let props = normalized_props.as_slice();
        let old = self.domain;
        let known = animatix_core::builtins::caps_for_type(ty).is_some();
        let role = role_for_type(ty);
        let previous = label.and_then(|name| {
            if self.path.is_empty() {
                self.targets.get(name)
            } else {
                let full_path = self
                    .path
                    .iter()
                    .map(String::as_str)
                    .chain(std::iter::once(name))
                    .collect::<Vec<_>>()
                    .join(".");
                self.targets.get(&full_path)
            }
        });
        let domain = if self.path.is_empty() {
            previous.map(|p| p.domain).or(self.domain)
        } else {
            self.domain
        };
        let has_points = props.iter().any(|p| p.name == "points");
        let required: &[&str] = match (role, domain) {
            (SpatialRole::Box, _) => &["size"],
            (SpatialRole::Sphere, _) => &["radius"],
            (SpatialRole::Cylinder, _) => &["radius", "height"],
            (SpatialRole::Tube, Some(Domain::Model)) if has_points => &["radius"],
            (SpatialRole::Tube, Some(Domain::Model)) => &["func", "radius"],
            (SpatialRole::Tube, _) => &["radius"],
            (SpatialRole::Mesh, _) => &["source"],
            (SpatialRole::Curve, Some(Domain::Model)) if has_points => &[],
            (SpatialRole::HeightField, _) | (SpatialRole::Curve, Some(Domain::Model)) => &["func"],
            (SpatialRole::Line | SpatialRole::Arrow, Some(Domain::Model)) => &["from", "to"],
            _ => &[],
        };
        let first_declaration = previous.is_none();
        let has_section = previous.is_some_and(|info| info.has_section)
            || props.iter().any(|p| p.name == "section_normal");
        if !has_section
            && matches!(role, SpatialRole::Space | SpatialRole::Group)
            && let Some(p) = props.iter().find(|p| {
                matches!(p.name.as_str(), "section_offset" | "section_cap_color" | "section_hatch")
            })
        {
            self.report(
                label.unwrap_or(ty),
                &format!("Declare section_normal to use {}", p.name),
                Some(p),
            );
        }
        if first_declaration {
            for &name in required.iter().filter(|&&name| !props.iter().any(|p| p.name == name)) {
                self.report(
                    label.unwrap_or(ty),
                    &format!("{ty} requires {name} on first declaration"),
                    None,
                );
            }
        }
        if let Some(d) = domain {
            if known && let Support::Denied(reason) = Slot::root(Some(d)).accepts(ty) {
                self.report(label.unwrap_or(ty), reason.message(), props.first());
            }
            if let Some(label) = label {
                let info = Target {
                    has_section,
                    domain: d,
                    ty: ty.to_owned(),
                };
                // Full and suffix paths use the same resolution rule as World.
                for start in 0..=self.path.len() {
                    let path = self.path[start..]
                        .iter()
                        .map(String::as_str)
                        .chain(Some(label))
                        .collect::<Vec<_>>()
                        .join(".");
                    self.targets.insert(path, info.clone());
                }
            }
        }
        for p in props {
            self.record_property_type(domain, ty, &p.name, p.value_span);
            let support =
                Actor::builtin(ty, domain).supports(Operation::Property(&p.name, Access::Declare));
            let message = match support {
                Support::Denied(Restriction::Spatial(message)) if known => Some(message),
                _ => value_error(ty, domain, &p.name, &p.value, self.symbols),
            };
            if let Some(m) = message {
                self.report(label.unwrap_or(ty), m, Some(p));
            }
        }
        if let Some(label) = label {
            self.path.push(label.into());
        }
        self.domain = role.child_domain().or_else(|| known.then_some(domain).flatten());
        self.visit_declaration_children(ty, role, domain, known, props, children);
        if label.is_some() {
            self.path.pop();
        }
        self.domain = old;
    }

    fn visit_declaration_children(
        &mut self,
        ty: &str,
        role: SpatialRole,
        domain: Option<Domain>,
        known_builtin: bool,
        props: &[Property],
        children: &[InlineItem],
    ) {
        let mut seen = HashSet::new();
        let face_slots = role.face_slots();
        let content_slots = animatix_core::builtins::named_content_slots_for_type(ty);
        let has_clip_prop = props.iter().any(|p| p.name == "clip");
        let has_label_prop = props.iter().any(|p| p.name == "label");
        for child in children {
            if role.no_children() {
                self.report(ty, &format!("{ty} cannot contain children"), None);
                break;
            }
            if domain == Some(Domain::Model) && role.leaf_in_model() {
                self.report(ty, &format!("{ty} cannot contain children in model space"), None);
                break;
            }
            if !face_slots.is_empty() {
                if let InlineItem::SlotFill { slot, items, .. } = child {
                    if face_slots.contains(&slot.as_str()) && seen.insert(slot) {
                        let prev = self.domain;
                        self.domain = Some(Domain::Surface);
                        for item in items {
                            self.visit_inline_item(item);
                        }
                        self.domain = prev;
                    } else {
                        let message = if matches!(
                            role,
                            SpatialRole::Cylinder | SpatialRole::Extrude
                        ) {
                            format!(
                                "{ty} expects @top and @bottom cap slots only, at most once each"
                            )
                        } else {
                            format!("{ty} expects each named face slot at most once")
                        };
                        self.report(ty, &message, None);
                    }
                } else if role.allows_default_children_with_face_slots() {
                    self.visit_inline_item(child);
                } else {
                    let message = if role == SpatialRole::Cylinder {
                        format!("{ty} expects @top and @bottom cap slots only, at most once each")
                    } else {
                        format!("{ty} expects each named face slot at most once")
                    };
                    self.report(ty, &message, None);
                }
            } else if !content_slots.is_empty() {
                if let InlineItem::SlotFill { slot, items, .. } = child {
                    if !content_slots.contains(&slot.as_str()) {
                        let expected = content_slots
                            .iter()
                            .map(|s| format!("@{s}"))
                            .collect::<Vec<_>>()
                            .join(", ");
                        self.report(
                            ty,
                            &format!("{ty} only supports slot(s) {expected}, got '@{slot}'"),
                            None,
                        );
                    } else if !seen.insert(slot) {
                        self.report(ty, &format!("{ty} expects at most one @{slot} slot"), None);
                    } else if slot == "clip" && has_clip_prop {
                        self.report(
                            ty,
                            &format!("{ty} cannot combine `clip:` property with an `@clip` slot"),
                            None,
                        );
                    } else if slot == "label" && has_label_prop {
                        self.report(
                            ty,
                            &format!("{ty} cannot combine `label:` property with an `@label` slot"),
                            None,
                        );
                    } else if slot == "label" && items.is_empty() {
                        self.report(
                            ty,
                            &format!("{ty} @label slot must contain at least one child"),
                            None,
                        );
                    } else {
                        for item in items {
                            self.visit_inline_item(item);
                        }
                    }
                } else {
                    self.visit_inline_item(child);
                }
            } else if known_builtin
                && !self.symbols.is_some_and(|symbols| symbols.components.contains_key(ty))
                && let InlineItem::SlotFill { slot, .. } = child
            {
                self.report(ty, &format!("{ty} does not support named slot '@{slot}'"), None);
            } else {
                self.visit_inline_item(child);
            }
        }
    }
}
impl<'a> AstVisitor<'a> for Placement<'_> {
    fn visit_stmt(&mut self, stmt: &'a Stmt) {
        match stmt {
            Stmt::ActorDecl {
                label,
                ty,
                positional_args,
                props,
                children,
                span,
                ..
            } => {
                let old = self.span;
                self.span = *span;
                self.declaration(Some(label), ty, positional_args, props, children);
                self.span = old;
            },
            Stmt::Expr {
                expr: expression,
                modifiers,
                span,
            } => {
                let old = std::mem::replace(&mut self.span, *span);
                self.visit_expr(expression);
                for modifier in modifiers {
                    self.visit_modifier(modifier);
                }
                self.span = old;
            },
            Stmt::Assignment {
                target,
                property,
                op,
                value,
                span,
                value_span,
                ..
            } => {
                if self.in_always && op.is_compound() {
                    self.diagnostics.push(
                        Diagnostic::error(
                            DiagnosticCode::InvalidCompoundAssignment,
                            DiagnosticPhase::Build,
                            "Compound assignments (`+=`, `-=`, `*=`) are not allowed inside `always` blocks; use a pure expression of `t` instead.",
                        )
                        .with_subject(property.clone())
                        .with_ast_span(*span)
                        .with_byte_span(*value_span),
                    );
                }
                self.assignment(target, property, value, *span, *value_span);
            },
            Stmt::ReactiveBinding {
                target,
                property,
                value,
                span,
                value_span,
                ..
            } => {
                let old = std::mem::replace(&mut self.in_always, true);
                self.assignment(target, property, value, *span, *value_span);
                self.in_always = old;
            },
            Stmt::Always { .. } => {
                let old = std::mem::replace(&mut self.in_always, true);
                walk_stmt(self, stmt);
                self.in_always = old;
            },
            Stmt::ComponentDef(..) | Stmt::FnDecl { .. } | Stmt::Scene { .. } => {
                let previous = std::mem::take(&mut self.targets);
                let domain = self.domain;
                self.domain = if matches!(stmt, Stmt::Scene { .. }) {
                    Some(Domain::Canvas)
                } else {
                    None
                };
                walk_stmt(self, stmt);
                self.targets = previous;
                self.domain = domain;
            },
            _ => walk_stmt(self, stmt),
        }
    }
    fn visit_expr(&mut self, expr: &'a Expr) {
        if let Expr::Call(callee, args) = expr {
            self.check_action(callee, args);
        }
        walk_expr(self, expr);
    }

    fn visit_inline_item(&mut self, item: &'a InlineItem) {
        match item {
            InlineItem::Anonymous {
                ty,
                positional_args,
                props,
                children,
                ..
            } => self.declaration(None, ty, positional_args, props, children),
            InlineItem::Labeled {
                label,
                ty,
                positional_args,
                props,
                children,
                ..
            } => self.declaration(Some(label), ty, positional_args, props, children),
            _ => walk_inline_item(self, item),
        }
    }
}
