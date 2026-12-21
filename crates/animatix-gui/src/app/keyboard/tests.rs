use super::*;

use egui::{Context, Key, Modifiers};

fn test_input(events: Vec<egui::Event>) -> egui::RawInput {
    egui::RawInput {
        screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(320.0, 80.0))),
        events,
        ..Default::default()
    }
}

fn canvas_focus(text_edit_focused: bool) -> FocusContext {
    FocusContext {
        text_edit_focused,
        inline_edit_active: false,
        command_palette_open: false,
        find_replace_open: false,
        unsaved_dialog_open: false,
        dialog_open: false,
    }
}

#[test]
fn backspace_reaches_text_edit_when_focused() {
    let ctx = Context::default();
    let edit_id = egui::Id::unique("test_text_edit");
    let mut text = "abc".to_owned();

    ctx.run_ui(test_input(Vec::new()), |ui| {
        let response = ui.add(egui::TextEdit::singleline(&mut text).id(edit_id));
        response.request_focus();
    })
    .drop_without_applying_deltas();
    assert!(ctx.text_edit_focused(), "TextEdit should own keyboard focus");

    // Move the caret to the end so Backspace deletes a character.
    let mut edit_state = egui::text_edit::TextEditState::load(&ctx, edit_id).unwrap_or_default();
    edit_state.cursor.set_char_range(Some(egui::text::CCursorRange::one(
        egui::text::CCursor::new(text.chars().count()),
    )));
    edit_state.store(&ctx, edit_id);

    let registry = ShortcutRegistry::new();
    let focus = canvas_focus(true);
    let input = test_input(vec![egui::Event::Key {
        key: Key::Backspace,
        physical_key: Some(Key::Backspace),
        pressed: true,
        repeat: false,
        modifiers: Modifiers::NONE,
    }]);

    ctx.begin_pass(input);
    let action = registry.check(&ctx, &focus);
    assert!(action.is_none(), "Backspace must not trigger a shortcut in a TextEdit");

    let mut changed = false;
    let _ = egui::Area::new(egui::Id::unique("test_area")).show(&ctx, |ui| {
        let response = ui.add(egui::TextEdit::singleline(&mut text).id(edit_id));
        changed |= response.changed();
    });
    ctx.end_pass().drop_without_applying_deltas();

    assert!(changed, "TextEdit should receive the Backspace event");
    assert_eq!(text, "ab");
}

#[test]
fn ime_commit_reaches_text_edit_after_focus_switch() {
    let ctx = Context::default();
    let id_a = egui::Id::unique("ime_a");
    let id_b = egui::Id::unique("ime_b");
    let mut text_a = "existing".to_owned();
    let mut text_b = String::new();

    // Give A focus first, then switch focus to B. In real input this click
    // is followed by IME events on a later frame.
    ctx.run_ui(test_input(Vec::new()), |ui| {
        let resp_a = ui.add(egui::TextEdit::singleline(&mut text_a).id(id_a));
        resp_a.request_focus();
        let resp_b = ui.add(egui::TextEdit::singleline(&mut text_b).id(id_b));
        resp_b.request_focus();
    })
    .drop_without_applying_deltas();
    ctx.begin_pass(test_input(Vec::new()));
    show_text_edits(&ctx, &mut text_a, id_a, false, &mut text_b, id_b, true);
    ctx.end_pass().drop_without_applying_deltas();
    assert!(ctx.text_edit_focused(), "B should own focus after switch");

    ctx.begin_pass(test_input(vec![
        egui::Event::Ime(egui::ImeEvent::Preedit {
            text: "ni".to_string(),
            active_range_chars: None,
        }),
        egui::Event::Ime(egui::ImeEvent::Commit("你".to_string())),
    ]));
    show_text_edits(&ctx, &mut text_a, id_a, false, &mut text_b, id_b, true);
    ctx.end_pass().drop_without_applying_deltas();

    assert_eq!(text_b, "你", "focused TextEdit should commit IME text");
    assert_eq!(text_a, "existing");
}

fn show_text_edits(
    ctx: &Context,
    text_a: &mut String,
    id_a: egui::Id,
    focus_a: bool,
    text_b: &mut String,
    id_b: egui::Id,
    focus_b: bool,
) {
    let _ = egui::Area::new(egui::Id::unique("ime_area")).show(ctx, |ui| {
        let resp_a = ui.add(egui::TextEdit::singleline(text_a).id(id_a));
        if focus_a {
            resp_a.request_focus();
        }
        let resp_b = ui.add(egui::TextEdit::singleline(text_b).id(id_b));
        if focus_b {
            resp_b.request_focus();
        }
    });
}

#[test]
fn backspace_canvas_shortcut_cannot_delete_in_review() {
    let ctx = Context::default();
    let registry = ShortcutRegistry::new();
    let input = test_input(vec![egui::Event::Key {
        key: Key::Backspace,
        physical_key: Some(Key::Backspace),
        pressed: true,
        repeat: false,
        modifiers: Modifiers::NONE,
    }]);

    ctx.begin_pass(input);
    let action = registry.check(&ctx, &canvas_focus(false));
    assert!(action.is_none());
    ctx.end_pass().drop_without_applying_deltas();
}

