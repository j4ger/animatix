//! Property reference tables (`docs/properties.md`) and spatial placement table
//! (`docs/primitives.md`) generated from `animatix-core`, `animatix-syntax`, and `animatix`.

use std::collections::{BTreeMap, HashMap, HashSet};

use animatix::timeline::PropertySchema;
use animatix::timeline::property_registry::{PROPERTY_REGISTRY, PropertyFlags, ValueType};
use animatix_core::actor_query::{Slot, Support};
use animatix_core::property::{DOC_GROUPS, PROPERTY_DESCRIPTORS};
use animatix_core::spatial::{Domain, SpatialRole};
use animatix_syntax::schema::{PropertySpec, property_specs};

pub struct Group {
    pub id: String,
    pub properties: Vec<String>,
}

/// One resolved property row shared by Markdown tables and Web JSON export.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ResolvedPropertyRow {
    pub name: String,
    pub authored_type: String,
    pub runtime_kind: String,
    pub animated: bool,
    pub assignable: bool,
    pub no_frame_override: bool,
    pub actors: Vec<String>,
}

/// One resolved property group with all expanded rows.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ResolvedPropertyGroup {
    pub id: String,
    pub rows: Vec<ResolvedPropertyRow>,
}

pub fn load_validated_groups() -> Result<Vec<ResolvedPropertyGroup>, String> {
    let groups = groups_from_descriptors()?;
    let specs = property_specs();
    let specs_by_name = index_specs(&specs)?;
    let runtime_by_name = index_runtime_schema()?;
    validate_group_coverage(&groups, &specs_by_name, &runtime_by_name)?;
    groups
        .iter()
        .map(|group| {
            let rows = resolve_group_rows(group, &specs_by_name, &runtime_by_name)?;
            Ok(ResolvedPropertyGroup {
                id: group.id.clone(),
                rows,
            })
        })
        .collect()
}

pub fn groups_from_descriptors() -> Result<Vec<Group>, String> {
    let mut by_id: HashMap<&'static str, Vec<String>> = HashMap::with_capacity(DOC_GROUPS.len());
    for &id in DOC_GROUPS {
        if id.is_empty()
            || !id
                .bytes()
                .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'-')
        {
            return Err(format!("invalid property group id `{id}`"));
        }
        if by_id.insert(id, Vec::new()).is_some() {
            return Err(format!("duplicate property group id `{id}`"));
        }
    }
    for desc in PROPERTY_DESCRIPTORS {
        let Some(props) = by_id.get_mut(desc.doc_group) else {
            return Err(format!(
                "descriptor `{}` references unknown doc_group `{}`",
                desc.name, desc.doc_group
            ));
        };
        props.push(desc.name.to_owned());
    }
    let mut groups = Vec::with_capacity(DOC_GROUPS.len());
    for &id in DOC_GROUPS {
        let properties = by_id.remove(id).expect("group inserted above");
        if properties.is_empty() {
            return Err(format!("group `{id}` has no properties"));
        }
        groups.push(Group {
            id: id.to_owned(),
            properties,
        });
    }
    Ok(groups)
}

pub fn index_specs(specs: &[PropertySpec]) -> Result<HashMap<&'static str, &PropertySpec>, String> {
    let mut by_name = HashMap::with_capacity(specs.len());
    for spec in specs {
        if by_name.insert(spec.name, spec).is_some() {
            return Err(format!("duplicate property spec `{}`", spec.name));
        }
    }
    Ok(by_name)
}

pub fn index_runtime_schema() -> Result<HashMap<&'static str, &'static PropertySchema>, String> {
    let mut by_name = HashMap::with_capacity(PROPERTY_REGISTRY.len());
    for schema in PROPERTY_REGISTRY.iter() {
        if by_name.insert(schema.name, schema).is_some() {
            return Err(format!("duplicate runtime property `{}`", schema.name));
        }
    }
    Ok(by_name)
}

