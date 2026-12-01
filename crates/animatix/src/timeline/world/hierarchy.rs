//! Scene-graph hierarchy component.
//!
//! `children` is the single authoritative order; `parent` is a back-reference
//! kept in sync by `World`. Keeping both in one component prevents the two
//! from disagreeing.

#[cfg(feature = "serde")]
use serde::{Deserialize, Serialize};

use super::super::entity::EntityId;

/// Parent/children links for one entity.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(Serialize, Deserialize))]
pub struct SceneHierarchyComponent {
    /// Parent entity, or `None` for a root.
    pub parent: Option<EntityId>,
    /// Declaration that most recently moved this actor. Kept separately from its
    /// original declaration for chained reparent diagnostics during a build.
    #[cfg_attr(feature = "serde", serde(skip))]
    pub(crate) reparented_at: Option<Box<animatix_syntax::diagnostics::DiagnosticLocation>>,
    /// Children in authored/insertion order.
    pub children: Vec<EntityId>,
}

impl SceneHierarchyComponent {
    /// True when this entity has no parent.
    #[inline(always)]
    pub fn is_root(&self) -> bool {
        self.parent.is_none()
    }

    /// Append a child if it is not already present.
    pub fn push_child(&mut self, child: EntityId) {
        if !self.children.contains(&child) {
            self.children.push(child);
        }
    }

    /// Remove a child, preserving the order of the rest.
    pub fn remove_child(&mut self, child: EntityId) {
        self.children.retain(|existing| *existing != child);
    }
}

impl super::World {
    /// Borrow an entity's hierarchy component.
    #[inline(always)]
    pub fn hierarchy(&self, id: EntityId) -> &SceneHierarchyComponent {
        self.hierarchy.get(id)
    }

    /// Mutably borrow an entity's hierarchy component.
    #[inline(always)]
    pub fn hierarchy_mut(&mut self, id: EntityId) -> &mut SceneHierarchyComponent {
        self.hierarchy.get_mut(id)
    }

    /// Resolve a dotted path of static labels to a track key.
    ///
    /// The direct dotted label wins first (`"g.vec"` may itself be a declared
    /// actor, matching the build path's flat-key lookup). Otherwise every
    /// segment after the first is resolved as a child of the previous one and
    /// the final label is returned. `None` when the path is empty or any step
    /// does not resolve.
    ///
    /// This is the single build-time dotted-path resolver shared by action
    /// targeting ([`resolve_action_target`](crate::timeline::actions)) and
    /// assignment targeting.
    pub fn resolve_path(&self, segments: &[&str]) -> Option<String> {
        match segments {
            [] => None,
            [single] => self.tracks.contains_key(single).then(|| (*single).to_string()),
            _ => {
                let direct = segments.join(".");
                if self.tracks.contains_key(&direct) {
                    return Some(direct);
                }
                let mut current = segments[0].to_string();
                for segment in &segments[1..] {
                    let current_id = self.get_id(&current)?;
                    let mut children = self.child_labels(current_id);
                    let exact = children.find(|label| *label == *segment);
                    let next = if let Some(exact) = exact {
                        exact
                    } else {
                        // Expanded parts retain their scope-qualified track names.
                        let mut matching = self.child_labels(current_id).filter(|label| {
                            label.rsplit_once('.').is_some_and(|(_, name)| name == *segment)
                        });
                        let child = matching.next()?;
                        if matching.next().is_some() {
                            return None;
                        }
                        child
                    };
                    current = next.to_string();
                }
                Some(current)
            },
        }
    }
}