#[test]
fn shortcut_for_save_returns_ctrl_s() {
    let registry = ShortcutRegistry::new();
    let shortcut = registry.shortcut_for(&KeyboardAction::Save);
    assert!(shortcut.is_some(), "Expected a registered shortcut for KeyboardAction::Save");
    let shortcut = shortcut.unwrap();
    assert_eq!(shortcut.modifiers, egui::Modifiers::COMMAND);
    assert_eq!(shortcut.logical_key, Key::S);
}

#[test]
fn shortcut_for_payload_variant_matches_discriminant() {
    let registry = ShortcutRegistry::new();
    for (action, expected) in [
        (KeyboardAction::SelectScene(0), Key::Num1),
        (KeyboardAction::SelectScene(99), Key::Num1),
    ] {
        assert_eq!(registry.shortcut_for(&action).unwrap().logical_key, expected, "{action:?}");
    }
}

#[test]
fn arrow_shortcuts_scrub_the_review_timeline() {
    let registry = ShortcutRegistry::new();
    assert_eq!(
        registry.shortcut_for(&KeyboardAction::ScrubBackward).unwrap().logical_key,
        Key::ArrowLeft
    );
    assert_eq!(
        registry.shortcut_for(&KeyboardAction::ScrubForward).unwrap().logical_key,
        Key::ArrowRight
    );
}

#[test]
fn shortcuts_for_name_returns_all_redo_bindings() {
    let registry = ShortcutRegistry::new();
    let redo = registry.shortcuts_for_name("Redo");
    assert_eq!(redo.len(), 2, "Expected Ctrl+Shift+Z and Ctrl+Y Redo bindings");
}

#[test]
fn shift_command_z_redoes_instead_of_undoing() {
    let registry = ShortcutRegistry::new();
    let context = Context::default();
    let focus = canvas_focus(false);
    context.begin_pass(test_input(vec![egui::Event::Key {
        key: Key::Z,
        physical_key: Some(Key::Z),
        pressed: true,
        repeat: false,
        modifiers: Modifiers::COMMAND.plus(Modifiers::SHIFT),
    }]));
    assert!(matches!(registry.check(&context, &focus), Some(KeyboardAction::Redo)));
    context.end_pass().drop_without_applying_deltas();
}

#[test]
fn writer_shortcuts_are_not_registered() {
    let registry = ShortcutRegistry::new();
    for name in [
        "Select Tool",
        "Move Tool",
        "Scale Tool",
        "Rotate Tool",
        "Vertex Tool",
        "Pivot Tool",
        "Delete",
        "Duplicate",
        "Group",
        "Ungroup",
        "Copy",
        "Paste",
        "Insert Primitive",
    ] {
        assert!(registry.shortcuts_for_name(name).is_empty(), "{name} must not be available");
    }
}

#[test]
fn shortcuts_for_name_returns_empty_for_unknown() {
    let registry = ShortcutRegistry::new();
    assert!(registry.shortcuts_for_name("Not a real shortcut").is_empty());
}

#[test]
fn saved_shortcut_roundtrips_through_egui_shortcut() {
    let shortcut = KeyboardShortcut::new(Modifiers::COMMAND.plus(Modifiers::SHIFT), Key::ArrowLeft);
    let saved = SavedShortcut::from_shortcut(&shortcut);
    assert_eq!(saved.key, "ArrowLeft");
    assert!(saved.command);
    assert!(saved.shift);
    assert_eq!(saved.to_shortcut(), Some(shortcut));
}

#[test]
fn every_default_shortcut_roundtrips_and_has_a_platform_hint() {
    let registry = ShortcutRegistry::new();
    let ctx = egui::Context::default();
    for name in registry.names() {
        for shortcut in registry.shortcuts_for_name(&name) {
            let saved = SavedShortcut::from_shortcut(shortcut);
            assert_eq!(saved.to_shortcut().as_ref(), Some(shortcut), "{name}");
            assert!(!saved.display_with(&ctx).is_empty(), "{name}");
        }
    }
}

#[test]
fn presentation_keys_can_be_captured_and_rebound() {
    let registry = ShortcutRegistry::new();
    for (name, key, stable_key) in [
        ("Step Next", Key::PageDown, "PageDown"),
        ("Step Previous", Key::PageUp, "PageUp"),
        ("Toggle Presentation Mode", Key::F5, "F5"),
    ] {
        assert_eq!(registry.current_saved(name).unwrap().key, stable_key);
        let saved = saved_shortcut_from_key(key, Modifiers::ALT).expect("capture");
        assert_eq!(saved.key, stable_key);
        let overrides = std::collections::BTreeMap::from([(name.to_owned(), saved.clone())]);
        assert_eq!(
            ShortcutRegistry::with_overrides(&overrides).unwrap().current_saved(name),
            Some(saved)
        );
    }
}