pub fn validate_group_coverage(
    groups: &[Group],
    specs: &HashMap<&'static str, &PropertySpec>,
    runtime: &HashMap<&'static str, &'static PropertySchema>,
) -> Result<(), String> {
    let mut seen = HashSet::new();
    for group in groups {
        for name in &group.properties {
            if !seen.insert(name.as_str()) {
                return Err(format!("property `{name}` appears in more than one group"));
            }
            let Some(spec) = specs.get(name.as_str()) else {
                return Err(format!("unknown property `{name}` in group `{}`", group.id));
            };
            if !runtime.contains_key(name.as_str()) && !declaration_only(spec) {
                return Err(format!("property `{name}` has no runtime binding"));
            }
        }
    }
    if seen.len() != specs.len() {
        let missing: Vec<_> = specs.keys().filter(|name| !seen.contains(**name)).copied().collect();
        return Err(format!("property groups omit descriptors: {missing:?}"));
    }
    if let Some(name) = runtime.keys().find(|name| !specs.contains_key(*name)) {
        return Err(format!("runtime property `{name}` has no descriptor"));
    }
    Ok(())
}

// The engine separately pins the exact list of intentionally unbound descriptors.
// A property with any runtime flags must still have an entry in the registry.
fn declaration_only(spec: &PropertySpec) -> bool {
    PROPERTY_DESCRIPTORS[spec.id.0 as usize].flags == PropertyFlags::empty()
}

pub fn resolve_group_rows(
    group: &Group,
    specs: &HashMap<&'static str, &PropertySpec>,
    runtime: &HashMap<&'static str, &'static PropertySchema>,
) -> Result<Vec<ResolvedPropertyRow>, String> {
    let mut rows = Vec::new();
    for name in &group.properties {
        let spec = specs
            .get(name.as_str())
            .ok_or_else(|| format!("missing property spec `{name}`"))?;
        let Some(schema) = runtime.get(name.as_str()) else {
            if !declaration_only(spec) {
                return Err(format!("missing runtime schema `{name}`"));
            }
            rows.push(ResolvedPropertyRow {
                name: name.clone(),
                authored_type: spec.ty.to_string(),
                runtime_kind: "BuildTimeOnly".to_owned(),
                animated: false,
                assignable: false,
                no_frame_override: false,
                actors: spec.actor_types.iter().map(|actor| (*actor).to_owned()).collect(),
            });
            continue;
        };
        let default_kinds = (
            spec.ty.to_string(),
            format_runtime_kind(schema.value_type),
            schema.value_type == ValueType::BuildTimeOnly,
        );
        let mut actors_by_kind = BTreeMap::new();
        for &actor in spec.actor_types.iter() {
            let runtime_kind = schema.value_type_for_actor(actor);
            let source_type = if name == "role" {
                spec.ty.clone()
            } else {
                animatix_syntax::typing::property_type(actor, name)
                    .ok_or_else(|| format!("missing property type for {actor}.{name}"))?
            };
            let kinds = (
                source_type.to_string(),
                format_runtime_kind(runtime_kind),
                runtime_kind == ValueType::BuildTimeOnly,
            );
            actors_by_kind.entry(kinds).or_insert_with(Vec::new).push(actor.to_owned());
        }
        if actors_by_kind.is_empty() {
            actors_by_kind.insert(default_kinds, Vec::new());
        }
        for ((authored_type, runtime_kind, build_only), actors) in actors_by_kind {
            let animated = !build_only && schema.flags.contains(PropertyFlags::ANIMATED);
            rows.push(ResolvedPropertyRow {
                name: name.clone(),
                authored_type,
                runtime_kind,
                animated,
                assignable: !build_only && schema.flags.contains(PropertyFlags::ASSIGNABLE),
                no_frame_override: animated
                    && schema.flags.contains(PropertyFlags::NO_FRAME_OVERRIDE),
                actors,
            });
        }
    }
    Ok(rows)
}

