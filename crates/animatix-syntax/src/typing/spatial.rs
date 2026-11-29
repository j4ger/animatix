use animatix_core::spatial::{Domain, SpatialRole};

use super::{HashMap, Type};

/// Read types for Line and Arrow endpoints, which depend on the declaring
/// actor's coordinate domain even when a reference is outside that domain.
#[derive(Clone, Debug, Default)]
pub(crate) struct EndpointTypes {
    exact: HashMap<String, Type>,
    suffixes: HashMap<String, Type>,
}

impl EndpointTypes {
    pub(crate) fn register(
        &mut self,
        parents: &[String],
        label: &str,
        role: SpatialRole,
        domain: Option<Domain>,
    ) {
        if !matches!(role, SpatialRole::Line | SpatialRole::Arrow) {
            return;
        }
        let ty = match domain {
            Some(Domain::Model) => Type::Vec3,
            Some(Domain::Canvas | Domain::Surface) => Type::Vec2,
            None => Type::Any,
        };
        let insert = |map: &mut HashMap<String, Type>, start| {
            let path = parents[start..]
                .iter()
                .map(String::as_str)
                .chain(Some(label))
                .collect::<Vec<_>>()
                .join(".");
            map.entry(path)
                .and_modify(|previous| {
                    if *previous != ty {
                        *previous = Type::Any;
                    }
                })
                .or_insert_with(|| ty.clone());
        };
        insert(&mut self.exact, 0);
        for start in 1..=parents.len() {
            insert(&mut self.suffixes, start);
        }
    }

    pub(super) fn get(&self, receiver: &str, property: &str) -> Option<Type> {
        if !matches!(property, "from" | "to") {
            return None;
        }
        self.exact.get(receiver).or_else(|| self.suffixes.get(receiver)).cloned()
    }
}
