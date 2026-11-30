use std::collections::HashMap;
use std::sync::{Arc, LazyLock, Mutex};

use animatix_core::actor_query::{Access, Actor, Operation};
use animatix_core::spatial::Domain;
use animatix_syntax::typing::known_properties;

type Key = (&'static str, Option<Domain>, Access);
type Candidates = Arc<[&'static str]>;

/// Built-in candidates depend on the semantic context, which can stay fixed
/// across document revisions while the user changes a member prefix.
pub(super) fn builtin_candidates(
    actor_type: &str,
    domain: Option<Domain>,
    access: Access,
) -> Option<Candidates> {
    let (actor_type, properties) = known_properties().get_key_value(actor_type)?;
    let key = (actor_type.as_str(), domain, access);
    static CACHE: LazyLock<Mutex<HashMap<Key, Candidates>>> =
        LazyLock::new(|| Mutex::new(HashMap::new()));
    let mut cache = CACHE.lock().unwrap_or_else(|error| error.into_inner());
    Some(Arc::clone(cache.entry(key).or_insert_with(|| {
        let actor = Actor::builtin(actor_type, domain);
        properties
            .iter()
            .filter(|name| !actor.supports(Operation::Property(name, access)).is_denied())
            .map(String::as_str)
            .collect()
    })))
}