pub fn render_tables(doc: &str, groups: &[ResolvedPropertyGroup]) -> Result<String, String> {
    let marker_prefix = "<!-- generated-property-table:";
    let marker_count = doc.matches(marker_prefix).count();
    let expected_marker_count = groups.len() * 2;
    if marker_count != expected_marker_count {
        return Err(format!(
            "expected {} marker pairs ({} total markers), found {marker_count}",
            groups.len(),
            expected_marker_count
        ));
    }

    let mut rendered = doc.to_owned();
    for group in groups {
        let start_marker = format!("<!-- generated-property-table:{}:start -->", group.id);
        let end_marker = format!("<!-- generated-property-table:{}:end -->", group.id);
        if rendered.matches(&start_marker).count() != 1
            || rendered.matches(&end_marker).count() != 1
        {
            return Err(format!("expected one marker pair for group `{}`", group.id));
        }
        let start = rendered.find(&start_marker).expect("count checked") + start_marker.len();
        let end = rendered
            .find(&end_marker)
            .filter(|end| *end > start)
            .ok_or_else(|| format!("end marker precedes start for group `{}`", group.id))?;
        let table = render_group_table(&group.rows);
        rendered.replace_range(start..end, &format!("\n{table}\n"));
    }
    Ok(rendered)
}

pub fn render_group_table(rows_data: &[ResolvedPropertyRow]) -> String {
    let mut rows = vec![
        "| Property | Type | Runtime kind | Animated | Assignable | Applies to |".to_owned(),
        "|----------|------|--------------|----------|------------|------------|".to_owned(),
    ];
    for row in rows_data {
        let actors = if row.actors.is_empty() {
            "—".to_owned()
        } else {
            row.actors
                .iter()
                .map(|actor| markdown_code(actor))
                .collect::<Vec<_>>()
                .join(", ")
        };
        rows.push(format!(
            "| {} | {} | {} | {} | {} | {} |",
            markdown_code(&row.name),
            markdown_code(&row.authored_type),
            markdown_code(&row.runtime_kind),
            flag_cell(row.animated),
            flag_cell(row.assignable),
            actors
        ));
    }
    rows.join("\n")
}

pub fn actor_placement_domains(type_name: &str) -> Vec<&'static str> {
    [Domain::Canvas, Domain::Model, Domain::Surface]
        .into_iter()
        .filter(|domain| Slot::root(Some(*domain)).accepts(type_name) == Support::Allowed)
        .map(domain_name)
        .collect()
}

pub fn actor_children_summary(type_name: &str, role: SpatialRole, markdown: bool) -> String {
    let format_slot = |name: &str| {
        if markdown {
            format!("`@{name}`")
        } else {
            format!("@{name}")
        }
    };
    let face_slots = role.face_slots();
    if !face_slots.is_empty() {
        let names = face_slots.iter().map(|name| format_slot(name)).collect::<Vec<_>>().join(", ");
        if role.allows_default_children_with_face_slots() {
            return format!("Default, {names} → Surface");
        }
        return format!("{names} → Surface");
    }
    let named_slots = animatix_core::builtins::named_content_slots_for_type(type_name);
    if !named_slots.is_empty() {
        let names = named_slots.iter().map(|name| format_slot(name)).collect::<Vec<_>>().join(", ");
        let allows_default = matches!(role, SpatialRole::Group | SpatialRole::Boolean)
            || animatix_core::builtins::caps_for_type(type_name)
                .is_some_and(|caps| caps.is_container);
        if allows_default {
            return format!("Default, {names}");
        }
        return names;
    }
    if let Some(domain) = role.child_domain() {
        format!("Default → {}", domain_name(domain))
    } else if matches!(role, SpatialRole::Group | SpatialRole::Boolean) {
        "Default → inherits placement".into()
    } else if role == SpatialRole::Mesh {
        "Default → Model".into()
    } else if role.no_children() {
        "No child slots".into()
    } else if role.leaf_in_model() {
        "No child slots in Model".into()
    } else {
        "—".into()
    }
}

