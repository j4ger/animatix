//! Build structured Web API reference JSON (`web/app/src/generated/api-reference.json`)
//! directly from `animatix-core` descriptors and resolved property groups.

use animatix_core::builtins::{ACTOR_ALIASES, CATALOG, EFFECT_ALIASES, EFFECTS, callable};
use animatix_core::callable::{CallablePhase, DefaultValue};
use animatix_core::caps::ActorCategory;
use animatix_core::effect::{EffectParamKind, EffectParamUnit, EffectParamValue};
use serde::Serialize;

use super::properties::{ResolvedPropertyGroup, actor_placement_domains, spatial_children_summary};

#[derive(Serialize)]
pub struct ApiReferenceExport {
    pub schema_version: u32,
    pub actors: Vec<ActorExport>,
    pub aliases: Vec<ActorAliasExport>,
    pub effects: Vec<EffectExport>,
    pub callables: Vec<CallableExport>,
    pub property_groups: Vec<PropertyGroupExport>,
}

#[derive(Serialize)]
pub struct ActorExport {
    pub type_name: String,
    pub display_name: String,
    pub category: &'static str,
    pub category_label: &'static str,
    pub doc: String,
    pub default_stub: Option<String>,
    pub positional_keys: Vec<String>,
    pub value_prop: Option<String>,
    pub placement: Vec<&'static str>,
    pub children: String,
    pub own_properties: Vec<String>,
    pub advanced: bool,
}

#[derive(Serialize)]
pub struct ActorAliasExport {
    pub alias_name: String,
    pub target_type: String,
    pub doc: String,
    pub default_stub: Option<String>,
    pub positional_keys: Vec<String>,
    pub value_prop: Option<String>,
}

#[derive(Serialize)]
pub struct EffectExport {
    pub type_name: String,
    pub display_name: String,
    pub aliases: Vec<String>,
    pub params: Vec<EffectParamExport>,
}

#[derive(Serialize)]
pub struct EffectParamExport {
    pub name: String,
    pub kind: String,
    pub unit: &'static str,
    pub identity: String,
}

#[derive(Serialize)]
pub struct CallableExport {
    pub name: String,
    pub qualified_name: String,
    pub category: String,
    pub phase: &'static str,
    pub help: String,
    pub return_type: String,
    pub params: Vec<CallableParamExport>,
}

#[derive(Serialize)]
pub struct CallableParamExport {
    pub name: String,
    pub ty: String,
    pub optional: bool,
    pub variadic: bool,
    pub default: Option<String>,
    pub help: String,
}

#[derive(Serialize)]
pub struct PropertyGroupExport {
    pub id: String,
    pub label: String,
    pub properties: Vec<PropertyRowExport>,
}

#[derive(Serialize)]
pub struct PropertyRowExport {
    pub name: String,
    pub authored_type: String,
    pub runtime_kind: String,
    pub animated: bool,
    pub assignable: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub no_frame_override: bool,
    pub actors: Vec<String>,
}

pub fn render_web_reference_json(groups: &[ResolvedPropertyGroup]) -> Result<String, String> {
    let export = build_export(groups);
    let mut json = serde_json::to_string_pretty(&export)
        .map_err(|err| format!("failed to serialize API reference JSON: {err}"))?;
    json.push('\n');
    Ok(json)
}

pub fn build_export(groups: &[ResolvedPropertyGroup]) -> ApiReferenceExport {
    let actors = CATALOG
        .iter()
        .map(|primitive| {
            let ty = primitive.type_name.as_ref();
            ActorExport {
                type_name: ty.to_owned(),
                display_name: primitive.display_name.as_ref().to_owned(),
                category: category_id(primitive.category),
                category_label: primitive.category.label(),
                doc: primitive.doc.to_owned(),
                default_stub: primitive.default_stub.map(str::to_owned),
                positional_keys: primitive
                    .positional_keys
                    .iter()
                    .map(|s| (*s).to_owned())
                    .collect(),
                value_prop: primitive.value_prop.map(str::to_owned),
                placement: actor_placement_domains(ty),
                children: spatial_children_summary(primitive.spatial, false),
                own_properties: primitive.own_properties.iter().map(|s| (*s).to_owned()).collect(),
                advanced: primitive.advanced,
            }
        })
        .collect();

    let aliases = ACTOR_ALIASES
        .iter()
        .map(|alias| ActorAliasExport {
            alias_name: alias.alias_name.to_owned(),
            target_type: alias.target_type.to_owned(),
            doc: alias.doc.to_owned(),
            default_stub: alias.default_stub.map(str::to_owned),
            positional_keys: alias.positional_keys.iter().map(|s| (*s).to_owned()).collect(),
            value_prop: alias.value_prop.map(str::to_owned),
        })
        .collect();

    let effects = EFFECTS
        .iter()
        .map(|effect| {
            let ty = effect.type_name();
            let effect_aliases = EFFECT_ALIASES
                .iter()
                .filter(|alias| alias.effect.type_name() == ty)
                .map(|alias| alias.type_name.to_owned())
                .collect();
            let params = effect
                .params()
                .iter()
                .map(|param| EffectParamExport {
                    name: param.name.as_ref().to_owned(),
                    kind: match param.enum_variants {
                        Some(variants) => format!("Enum({})", variants.join(", ")),
                        None => effect_param_kind(param.kind).to_owned(),
                    },
                    unit: effect_param_unit(param.unit),
                    identity: match (param.enum_variants, param.identity) {
                        (Some(variants), EffectParamValue::U32(idx)) => variants
                            .get(idx as usize)
                            .copied()
                            .map(str::to_owned)
                            .unwrap_or_else(|| format_effect_param_value(param.identity)),
                        _ => format_effect_param_value(param.identity),
                    },
                })
                .collect();
            EffectExport {
                type_name: ty.to_owned(),
                display_name: effect.display_name().to_owned(),
                aliases: effect_aliases,
                params,
            }
        })
        .collect();

    let callables = callable::callables()
        .iter()
        .map(|desc| CallableExport {
            name: desc.name.clone(),
            qualified_name: desc.qualified_name(),
            category: desc.category.clone(),
            phase: match desc.phase {
                CallablePhase::Build => "build",
                CallablePhase::BuildAndFrame => "frame",
            },
            help: desc.help.clone(),
            return_type: desc.return_type.to_string(),
            params: desc
                .params
                .iter()
                .map(|param| CallableParamExport {
                    name: param.name.clone(),
                    ty: param.ty.to_string(),
                    optional: param.optional,
                    variadic: param.variadic,
                    default: param.default.as_ref().map(format_default_value),
                    help: param.help.clone(),
                })
                .collect(),
        })
        .collect();

    let property_groups = groups
        .iter()
        .map(|group| PropertyGroupExport {
            id: group.id.clone(),
            label: property_group_label(&group.id),
            properties: group
                .rows
                .iter()
                .map(|row| PropertyRowExport {
                    name: row.name.clone(),
                    authored_type: row.authored_type.clone(),
                    runtime_kind: row.runtime_kind.clone(),
                    animated: row.animated,
                    assignable: row.assignable,
                    no_frame_override: row.no_frame_override,
                    actors: row.actors.clone(),
                })
                .collect(),
        })
        .collect();

    ApiReferenceExport {
        schema_version: 1,
        actors,
        aliases,
        effects,
        callables,
        property_groups,
    }
}

