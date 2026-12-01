use crate::app::document::DocumentSession;
use crate::app::document::source_change::SourceChange;
use crate::app::document::version::SourceEpoch;
use crate::editor::EditorBuffer;

/// Owns the canonical document text (via EditorBuffer) and the compiled
/// timeline (via DocumentSession). This is the single source of truth for
/// everything that can be saved to disk.
pub struct SourceStore {
    pub document: DocumentSession,
    pub editor: EditorBuffer,
    saved_text: String,

    // ── Source version tracking ──
    pub source_epoch: SourceEpoch,
    pub(crate) media_changed: bool,
}

impl SourceStore {
    pub fn new(document: DocumentSession, mut editor: EditorBuffer) -> Self {
        editor.remember_narration_cues(document.resolved_narration_cues());
        Self {
            saved_text: document.source_text.clone(),
            document,
            editor,
            source_epoch: SourceEpoch::initial(),
            media_changed: false,
        }
    }

    pub fn text(&self) -> &str {
        &self.document.source_text
    }

    pub fn file_path(&self) -> &std::path::Path {
        &self.document.file_path
    }

    pub fn epoch(&self) -> SourceEpoch {
        self.source_epoch
    }

    pub fn is_dirty(&self) -> bool {
        self.document.is_dirty
    }

    pub fn mark_saved(&mut self) {
        self.saved_text.clone_from(&self.document.source_text);
        self.document.is_dirty = false;
    }

    /// Replace source text from an external change (editor, undo, reload).
    /// Returns a `SourceChange` with the new epoch.
    pub fn replace_text(&mut self, text: String) -> SourceChange {
        self.source_epoch = self.source_epoch.next();
        self.document.source_timing = Default::default();
        self.document.source_text = text.clone();
        self.document.is_dirty = self.document.source_text != self.saved_text;
        self.editor.replace_text(text.clone());
        SourceChange {
            after_epoch: self.source_epoch,
        }
    }

    /// Sync canonical source text without resetting the live text widget's
    /// cursor, selection, or IME composition state.
    pub fn sync_from_editor(&mut self) -> SourceChange {
        let text = self.editor.text().to_string();
        self.source_epoch = self.source_epoch.next();
        self.document.source_timing = Default::default();
        self.document.source_text = text;
        self.document.is_dirty = self.document.source_text != self.saved_text;
        SourceChange {
            after_epoch: self.source_epoch,
        }
    }
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use super::*;
    use crate::app::document::DocumentSession;
    use crate::editor::EditorBuffer;

    #[test]
    fn undo_to_the_latest_saved_text_is_clean() {
        let path = PathBuf::from("test.amx");
        let original = "#0s\n";
        let saved = "#1s\n";
        let document = DocumentSession::from_source(path.clone(), original.into()).unwrap();
        let mut store = SourceStore::new(document, EditorBuffer::new(&path, original.into()));
        store.replace_text(saved.into());
        assert!(store.is_dirty());
        store.mark_saved();

        store.editor.replace_text(original.into());
        store.sync_from_editor();
        assert!(store.is_dirty());

        store.editor.replace_text(saved.into());
        store.sync_from_editor();
        assert!(!store.is_dirty());
    }

    #[test]
    fn sync_from_editor_preserves_live_line_state() {
        let path = PathBuf::from("test.amx");
        let source = "\n#0s\n";
        let mut document =
            DocumentSession::from_source(path.clone(), source.to_string()).expect("valid source");
        document.rebuild().expect("valid source should rebuild");
        let mut editor = EditorBuffer::new(&path, source.to_string());
        let edited = "\n#1s\n";
        editor.replace_text(edited.into());
        editor.pending_scroll_to_line = Some(1);
        editor.highlighted_line = Some(1);
        editor.cursor_line = Some(1);

        let mut store = SourceStore::new(document, editor);
        let change = store.sync_from_editor();

        assert_eq!(store.text(), edited);
        assert_eq!(store.editor.pending_scroll_to_line, Some(1));
        assert_eq!(store.editor.highlighted_line, Some(1));
        assert_eq!(store.editor.cursor_line, Some(1));
        assert!(store.document.is_dirty);
        assert_eq!(store.epoch(), change.after_epoch);
    }
}
