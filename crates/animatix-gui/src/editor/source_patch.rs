use std::borrow::Cow;
use std::ops::Range;
use std::path::PathBuf;

use super::EditorBuffer;
use crate::app::document::version::SourceEpoch;
use crate::app::stores::SourceStore;

/// One visible edit to the canonical `.amx` source. Both the live editor and
/// the synchronized document must still be at the revision used to plan it.
#[derive(Clone, Debug)]
pub struct SourcePatch {
    epoch: SourceEpoch,
    path: PathBuf,
    instance_id: u64,
    revision: u64,
    range: Range<usize>,
    expected: String,
    replacement: String,
    label: Cow<'static, str>,
}

impl SourcePatch {
    pub(crate) fn new(
        editor: &EditorBuffer,
        epoch: SourceEpoch,
        range: Range<usize>,
        replacement: String,
        label: impl Into<Cow<'static, str>>,
    ) -> Option<Self> {
        let expected = editor.text().get(range.clone())?;
        (expected != replacement).then(|| Self {
            epoch,
            path: editor.document_path().to_owned(),
            instance_id: editor.instance_id,
            revision: editor.source_revision,
            range,
            expected: expected.to_owned(),
            replacement,
            label: label.into(),
        })
    }

    /// Build a minimal-span atomic patch comparing `editor.text()` against `after`.
    pub(crate) fn from_editor_diff(
        editor: &EditorBuffer,
        epoch: SourceEpoch,
        after: &str,
        label: impl Into<Cow<'static, str>>,
    ) -> Option<Self> {
        Self::from_snapshot(
            epoch,
            editor.document_path().to_owned(),
            editor.instance_id,
            editor.source_revision,
            editor.text(),
            after,
            label,
        )
    }

    /// Build a minimal-span atomic patch from an off-thread snapshot of the
    /// document text and its optimistic-lock identity. Returns `None` when
    /// `before == after`.
    pub(crate) fn from_snapshot(
        epoch: SourceEpoch,
        path: PathBuf,
        instance_id: u64,
        revision: u64,
        before: &str,
        after: &str,
        label: impl Into<Cow<'static, str>>,
    ) -> Option<Self> {
        if before == after {
            return None;
        }
        let (range, replacement) = minimal_utf8_diff(before, after);
        let expected = before.get(range.clone())?.to_owned();
        Some(Self {
            epoch,
            path,
            instance_id,
            revision,
            range,
            expected,
            replacement,
            label: label.into(),
        })
    }

    pub(crate) fn label(&self) -> &str {
        self.label.as_ref()
    }

    #[cfg(test)]
    pub(crate) fn range(&self) -> &Range<usize> {
        &self.range
    }

    pub(crate) fn apply(&self, source: &SourceStore) -> Option<String> {
        let editor = &source.editor;
        if self.epoch != source.epoch()
            || self.instance_id != editor.instance_id
            || self.revision != editor.source_revision
            || self.path != source.file_path()
            || editor.text() != source.text()
            || source.text().get(self.range.clone())? != self.expected
        {
            return None;
        }
        let mut text = source.text().to_owned();
        text.replace_range(self.range.clone(), &self.replacement);
        Some(text)
    }
}

/// Compute the minimal UTF-8 char-boundary byte range in `before` and the
/// corresponding replacement slice from `after`.
fn minimal_utf8_diff(before: &str, after: &str) -> (Range<usize>, String) {
    let before_bytes = before.as_bytes();
    let after_bytes = after.as_bytes();

    let mut prefix =
        before_bytes.iter().zip(after_bytes.iter()).take_while(|(a, b)| a == b).count();
    while prefix > 0 && (!before.is_char_boundary(prefix) || !after.is_char_boundary(prefix)) {
        prefix -= 1;
    }

    let mut before_end = before_bytes.len();
    let mut after_end = after_bytes.len();
    while before_end > prefix
        && after_end > prefix
        && before_bytes[before_end - 1] == after_bytes[after_end - 1]
    {
        before_end -= 1;
        after_end -= 1;
    }
    while before_end < before_bytes.len()
        && (!before.is_char_boundary(before_end) || !after.is_char_boundary(after_end))
    {
        before_end += 1;
        after_end += 1;
    }

    (prefix..before_end, after[prefix..after_end].to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::test_support::make_document_store;

    #[test]
    fn stale_patch_is_rejected_even_if_range_and_text_are_unchanged() {
        let original = "// 开场\n#1s\nbox: Rect\n";
        let mut store = make_document_store(original);
        let start = original.find("1s").unwrap();
        let patch = SourcePatch::new(
            &store.source.editor,
            store.source.epoch(),
            start..start + 2,
            "2s".into(),
            "Bind narration",
        )
        .unwrap();
        assert_eq!(patch.apply(&store.source).as_deref(), Some("// 开场\n#2s\nbox: Rect\n"));
        store.source.editor.replace_text(original.to_owned());
        assert!(patch.apply(&store.source).is_none());
    }

    #[test]
    fn from_snapshot_computes_utf8_safe_minimal_patch_and_dynamic_label() {
        let original = "// 开场动画\n#1s\nbox: Rect, color: #3b82f6\n";
        let updated = "// 结尾动画\n#1s\nbox: Rect, color: #ef4444\n";
        let store = make_document_store(original);
        let patch = SourcePatch::from_snapshot(
            store.source.epoch(),
            store.source.file_path().to_path_buf(),
            store.source.editor.instance_id,
            store.source.editor.source_revision,
            original,
            updated,
            format!("MCP apply_patch ({} hunks)", 2),
        )
        .expect("diff patch");
        assert_eq!(patch.label(), "MCP apply_patch (2 hunks)");
        assert_eq!(patch.apply(&store.source).as_deref(), Some(updated));
        assert!(
            SourcePatch::from_snapshot(
                store.source.epoch(),
                store.source.file_path().to_path_buf(),
                store.source.editor.instance_id,
                store.source.editor.source_revision,
                original,
                original,
                "no-op",
            )
            .is_none()
        );
    }
}