pub fn render_spatial_table(doc: &str) -> Result<String, String> {
    let (_, body) = doc
        .split_once("<!-- generated-spatial-table:start -->")
        .ok_or_else(|| "missing spatial table start marker".to_owned())?;
    let (previous, _) = body
        .split_once("<!-- generated-spatial-table:end -->")
        .ok_or_else(|| "missing spatial table end marker".to_owned())?;
    let mut rows = vec![
        "| Actor | Placement | Child coordinates |".to_owned(),
        "|-------|-----------|-------------------|".to_owned(),
    ];
    for primitive in animatix_core::builtins::CATALOG {
        let Some(ty) = primitive.static_type_name() else {
            continue;
        };
        if primitive.spatial == SpatialRole::Planar
            && ty != "Text"
            && animatix_core::builtins::named_content_slots_for_type(ty).is_empty()
        {
            continue;
        }
        let placement = actor_placement_domains(ty).join(", ");
        let children = actor_children_summary(ty, primitive.spatial, true);
        rows.push(format!("| `{ty}` | {placement} | {children} |"));
    }
    let start = doc.len() - body.len();
    let mut out = doc.to_owned();
    out.replace_range(start..start + previous.len(), &format!("\n{}\n", rows.join("\n")));
    Ok(out)
}

fn domain_name(domain: Domain) -> &'static str {
    match domain {
        Domain::Canvas => "Canvas",
        Domain::Model => "Model",
        Domain::Surface => "Surface",
    }
}

fn flag_cell(enabled: bool) -> &'static str {
    if enabled { "✓" } else { "—" }
}

fn markdown_code(value: &str) -> String {
    format!("`{}`", escape_cell(value))
}

fn escape_cell(value: &str) -> String {
    value
        .replace('\\', "\\\\")
        .replace('|', "\\|")
        .replace('`', "\\`")
        .replace(['\n', '\r'], " ")
}

fn format_runtime_kind(value_type: ValueType) -> String {
    match value_type {
        ValueType::F32 => "F32".to_owned(),
        ValueType::U32 => "U32".to_owned(),
        ValueType::Vec2 => "Vec2".to_owned(),
        ValueType::Vec3 => "Vec3".to_owned(),
        ValueType::Vec4 => "Vec4".to_owned(),
        ValueType::Color => "Color".to_owned(),
        ValueType::String => "String".to_owned(),
        ValueType::Bool => "Bool".to_owned(),
        ValueType::ShapeType => "ShapeType".to_owned(),
        ValueType::PlacementMode => "PlacementMode".to_owned(),
        ValueType::SceneAnchor => "SceneAnchor".to_owned(),
        ValueType::PositionBinding => "PositionBinding".to_owned(),
        ValueType::MorphOptions => "MorphOptions".to_owned(),
        ValueType::CalloutPlace => "CalloutPlace".to_owned(),
        ValueType::PointList => "PointList".to_owned(),
        ValueType::F32List => "F32List".to_owned(),
        ValueType::Gradient => "Gradient".to_owned(),
        ValueType::CommandList => "CommandList".to_owned(),
        ValueType::Transform => "Transform".to_owned(),
        ValueType::BuildTimeOnly => "BuildTimeOnly".to_owned(),
        ValueType::Union(types) => format!(
            "Union<{}>",
            types
                .iter()
                .map(|kind| format_runtime_kind(*kind))
                .collect::<Vec<_>>()
                .join(" | ")
        ),
        ValueType::Sum(variants) => format!(
            "Sum<{}>",
            variants
                .iter()
                .map(|variant| {
                    format!("{}: {}", variant.name, format_runtime_kind(variant.value_type))
                })
                .collect::<Vec<_>>()
                .join(", ")
        ),
        ValueType::Enum(choices) => format!("Enum<{}>", choices.join(", ")),
    }
}