#[test]
fn overrides_replace_binding_and_are_reported_as_current() {
    let mut overrides = std::collections::BTreeMap::new();
    overrides.insert(
        "Save".to_string(),
        SavedShortcut {
            command: false,
            ctrl: false,
            shift: false,
            alt: true,
            key: "S".to_string(),
        },
    );
    let registry = ShortcutRegistry::with_overrides(&overrides).expect("valid override");
    let save = registry.shortcut_for(&KeyboardAction::Save).expect("Save binding");
    assert_eq!(save.modifiers, egui::Modifiers::ALT);
    assert_eq!(save.logical_key, Key::S);
    assert!(registry.current_saved("Save").unwrap().alt);
}

#[test]
fn overrides_reject_unknown_binding() {
    let mut overrides = std::collections::BTreeMap::new();
    overrides.insert(
        "Not A Binding".to_string(),
        SavedShortcut {
            command: true,
            ctrl: false,
            shift: false,
            alt: false,
            key: "S".to_string(),
        },
    );
    assert!(matches!(
        ShortcutRegistry::with_overrides(&overrides),
        Err(KeyBindingError::UnknownBinding(_))
    ));
}

#[test]
fn overrides_reject_conflicting_shortcuts() {
    let conflict = SavedShortcut {
        command: true,
        ctrl: false,
        shift: false,
        alt: false,
        key: "S".to_string(),
    };
    let mut overrides = std::collections::BTreeMap::new();
    overrides.insert("Save".to_string(), conflict.clone());
    overrides.insert("Reload".to_string(), conflict);

    assert!(matches!(
        ShortcutRegistry::with_overrides(&overrides),
        Err(KeyBindingError::Conflict(_, _, _))
    ));
}

#[test]
fn overrides_do_not_mutate_a_separate_registry() {
    let mut overrides = std::collections::BTreeMap::new();
    overrides.insert(
        "Save".to_string(),
        SavedShortcut {
            command: false,
            ctrl: false,
            shift: false,
            alt: true,
            key: "S".to_string(),
        },
    );
    let default_registry = ShortcutRegistry::new();
    let overridden_registry = ShortcutRegistry::with_overrides(&overrides).expect("valid override");

    let default_save = default_registry.shortcut_for(&KeyboardAction::Save).unwrap();
    let overridden_save = overridden_registry.shortcut_for(&KeyboardAction::Save).unwrap();
    assert_ne!(default_save.modifiers, overridden_save.modifiers);
    assert!(!default_registry.current_saved("Save").unwrap().alt);
}

#[test]
fn source_undo_redo_shortcuts_are_not_consumed_by_shell() {
    let registry = ShortcutRegistry::new();
    for modifiers in [
        Modifiers::COMMAND,
        Modifiers::COMMAND.plus(Modifiers::SHIFT),
    ] {
        let ctx = Context::default();
        ctx.begin_pass(test_input(vec![egui::Event::Key {
            key: Key::Z,
            physical_key: Some(Key::Z),
            pressed: true,
            repeat: false,
            modifiers,
        }]));
        assert!(registry.check(&ctx, &canvas_focus(true)).is_none());
        assert!(
            ctx.input_mut(|i| i.consume_shortcut(&KeyboardShortcut::new(modifiers, Key::Z))),
            "the native source TextEdit must still receive undo/redo"
        );
        ctx.end_pass().drop_without_applying_deltas();
    }
}

#[test]
fn saved_shortcut_normalizes_linux_command_plus_ctrl_and_detects_conflicts() {
    let mods = Modifiers {
        command: true,
        ctrl: true,
        ..Modifiers::NONE
    };
    let saved = saved_shortcut_from_key(Key::S, mods).expect("S is a known key");
    assert!(saved.command);
    assert!(!saved.ctrl);
    assert_eq!(saved.display(), "Cmd+S");

    let mut overrides = std::collections::BTreeMap::new();
    overrides.insert("Rebuild".to_string(), saved);
    let err = ShortcutRegistry::with_overrides(&overrides).unwrap_err();
    assert!(matches!(err, KeyBindingError::Conflict(_, _, _)));
}

#[test]
fn overriding_redo_does_not_duplicate_binding() {
    let mut overrides = std::collections::BTreeMap::new();
    overrides.insert(
        "Redo".to_string(),
        SavedShortcut {
            command: true,
            ctrl: false,
            shift: true,
            alt: false,
            key: "Y".to_string(),
        },
    );
    let registry = ShortcutRegistry::with_overrides(&overrides).unwrap();
    assert_eq!(registry.shortcuts_for_name("Redo").len(), 1);
}

#[test]
fn blocking_modal_gates_global_and_dialog_gates_text_safe() {
    let mut focus = canvas_focus(false);
    focus.unsaved_dialog_open = true;
    assert!(!focus.can_handle(ShortcutScope::Global));
    assert!(!focus.can_handle(ShortcutScope::TextSafe));
    assert!(!focus.can_handle(ShortcutScope::Canvas));

    let mut dialog_focus = canvas_focus(false);
    dialog_focus.dialog_open = true;
    assert!(dialog_focus.can_handle(ShortcutScope::Global));
    assert!(!dialog_focus.can_handle(ShortcutScope::TextSafe));
    assert!(!dialog_focus.can_handle(ShortcutScope::Canvas));
}