fn category_id(category: ActorCategory) -> &'static str {
    match category {
        ActorCategory::Shape => "shape",
        ActorCategory::Text => "text",
        ActorCategory::Media => "media",
        ActorCategory::Plot => "plot",
        ActorCategory::Container => "container",
        ActorCategory::Annotation => "annotation",
    }
}

fn effect_param_kind(kind: EffectParamKind) -> &'static str {
    match kind {
        EffectParamKind::F32 => "Num",
        EffectParamKind::U32 => "Int",
        EffectParamKind::Vec2 => "Vec2",
        EffectParamKind::Vec4 => "Vec4",
        EffectParamKind::Bool => "Bool",
    }
}

fn effect_param_unit(unit: EffectParamUnit) -> &'static str {
    match unit {
        EffectParamUnit::Normalized => "normalized",
        EffectParamUnit::Pixel => "px",
    }
}

fn format_effect_param_value(value: EffectParamValue) -> String {
    match value {
        EffectParamValue::F32(v) => format_number(v as f64),
        EffectParamValue::U32(v) => v.to_string(),
        EffectParamValue::Bool(v) => v.to_string(),
        EffectParamValue::Vec2([x, y]) => {
            format!("({}, {})", format_number(x as f64), format_number(y as f64))
        },
        EffectParamValue::Vec4([x, y, z, w]) => format!(
            "({}, {}, {}, {})",
            format_number(x as f64),
            format_number(y as f64),
            format_number(z as f64),
            format_number(w as f64)
        ),
    }
}

fn format_default_value(value: &DefaultValue) -> String {
    match value {
        DefaultValue::Num(v) => format_number(*v),
        DefaultValue::Bool(v) => v.to_string(),
        DefaultValue::Str(s) => format!("{s:?}"),
        DefaultValue::Duration(secs) => {
            if *secs > 0.0 && *secs < 1.0 && (secs * 1000.0).fract().abs() < 1e-6 {
                format!("{}ms", (secs * 1000.0).round() as i64)
            } else {
                format!("{}s", format_number(*secs))
            }
        },
        DefaultValue::Ident(ident) => ident.clone(),
    }
}

fn format_number(value: f64) -> String {
    if value == 0.0 {
        return "0".to_owned();
    }
    if value.fract().abs() < 1e-6 {
        format!("{}", value.round() as i64)
    } else {
        let formatted = format!("{value:.4}");
        formatted.trim_end_matches('0').trim_end_matches('.').to_owned()
    }
}

fn property_group_label(id: &str) -> String {
    match id {
        "legend-participation" => "Legend Participation".to_owned(),
        "legend-primitive" => "Legend Primitive".to_owned(),
        "geometry" => "Geometry & Layout".to_owned(),
        "style" => "Style & Appearance".to_owned(),
        "filter" => "Filter".to_owned(),
        "shape-specific" => "Shape-Specific".to_owned(),
        "text-math-code" => "Text, Math & Code".to_owned(),
        "split-text" => "Split Text".to_owned(),
        "captions-and-cues" => "Captions & Cues".to_owned(),
        "counter" => "Counter".to_owned(),
        "math-highlights" => "Math Highlights".to_owned(),
        "text-metrics-internal" => "Text Metrics (Internal)".to_owned(),
        "retired-descriptors" => "Retired Descriptors".to_owned(),
        "media" => "Media & Snapshot".to_owned(),
        "particles" => "Particles".to_owned(),
        "plotting" => "Plotting & Graphs".to_owned(),
        "containers" => "Containers & Stage".to_owned(),
        "3d-material" => "3D Material & Section".to_owned(),
        "3d-lighting" => "3D Lighting & Atmosphere".to_owned(),
        "scene" => "Scene & Camera".to_owned(),
        other => other
            .split('-')
            .map(|part| {
                let mut chars = part.chars();
                match chars.next() {
                    Some(first) => first.to_uppercase().collect::<String>() + chars.as_str(),
                    None => String::new(),
                }
            })
            .collect::<Vec<_>>()
            .join(" "),
    }
}
