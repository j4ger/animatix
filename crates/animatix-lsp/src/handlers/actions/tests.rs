use super::*;
use animatix_analyzer::Analyzer;
use tower_lsp::{LanguageServer, LspService};

// Labels inside a keyframe can paint without a reference. The graph's curve
// reads a frame variable and is rendered through its parent's plot geometry.
const SCENE: &str = r#"config { runtime_inputs: {"gain"} }
let gain = 1
let phase = 0
#0s
  axis: Line, from: (10, 30), to: (90, 30)
  orbit: Ellipse, at: (20, 30),
    size: (20, 20)
  plot: Graph, size: (90, 50) {
    wave: PlotCurve, kind: "cartesian", func: (x) => sin(x + phase)
  }
  always { phase = t }
"#;

async fn actions(backend: &Backend, url: &Url) -> Vec<CodeAction> {
    backend
        .code_action(CodeActionParams {
            text_document: TextDocumentIdentifier::new(url.clone()),
            range: Range::new(Position::new(0, 0), Position::new(1000, 0)),
            context: CodeActionContext::default(),
            work_done_progress_params: Default::default(),
            partial_result_params: Default::default(),
        })
        .await
        .unwrap()
        .unwrap_or_default()
        .into_iter()
        .filter_map(|action| match action {
            CodeActionOrCommand::CodeAction(action) => Some(action),
            CodeActionOrCommand::Command(_) => None,
        })
        .collect()
}

fn apply(source: &str, edits: &[TextEdit]) -> String {
    let index = LineIndex::new(source);
    let byte = |p: Position| index.line_col_to_byte_utf16(p.line as usize, p.character as usize);
    let mut result = source.to_owned();
    for edit in edits {
        result.replace_range(byte(edit.range.start)..byte(edit.range.end), &edit.new_text);
    }
    result
}

#[tokio::test]
async fn unused_cleanup_preserves_the_scene_and_removes_only_complete_private_bindings() {
    let (service, _socket) = LspService::new(Backend::new);
    let backend = service.inner();
    let sine = Url::parse("file:///sine.amx").unwrap();
    let companion = Url::parse("file:///companion.amx").unwrap();
    let scene = SCENE.to_owned();
    let first = "let spare = {\r\n  \"🌱\",\r\n  \"orbit\"\r\n}\r\n";
    let second = "let spare_number = 4\r\n";
    let source = format!("{first}{second}{scene}");
    backend.analyzers.lock().await.extend([
        (sine.to_string(), Analyzer::new(&source)),
        (companion.to_string(), Analyzer::new("let a = 1\nlet b = 2\n#0s\nline: Line")),
    ]);
    let offered = actions(backend, &sine).await;
    let cleanups: Vec<_> = offered.iter().filter(|a| a.title.starts_with("Remove")).collect();
    assert_eq!(cleanups.len(), 4, "{cleanups:?}");
    for action in cleanups {
        let changes = action.edit.as_ref().unwrap().changes.as_ref().unwrap();
        let edited = apply(&source, &changes[&sine]);
        let expected = match action.title.as_str() {
            "Remove unused 'spare'" => format!("{second}{scene}"),
            "Remove unused 'spare_number'" => format!("{first}{scene}"),
            "Remove all 2 unused declarations" => scene.clone(),
            "Remove all 4 unused declarations in 2 files" => {
                assert_eq!(
                    apply("let a = 1\nlet b = 2\n#0s\nline: Line", &changes[&companion]),
                    "#0s\nline: Line"
                );
                scene.clone()
            },
            title => panic!("unexpected cleanup: {title}"),
        };
        assert_eq!(edited, expected);
        assert!(Analyzer::new(&edited).parse_errors().is_empty());
    }

    // When only visible actors are unreferenced, neither the file nor the
    // workspace cleanup may be offered from this document.
    backend.analyzers.lock().await.insert(sine.to_string(), Analyzer::new(SCENE));
    assert!(actions(backend, &sine).await.iter().all(|a| !a.title.starts_with("Remove")));
}

