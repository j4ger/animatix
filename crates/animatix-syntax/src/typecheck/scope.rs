//! Scoped undo journal for type-checker bindings.

use super::TypeEnv;

/// Undo entries for bindings introduced by one scoped statement walk. Logging
/// previous values lets a block restore exactly what it changed instead of
/// cloning every symbol map per keyframe/stagger/match body.
#[derive(Default)]
pub(super) struct ScopeJournal {
    pub(super) aliases: Vec<(String, Option<String>)>,
    pub(super) callables: Vec<(String, Option<animatix_core::callable::CallableDescriptor>)>,
    pub(super) locals: Vec<(String, bool)>,
    pub(super) readonlys: Vec<(String, bool)>,
}

impl TypeEnv<'_> {
    pub(super) fn begin_scope(&mut self) {
        self.journals.push(ScopeJournal::default());
    }

    pub(super) fn end_scope(&mut self) {
        let Some(journal) = self.journals.pop() else {
            return;
        };
        for (name, previous) in journal.aliases.into_iter().rev() {
            match previous {
                Some(value) => {
                    self.function_aliases.insert(name, value);
                },
                None => {
                    self.function_aliases.remove(&name);
                },
            }
        }
        for (name, previous) in journal.callables.into_iter().rev() {
            match previous {
                Some(value) => {
                    self.callables.insert(name, value);
                },
                None => {
                    self.callables.remove(&name);
                },
            }
        }
        for (name, existed) in journal.locals.into_iter().rev() {
            if existed {
                self.local_vars.insert(name);
            } else {
                self.local_vars.remove(&name);
            }
        }
        for (name, existed) in journal.readonlys.into_iter().rev() {
            if existed {
                self.readonly_vars.insert(name);
            } else {
                self.readonly_vars.remove(&name);
            }
        }
    }

    fn note_alias(&mut self, name: &str) {
        if let Some(journal) = self.journals.last_mut() {
            journal
                .aliases
                .push((name.to_string(), self.function_aliases.get(name).cloned()));
        }
    }

    pub(super) fn insert_alias(&mut self, name: String, value: String) {
        self.note_alias(&name);
        self.function_aliases.insert(name, value);
    }

    pub(super) fn remove_alias(&mut self, name: &str) {
        self.note_alias(name);
        self.function_aliases.remove(name);
    }

    pub(super) fn remove_callable(&mut self, name: &str) {
        if let Some(journal) = self.journals.last_mut() {
            journal.callables.push((name.to_string(), self.callables.get(name).cloned()));
        }
        self.callables.remove(name);
    }

    pub(super) fn mark_local(&mut self, name: String) {
        if let Some(journal) = self.journals.last_mut() {
            journal.locals.push((name.clone(), self.local_vars.contains(&name)));
        }
        self.local_vars.insert(name);
    }

    pub(super) fn unmark_local(&mut self, name: &str) {
        if let Some(journal) = self.journals.last_mut() {
            journal.locals.push((name.to_string(), self.local_vars.contains(name)));
        }
        self.local_vars.remove(name);
    }

    pub(super) fn mark_readonly(&mut self, name: String) {
        if let Some(journal) = self.journals.last_mut() {
            journal.readonlys.push((name.clone(), self.readonly_vars.contains(&name)));
        }
        self.readonly_vars.insert(name);
    }
}
