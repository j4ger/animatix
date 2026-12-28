use std::collections::HashMap;
use std::sync::{Arc, LazyLock, RwLock};

use animatix_core::actor_query::{Access, Actor, Operation};
use animatix_core::spatial::Domain;
use animatix_syntax::typing::known_properties;

use super::properties::property_documentation;
use super::{CompletionDetail, CompletionItem, CompletionKind};

type Key = (&'static str, Option<Domain>, Access);
type Candidates = Arc<[&'static str]>;
type Items = Arc<[CompletionItem]>;

/// Built-in candidates depend on the semantic context, which can stay fixed
/// across document revisions while the user changes a member prefix.
pub(super) fn builtin_candidates(
    actor_type: &str,
    domain: Option<Domain>,
    access: Access,
) -> Option<Candidates> {
    let (actor_type, properties) = known_properties().get_key_value(actor_type)?;
    let key = (actor_type.as_str(), domain, access);
    static CACHE: LazyLock<RwLock<HashMap<Key, Candidates>>> =
        LazyLock::new(|| RwLock::new(HashMap::new()));
    if let Some(cached) = CACHE.read().unwrap_or_else(|e| e.into_inner()).get(&key) {
        return Some(Arc::clone(cached));
    }
    let actor = Actor::builtin(actor_type, domain);
    let computed: Candidates = properties
        .iter()
        .filter(|name| !actor.supports(Operation::Property(name, access)).is_denied())
        .map(String::as_str)
        .collect();
    let mut cache = CACHE.write().unwrap_or_else(|e| e.into_inner());
    Some(Arc::clone(cache.entry(key).or_insert(computed)))
}

/// Pre-built declaration-form `CompletionItem`s for a built-in actor type
/// (`insert_text: "prop: "`), cached per `(actor_type, domain, access)`.
pub(super) fn builtin_property_items(
    actor_type: &str,
    domain: Option<Domain>,
    access: Access,
) -> Option<Items> {
    let (actor_type, _) = known_properties().get_key_value(actor_type)?;
    let key = (actor_type.as_str(), domain, access);
    static CACHE: LazyLock<RwLock<HashMap<Key, Items>>> =
        LazyLock::new(|| RwLock::new(HashMap::new()));
    if let Some(cached) = CACHE.read().unwrap_or_else(|e| e.into_inner()).get(&key) {
        return Some(Arc::clone(cached));
    }
    let candidates = builtin_candidates(actor_type, domain, access)?;
    let computed: Items = candidates
        .iter()
        .map(|&prop| build_builtin_property_item(actor_type, prop, domain, false))
        .collect();
    let mut cache = CACHE.write().unwrap_or_else(|e| e.into_inner());
    Some(Arc::clone(cache.entry(key).or_insert(computed)))
}

/// Pre-built member-access `CompletionItem`s for a built-in actor type
/// (`insert_text: "prop"`, spatial type detail applied), cached per
/// `(actor_type, domain, access)`.
pub(super) fn builtin_member_property_items(
    actor_type: &str,
    domain: Option<Domain>,
    access: Access,
) -> Option<Items> {
    let (actor_type, _) = known_properties().get_key_value(actor_type)?;
    let key = (actor_type.as_str(), domain, access);
    static CACHE: LazyLock<RwLock<HashMap<Key, Items>>> =
        LazyLock::new(|| RwLock::new(HashMap::new()));
    if let Some(cached) = CACHE.read().unwrap_or_else(|e| e.into_inner()).get(&key) {
        return Some(Arc::clone(cached));
    }
    let candidates = builtin_candidates(actor_type, domain, access)?;
    let computed: Items = candidates
        .iter()
        .map(|&prop| build_builtin_property_item(actor_type, prop, domain, true))
        .collect();
    let mut cache = CACHE.write().unwrap_or_else(|e| e.into_inner());
    Some(Arc::clone(cache.entry(key).or_insert(computed)))
}

fn build_builtin_property_item(
    ty: &str,
    prop: &str,
    domain: Option<Domain>,
    member_form: bool,
) -> CompletionItem {
    let mut detail = format!("Property of {ty}");
    if domain.is_none() && matches!(prop, "xyz" | "rotate_deg") {
        detail.push_str(" · model coordinates");
    }
    if member_form
        && let Some(spatial_ty) =
            domain.and_then(|d| animatix_syntax::typing::spatial_property_type(d, ty, prop))
    {
        detail = spatial_ty.to_string();
    }
    let doc = if animatix_core::spatial::role_for_type(ty)
        == animatix_core::spatial::SpatialRole::Box
        && prop == "size"
    {
        Some("Full dimensions (width, depth, height) in model units".into())
    } else {
        property_documentation(prop).map(str::to_string)
    };
    CompletionItem {
        label: prop.to_owned(),
        kind: CompletionKind::Property,
        detail: Some(detail),
        detail_message: Some(CompletionDetail::Property(ty.to_owned())),
        documentation: doc,
        insert_text: Some(if member_form {
            prop.to_owned()
        } else {
            format!("{prop}: ")
        }),
    }
}