#[tokio::test]
async fn array_slice_syntax_offers_quickfix_rewriting_the_separator() {
    let (service, _socket) = LspService::new(Backend::new);
    let backend = service.inner();
    let url = Url::parse("file:///slices.amx").unwrap();

    for (source, expected) in [
        (
            "#0s\nbox: Rect((10, 10))\nbox[0:4].opacity = 1\n",
            "#0s\nbox: Rect((10, 10))\nbox[0..=4].opacity = 1\n",
        ),
        (
            "#0s\nbox: Rect((10, 10))\nbox[0..4].opacity = 1\n",
            "#0s\nbox: Rect((10, 10))\nbox[0..=4].opacity = 1\n",
        ),
    ] {
        backend.analyzers.lock().await.insert(url.to_string(), Analyzer::new(source));
        let offered = actions(backend, &url).await;
        let fix = offered
            .iter()
            .find(|action| action.title == "Use inclusive range syntax '..='")
            .unwrap_or_else(|| panic!("array-slice quickfix for: {source}"));
        assert_eq!(fix.kind, Some(CodeActionKind::QUICKFIX));
        assert_eq!(fix.is_preferred, Some(true));
        let changes = fix.edit.as_ref().unwrap().changes.as_ref().unwrap();
        let edited = apply(source, &changes[&url]);
        assert_eq!(edited, expected);
        assert!(Analyzer::new(&edited).parse_errors().is_empty());
    }
}

#[tokio::test]
async fn bracket_list_literal_offers_preferred_quickfix_replacing_delimiters_only() {
    let (service, _socket) = LspService::new(Backend::new);
    let backend = service.inner();
    let url = Url::parse("file:///lists.amx").unwrap();

    // Single-line list literal: cursor inside `[1, 2, 3]` triggers preferred quickfix.
    let single = "let nums = [1, 2, 3]\n#0s\na: Text(\"{nums}\")\n";
    backend.analyzers.lock().await.insert(url.to_string(), Analyzer::new(single));
    let cursor_inside = Range::new(Position::new(0, 14), Position::new(0, 14));
    let offered: Vec<CodeAction> = backend
        .code_action(CodeActionParams {
            text_document: TextDocumentIdentifier::new(url.clone()),
            range: cursor_inside,
            context: CodeActionContext::default(),
            work_done_progress_params: Default::default(),
            partial_result_params: Default::default(),
        })
        .await
        .unwrap()
        .unwrap_or_default()
        .into_iter()
        .filter_map(|a| match a {
            CodeActionOrCommand::CodeAction(action) => Some(action),
            CodeActionOrCommand::Command(_) => None,
        })
        .collect();

    let fix = offered
        .iter()
        .find(|a| a.title == "Replace '[...]' with '{...}'")
        .expect("bracket-list quickfix");
    assert_eq!(fix.kind, Some(CodeActionKind::QUICKFIX));
    assert_eq!(fix.is_preferred, Some(true));
    let changes = fix.edit.as_ref().unwrap().changes.as_ref().unwrap();
    let edited = apply(single, &changes[&url]);
    assert_eq!(edited, "let nums = {1, 2, 3}\n#0s\na: Text(\"{nums}\")\n");
    assert!(Analyzer::new(&edited).parse_errors().is_empty());

    // Multiline list literal preserves inner whitespace and formatting verbatim.
    let multi = "let pts = [\n  (0, 0),\n  (10, 10),\n]\n#0s\np: Path, points: pts\n";
    backend.analyzers.lock().await.insert(url.to_string(), Analyzer::new(multi));
    let offered_multi = actions(backend, &url).await;
    let multi_fix = offered_multi
        .iter()
        .find(|a| a.title == "Replace '[...]' with '{...}'")
        .expect("multiline bracket-list quickfix");
    let multi_changes = multi_fix.edit.as_ref().unwrap().changes.as_ref().unwrap();
    let multi_edited = apply(multi, &multi_changes[&url]);
    assert_eq!(
        multi_edited,
        "let pts = {\n  (0, 0),\n  (10, 10),\n}\n#0s\np: Path, points: pts\n"
    );
    assert!(Analyzer::new(&multi_edited).parse_errors().is_empty());
}
