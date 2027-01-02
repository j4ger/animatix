use animatix::timeline::legend::default_legend_label;
use animatix::timeline::{Value, evaluate_expr};
use animatix_core::builtins::catalog::catalog_lookup;
use animatix_core::features::FeatureMask;
use animatix_syntax::ast::{Expr, Property};

use crate::host::prepare::{AssetRequirement, error_diagnostic};

use super::{Requirements, push_unique};

impl Requirements<'_> {
    pub(super) fn text_value(&mut self, property: &Property) -> bool {
        let is_font_meta =
            matches!(property.name.as_str(), "font_family" | "font_weight" | "font_style");
        let eval_result = if let Expr::Ident(ident) = &property.value
            && matches!(property.name.as_str(), "font_weight" | "font_style")
            && animatix_core::property::descriptor(&property.name)
                .and_then(|desc| desc.authored_type.enum_variants())
                .is_some_and(|variants| variants.contains(&ident.as_str()))
            && !self.deferred_lets.contains_key(ident.as_str())
            && self.env.get(ident).is_none()
        {
            Some(Ok(Value::Str(ident.clone())))
        } else if crate::host::font_expr::references_deferred(&property.value, &self.deferred_lets)
        {
            None
        } else {
            Some(evaluate_expr(&property.value, &self.env))
        };
        let mut resolved_weight = false;
        match eval_result {
            Some(Ok(Value::Str(text))) => match property.name.as_str() {
                "font_family" => push_unique(&mut self.analysis.fonts.families, text),
                "font_style" => push_unique(&mut self.analysis.fonts.styles, text),
                "font_weight" => {
                    let weight = animatix::renderer::text::parse_font_weight(&text);
                    push_unique(&mut self.analysis.fonts.weights, weight);
                    resolved_weight = true;
                },
                _ => {
                    self.analysis.fonts.text.push_str(&text);
                    self.analysis.fonts.text.push('\n');
                },
            },
            Some(Ok(Value::Num(weight))) if property.name == "font_weight" => {
                push_unique(&mut self.analysis.fonts.weights, weight as f32);
                resolved_weight = true;
            },
            Some(Ok(_)) if is_font_meta => {
                self.analysis.fonts.dynamic = true;
            },
            Some(Err(error)) if is_font_meta => {
                tracing::debug!("dynamic font requirement '{}': {error}", property.name);
                self.analysis.fonts.dynamic = true;
            },
            None if is_font_meta => {
                tracing::debug!(
                    "dynamic font requirement '{}': references deferred binding",
                    property.name
                );
                self.analysis.fonts.dynamic = true;
            },
            Some(Ok(_)) | Some(Err(_)) | None => {
                if !crate::host::font_expr::collect_static_text(
                    &property.value,
                    &self.env,
                    &self.fluent_bindings,
                    &self.deferred_lets,
                    &mut self.analysis.fonts.text,
                ) {
                    if let Some(Err(error)) = eval_result {
                        tracing::debug!("dynamic font requirement '{}': {error}", property.name);
                    } else {
                        tracing::debug!(
                            "dynamic font requirement '{}': non-static text expression",
                            property.name
                        );
                    }
                    self.analysis.fonts.dynamic = true;
                }
            },
        }
        resolved_weight
    }

    pub(super) fn legend_value(&mut self, property: &Property, actor_label: &str) {
        match evaluate_expr(&property.value, &self.env) {
            Ok(Value::Str(text)) if text == "auto" => {
                self.legend_text.push(default_legend_label(actor_label));
            },
            Ok(Value::Str(text)) if text != "hidden" => {
                self.legend_text.push(text);
            },
            Ok(Value::Bool(true)) => {
                self.legend_text.push(default_legend_label(actor_label));
            },
            Ok(Value::Str(_) | Value::Bool(false)) => {},
            Ok(_) | Err(_) => self.dynamic_legend_text = true,
        }
    }

    pub(super) fn asset(&mut self, kind: &str, value: &Expr, label: &str) -> Option<String> {
        match evaluate_expr(value, &self.env) {
            Ok(Value::Str(url)) if !url.is_empty() => {
                if self.analysis.assets.iter().any(|asset| asset.id == url && asset.kind != kind) {
                    self.analysis.diagnostics.push(error_diagnostic(
                        "asset-kind-collision",
                        "one resource URL cannot have different decoding kinds",
                        Some(label),
                    ));
                    return None;
                }
                if !self.analysis.assets.iter().any(|asset| asset.id == url && asset.kind == kind) {
                    self.analysis.assets.push(AssetRequirement {
                        id: url.clone(),
                        url: url.clone(),
                        kind: kind.to_string(),
                    });
                }
                Some(url)
            },
            result => {
                self.analysis.diagnostics.push(error_diagnostic(
                    "dynamic-asset",
                    &format!("asset URL must be determinable before playback: {result:?}"),
                    Some(label),
                ));
                None
            },
        }
    }

    pub(super) fn transcript(&mut self, value: &Expr, label: &str) {
        if let Some(id) = self.asset("text", value, label) {
            push_unique(self.transcripts.entry(label.to_string()).or_default(), id);
        }
    }

    pub(super) fn asset_list(&mut self, kind: &str, value: &Expr, label: &str, named: bool) {
        let Ok(Value::List(items)) = evaluate_expr(value, &self.env) else {
            self.analysis.diagnostics.push(error_diagnostic(
                "dynamic-asset",
                "resource list must be determined before playback",
                Some(label),
            ));
            return;
        };
        for item in items.iter() {
            let path = match item {
                Value::Str(path) if !named => Some(path),
                Value::List(pair) if named => match pair.as_ref() {
                    [Value::Str(_), Value::Str(path)] => Some(path),
                    _ => None,
                },
                _ => None,
            };
            if let Some(path) = path {
                self.asset(kind, &Expr::Str(path.clone()), label);
            } else {
                self.analysis.diagnostics.push(error_diagnostic(
                    "invalid-resource",
                    "resource list has an invalid entry",
                    Some(label),
                ));
            }
        }
    }

    pub(super) fn caption_source(&mut self, value: &Expr) {
        match evaluate_expr(value, &self.env) {
            Ok(Value::Str(actor)) => {
                self.caption_sources.insert(actor);
            },
            result => {
                tracing::debug!("dynamic Captions source in font preparation: {result:?}");
                self.dynamic_caption_source = true;
            },
        }
    }

    /// Record any external asset, transcript, or caption-source dependency introduced
    /// by assigning or declaring `prop_name` on an actor of `ty` (or `None` when unresolved).
    /// Returns `true` if `prop_name` was handled as a resource/source binding.
    pub(super) fn resource_property(
        &mut self,
        ty: Option<&str>,
        label: &str,
        prop_name: &str,
        value: &Expr,
    ) -> bool {
        use animatix::resource_paths::{ResourceKind, resource_kind};
        let caps = ty.and_then(animatix_core::builtins::caps_for_type);
        let is_captions = caps.is_some_and(|c| c.is_captions());
        let text_kind = caps.and_then(|c| c.text);

        match resource_kind(ty, prop_name) {
            Some(ResourceKind::Transcript) => {
                self.transcript(value, label);
                true
            },
            Some(
                kind @ (ResourceKind::Image
                | ResourceKind::Svg
                | ResourceKind::Video
                | ResourceKind::Model
                | ResourceKind::SourceText),
            ) => {
                let kind = match kind {
                    ResourceKind::Image => "image",
                    ResourceKind::Svg => "svg",
                    ResourceKind::Video => "video",
                    ResourceKind::Model => "model",
                    _ => "source-text",
                };
                self.asset(kind, value, label);
                true
            },
            Some(ResourceKind::FontList) => {
                self.asset_list("font", value, label, false);
                true
            },
            Some(ResourceKind::Audio | ResourceKind::FluentResources) => true,
            None if is_captions && prop_name == "source" => {
                self.caption_source(value);
                true
            },
            None if text_kind == Some(animatix_core::caps::TextKind::Code)
                && prop_name == "diff_from" =>
            {
                self.text_value(&Property::new(prop_name.to_owned(), value.clone()));
                true
            },
            None if ty.is_none() && matches!(prop_name, "source" | "src") => {
                self.asset("image", value, label);
                true
            },
            None if ty.is_none() && prop_name == "transcript" => {
                self.transcript(value, label);
                true
            },
            None => false,
        }
    }

    pub(super) fn actor(&mut self, ty: &str, label: &str, props: &[Property]) {
        if ty == animatix_core::builtins::FLUENT_RESOURCES_TYPE {
            match animatix::timeline::FluentResourcePaths::resolve(props, &self.env) {
                Ok(paths) => {
                    self.fluent_bindings.insert(label.to_string());
                    if paths.source != paths.fallback {
                        self.asset("source-text", &Expr::Str(paths.source), label);
                    }
                    self.asset("source-text", &Expr::Str(paths.fallback), label);
                },
                Err(error) => self.analysis.diagnostics.push(error_diagnostic(
                    "messages-resource",
                    &error.to_string(),
                    Some(label),
                )),
            }
            return;
        }
        self.actors.insert(label.to_string(), ty.to_string());
        self.env
            .set(label, Value::ActorRef(animatix::timeline::ActorRef::caller(label)));
        if let Some(parent) = &self.inline_parent {
            self.children.entry(parent.clone()).or_default().insert(label.to_string());
        }
        let Some(info) = catalog_lookup(ty) else {
            if !animatix_core::builtins::is_effect(ty) {
                self.analysis.required_features |= FeatureMask::UNKNOWN.bits();
                self.analysis.diagnostics.push(error_diagnostic(
                    animatix_syntax::diagnostics::DiagnosticCode::UnknownActorType.as_str(),
                    &format!("actor type '{ty}' is unavailable in the web runtime"),
                    Some(label),
                ));
            }
            return;
        };
        self.analysis.required_features |= info.required_features.bits();
        self.has_legend_host |= info.capabilities.legend_host;
        let is_captions =
            info.child_processing == animatix_core::caps::ChildProcessingKind::Captions;
        let text_kind = info.archetype.text_kind();
        if is_captions {
            self.caption_sources.insert(label.to_string());
        }
        for prop in props {
            self.resource_property(Some(ty), label, &prop.name, &prop.value);
        }
        if text_kind == Some(animatix_core::caps::TextKind::Math) {
            push_unique(
                &mut self.analysis.fonts.families,
                animatix::renderer::text::DEFAULT_MATH_FONT_FAMILY.to_string(),
            );
        }
        if text_kind == Some(animatix_core::caps::TextKind::Code) {
            push_unique(
                &mut self.analysis.fonts.families,
                animatix::renderer::text::DEFAULT_CODE_FONT_FAMILY.to_string(),
            );
        }
        if info.capabilities.text_paths
            || info.capabilities.plot_geometry
            || info.capabilities.plot_host
            || info.capabilities.legend_host
            || info.capabilities.callout
            || is_captions
            || text_kind == Some(animatix_core::caps::TextKind::Counter)
        {
            push_unique(
                &mut self.analysis.fonts.families,
                animatix::renderer::text::DEFAULT_FONT_FAMILY.to_string(),
            );
            push_unique(&mut self.analysis.fonts.styles, "normal".to_string());
            let is_pure_text = matches!(
                text_kind,
                Some(animatix_core::caps::TextKind::Text | animatix_core::caps::TextKind::Counter)
            ) && !info.capabilities.plot_geometry
                && !info.capabilities.plot_host
                && !info.capabilities.legend_host
                && !info.capabilities.callout
                && !is_captions;
            let mut resolved_explicit_weight = false;
            for prop in props.iter().filter(|prop| is_text_property(&prop.name)) {
                resolved_explicit_weight |= self.text_value(prop);
            }
            if !is_pure_text || !resolved_explicit_weight {
                push_unique(&mut self.analysis.fonts.weights, 400.0);
            }
            if text_kind == Some(animatix_core::caps::TextKind::Counter)
                || info.capabilities.plot_host
                || info.capabilities.plot_geometry
            {
                self.analysis.fonts.text.push_str(animatix_core::builtins::NUMERIC_GLYPH_CHARS);
            }
        }
        if is_legend_candidate(&info.capabilities) {
            if let Some(prop) = props.iter().find(|prop| prop.name == "legend") {
                self.legend_value(prop, label);
            } else {
                self.legend_text.push(default_legend_label(label));
            }
        }
    }
}

pub(super) fn is_text_property(name: &str) -> bool {
    animatix_core::property::is_font_closure_property(name)
}

pub(super) fn is_legend_candidate(
    capabilities: &animatix_core::caps::PrimitiveCapabilities,
) -> bool {
    capabilities.is_shape || capabilities.plot_geometry
}
