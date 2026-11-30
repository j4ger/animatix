/// The compiled label is unique within a scene and survives recompilation,
/// unlike the entity slot. Standalone scenes have no scene name.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(crate) struct ActorTarget {
    pub scene: Option<String>,
    pub label: String,
}

impl ActorTarget {
    pub fn new(scene: Option<&str>, label: &str) -> Self {
        Self {
            scene: scene.map(str::to_owned),
            label: label.to_owned(),
        }
    }

    pub fn display_name(&self) -> String {
        self.scene
            .as_ref()
            .map_or_else(|| self.label.clone(), |scene| format!("{scene} / {}", self.label))
    }
}

#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub(crate) struct ActorSelection(Vec<ActorTarget>);

impl ActorSelection {
    pub fn apply(&mut self, targets: impl IntoIterator<Item = ActorTarget>, multi: bool) {
        if !multi {
            self.clear();
        }
        // Input order is paint order for a marquee; the last addition is primary.
        let mut seen = std::collections::HashSet::new();
        for target in targets {
            if !seen.insert(target.clone()) {
                continue;
            }
            if multi && let Some(index) = self.0.iter().position(|item| item == &target) {
                self.0.remove(index);
            } else {
                self.0.push(target);
            }
        }
    }

    pub fn pick(&mut self, target: ActorTarget, multi: bool) {
        self.apply([target], multi);
    }

    pub fn contains(&self, scene: Option<&str>, label: &str) -> bool {
        self.0
            .iter()
            .any(|target| target.scene.as_deref() == scene && target.label == label)
    }

    pub fn in_scene<'a>(&'a self, scene: Option<&'a str>) -> impl Iterator<Item = &'a str> {
        self.0.iter().rev().filter_map(move |target| {
            (target.scene.as_deref() == scene).then_some(target.label.as_str())
        })
    }

    pub fn iter(&self) -> impl Iterator<Item = &ActorTarget> {
        self.0.iter().rev()
    }

    pub fn primary(&self) -> Option<&ActorTarget> {
        self.0.last()
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    pub fn len(&self) -> usize {
        self.0.len()
    }

    pub fn clear(&mut self) {
        self.0.clear();
    }

    pub fn retain(&mut self, keep: impl FnMut(&ActorTarget) -> bool) {
        self.0.retain(keep);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn same_label_in_two_scenes_has_distinct_identity_and_predictable_primary() {
        let mut selected = ActorSelection::default();
        let first = ActorTarget::new(Some("First"), "hero");
        let second = ActorTarget::new(Some("Second"), "hero");
        selected.pick(first.clone(), false);
        selected.apply([second.clone(), second.clone()], true);
        assert_eq!(selected.len(), 2);
        assert_eq!(selected.primary(), Some(&second));
        assert!(selected.contains(Some("First"), "hero"));
        assert!(!selected.contains(None, "hero"));
        selected.pick(second, true);
        assert_eq!(selected.primary(), Some(&first));
    }
}
