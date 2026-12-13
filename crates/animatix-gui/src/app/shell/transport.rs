//! Playback controls stay with the preview across Timeline, Curves and Focus layouts.

use crate::app::i18n::render;
use egui::{Align, Layout, Rect, RichText, Vec2};
use egui_phosphor::regular as icons;
use eparts::widget::UiExt;

use crate::app::PreviewPaneState;
use crate::app::commands::{ActionQueue, Command};
use crate::app::design_tokens::spatial::spatial;
use crate::app::design_tokens::typography::TextRole;
use crate::app::i18n::text;
use crate::app::interaction::keyboard::{KeyboardAction, ShortcutRegistry, tooltip_with_shortcut};
use eparts::widget::button::{Button, play_pause_icon};

pub(crate) fn transport_ui(
    ui: &mut egui::Ui,
    preview: &mut PreviewPaneState,
    commands: &mut ActionQueue,
    shortcuts: &ShortcutRegistry,
) {
    let gap = spatial(ui).base.space_1;
    let width = ui.available_width();
    let button = eparts::Size::Md.row_height_for(eparts::density(ui));
    let timecode = preview.playback.timecode_string();
    let font = TextRole::MonoDigits.font_id();
    let time_width = ui
        .painter()
        .layout_no_wrap(timecode.clone(), font.clone(), egui::Color32::PLACEHOLDER)
        .size()
        .x;
    let fit = TransportFit::new(width, time_width, button, gap);
    ui.spacing_mut().item_spacing = Vec2::new(gap, 0.0);

    let (row, _) =
        ui.allocate_exact_size(Vec2::new(width, ui.available_height()), egui::Sense::hover());
    let scope = |id, rect, layout| egui::UiBuilder::new().id_salt(id).max_rect(rect).layout(layout);
    let centered = Layout::left_to_right(Align::Center);
    let core = Rect::from_min_size(
        row.left_top() + Vec2::new(fit.player_left, 0.0),
        Vec2::new(fit.player_width, row.height()),
    );

    let time_area = row.with_max_x((core.left() - gap).max(row.left()));
    let time_detail = render(
        ui,
        "gui-transport-time-tooltip",
        &[
            ("current", format!("{:.3}", preview.playback.current_time_s())),
            ("total", format!("{:.3}", preview.playback.duration_s)),
        ],
    );
    ui.new_child(scope("time", time_area, centered))
        .add(
            egui::Label::new(RichText::new(&timecode).font(font))
                .truncate()
                .show_tooltip_when_elided(false),
        )
        .on_hover_text(format!("{timecode}\n{time_detail}"));
    player_buttons(
        &mut ui.new_child(scope("player", core, centered)),
        preview,
        commands,
        shortcuts,
        fit,
    );
    playback_options(
        &mut ui.new_child(scope(
            "options",
            row.with_min_x(core.right() + gap),
            Layout::right_to_left(Align::Center),
        )),
        preview,
        commands,
        shortcuts,
        fit,
        button + gap,
    );
}

#[derive(Clone, Copy)]
struct TransportFit {
    player_left: f32,
    player_width: f32,
    full: bool,
    keyframes_inline: bool,
    loop_inline: bool,
}

impl TransportFit {
    fn new(width: f32, time: f32, button: f32, gap: f32) -> Self {
        let group = |count| (button + gap) * count - gap;
        let fits = |player, options| time + group(player) + group(options) + 2.0 * gap <= width;
        let full = width >= 480.0 && fits(7.0, 2.0);
        let keyframes_inline = full || fits(3.0, 1.0);
        let count = if full {
            7.0
        } else if keyframes_inline {
            3.0
        } else {
            1.0
        };
        let loop_inline = fits(count, 2.0);
        let player_width = group(count);
        let right = group(if loop_inline { 2.0 } else { 1.0 });
        let max_left = (width - player_width - right - gap).max(0.0);
        let player_left =
            ((width - player_width) * 0.5).clamp((time + gap).min(max_left), max_left);
        Self {
            player_left,
            player_width,
            full,
            keyframes_inline,
            loop_inline,
        }
    }
}

fn player_buttons(
    ui: &mut egui::Ui,
    preview: &PreviewPaneState,
    commands: &mut ActionQueue,
    shortcuts: &ShortcutRegistry,
    fit: TransportFit,
) {
    use KeyboardAction as Key;
    let TransportFit {
        full,
        keyframes_inline,
        ..
    } = fit;

    if full {
        action(
            ui,
            commands,
            shortcuts,
            icons::SKIP_BACK,
            "gui-transport-start",
            None,
            Command::ScrubTo(0.0),
        );
    }
    if keyframes_inline {
        action(
            ui,
            commands,
            shortcuts,
            icons::CARET_DOUBLE_LEFT,
            "gui-transport-previous-keyframe",
            Some(Key::PrevKeyframe),
            Command::PrevKeyframe,
        );
    }
    if full {
        action(
            ui,
            commands,
            shortcuts,
            icons::CARET_LEFT,
            "gui-transport-previous-frame",
            Some(Key::FrameStepBackward),
            Command::FrameStepBackward,
        );
    }

    let playing = preview.playback.is_playing;
    let verb = text(
        ui,
        if playing {
            "gui-transport-pause"
        } else {
            "gui-transport-play"
        },
    );
    let tooltip = tooltip_with_shortcut(shortcuts, &verb, &Key::TogglePlayback, ui.ctx());
    let play = Button::primary(verb)
        .with_icon(play_pause_icon(playing))
        .with_icon_fallback(0.0)
        .with_tooltip(tooltip);
    if ui.add(play).clicked() {
        commands.push_back(Command::TogglePlayback.into());
    }

    if full {
        action(
            ui,
            commands,
            shortcuts,
            icons::CARET_RIGHT,
            "gui-transport-next-frame",
            Some(Key::FrameStepForward),
            Command::FrameStepForward,
        );
    }
    if keyframes_inline {
        action(
            ui,
            commands,
            shortcuts,
            icons::CARET_DOUBLE_RIGHT,
            "gui-transport-next-keyframe",
            Some(Key::NextKeyframe),
            Command::NextKeyframe,
        );
    }
    if full {
        action(
            ui,
            commands,
            shortcuts,
            icons::SKIP_FORWARD,
            "gui-transport-end",
            None,
            Command::ScrubTo(preview.playback.duration_s),
        );
    }
}

fn playback_options(
    ui: &mut egui::Ui,
    preview: &mut PreviewPaneState,
    commands: &mut ActionQueue,
    shortcuts: &ShortcutRegistry,
    fit: TransportFit,
    loop_space: f32,
) {
    let theme = eparts::theme(ui);
    let speed = format!("{}×", preview.playback.playback_speed);
    let speed_width = ui.available_width() - if fit.loop_inline { loop_space } else { 0.0 };
    let settings = text(ui, "gui-transport-settings");
    let trigger = ui.add(
        Button::secondary(speed.clone())
            .with_icon(icons::CARET_DOWN)
            .with_icon_fallback(speed_width)
            .with_tooltip(format!("{settings} · {speed}")),
    );
    egui::Popup::menu(&trigger).show(|ui| settings_menu(ui, preview, commands, shortcuts, fit));

    if fit.loop_inline {
        let active = loop_is_active(preview);
        if ui
            .add(
                Button::icon(icons::REPEAT)
                    .active(active)
                    .with_tooltip(text(ui, "gui-transport-toggle-loop")),
            )
            .clicked()
        {
            set_loop(preview, !active);
        }
    }

    if ui.available_width() > 65.0 {
        ui.label(
            RichText::new(crate::app::i18n::render(
                ui,
                "gui-transport-frames-per-second",
                &[("rate", format!("{:.0}", preview.playback.fps))],
            ))
            .font(TextRole::Mono.font_id())
            .color(theme.palette.text.secondary),
        );
    }
}

fn action(
    ui: &mut egui::Ui,
    commands: &mut ActionQueue,
    shortcuts: &ShortcutRegistry,
    icon: &'static str,
    message: &'static str,
    key: Option<KeyboardAction>,
    command: Command,
) {
    let label = text(ui, message);
    let tooltip = key
        .as_ref()
        .map(|key| tooltip_with_shortcut(shortcuts, &label, key, ui.ctx()))
        .unwrap_or(label);
    if ui.add(Button::icon(icon).with_tooltip(tooltip)).clicked() {
        commands.push_back(command.into());
    }
}

fn settings_menu(
    ui: &mut egui::Ui,
    preview: &mut PreviewPaneState,
    commands: &mut ActionQueue,
    shortcuts: &ShortcutRegistry,
    fit: TransportFit,
) {
    ui.label(RichText::new(text(ui, "gui-transport-speed")).font(TextRole::BodyMedium.font_id()));
    for (speed, label) in [(0.5_f32, "0.5×"), (1.0, "1×"), (2.0, "2×"), (4.0, "4×")] {
        let selected = (speed - preview.playback.playback_speed).abs() < f32::EPSILON;
        if ui.stable_selectable_label(selected, label).clicked() {
            preview.playback.playback_speed = speed;
            ui.close();
        }
    }

    ui.separator();
    if !fit.loop_inline {
        let mut active = loop_is_active(preview);
        if ui
            .add(eparts::Checkbox::new(&mut active).label(&text(ui, "gui-transport-loop")))
            .clicked()
        {
            set_loop(preview, active);
        }
    }
    let mut ping_pong = preview.playback.ping_pong;
    if ui
        .add(eparts::Checkbox::new(&mut ping_pong).label(&text(ui, "gui-transport-ping-pong")))
        .clicked()
    {
        preview.playback.ping_pong = ping_pong;
        if !ping_pong {
            preview.playback.ping_pong_direction = 1;
        }
    }
    let presentation_tip = tooltip_with_shortcut(
        shortcuts,
        &text(ui, "gui-presentation-mode"),
        &KeyboardAction::TogglePresentationMode,
        ui.ctx(),
    );
    if ui
        .button(text(ui, "gui-presentation-mode"))
        .on_hover_text(presentation_tip)
        .clicked()
    {
        commands.push_back(Command::TogglePresentationMode.into());
        ui.close();
    }

    if !fit.full {
        ui.separator();
        menu_action(ui, commands, "gui-transport-start", Command::ScrubTo(0.0));
        if !fit.keyframes_inline {
            menu_action(ui, commands, "gui-transport-previous-keyframe", Command::PrevKeyframe);
            menu_action(ui, commands, "gui-transport-next-keyframe", Command::NextKeyframe);
        }
        menu_action(ui, commands, "gui-transport-previous-frame", Command::FrameStepBackward);
        menu_action(ui, commands, "gui-transport-next-frame", Command::FrameStepForward);
        menu_action(
            ui,
            commands,
            "gui-transport-end",
            Command::ScrubTo(preview.playback.duration_s),
        );
    }
}

fn menu_action(ui: &mut egui::Ui, commands: &mut ActionQueue, label: &str, command: Command) {
    if ui.button(text(ui, label)).clicked() {
        commands.push_back(command.into());
        ui.close();
    }
}

fn loop_is_active(preview: &PreviewPaneState) -> bool {
    preview.playback.loop_start_s.is_some() && preview.playback.loop_end_s.is_some()
}

fn set_loop(preview: &mut PreviewPaneState, active: bool) {
    preview.playback.loop_start_s = active.then_some(0.0);
    preview.playback.loop_end_s = active.then_some(preview.playback.duration_s);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::commands::ShellAction;
    use crate::app::i18n::{Language, set_language};

    fn collect_text(shape: &egui::Shape, labels: &mut Vec<(String, Rect)>) {
        match shape {
            egui::Shape::Text(t) => {
                labels
                    .push((t.galley.job.text.clone(), Rect::from_min_size(t.pos, t.galley.size())));
            },
            egui::Shape::Vec(shapes) => {
                for shape in shapes {
                    collect_text(shape, labels);
                }
            },
            _ => {},
        }
    }

    #[test]
    fn keeps_timecode_play_and_settings_distinct_when_the_pane_narrows() {
        for language in [Language::English, Language::SimplifiedChinese] {
            for density in [eparts::Density::Default, eparts::Density::Compact] {
                for width in [120.0, 185.0, 225.0, 520.0] {
                    let ctx = egui::Context::default();
                    crate::fonts::install_fonts(&ctx);
                    eparts::set_density(&ctx, density);
                    set_language(&ctx, language);
                    let mut preview = PreviewPaneState::new(
                        12.0,
                        crate::app::SceneDimensions {
                            width: 960,
                            height: 540,
                        },
                    );
                    preview.playback.playback_speed = 0.5;
                    let mut commands = ActionQueue::new();
                    let shortcuts = ShortcutRegistry::new();
                    let mut frame = |events| {
                        let mut output = ctx.run_ui(
                            egui::RawInput {
                                screen_rect: Some(Rect::from_min_size(
                                    egui::Pos2::ZERO,
                                    Vec2::new(width, 40.0),
                                )),
                                events,
                                ..Default::default()
                            },
                            |ui| transport_ui(ui, &mut preview, &mut commands, &shortcuts),
                        );
                        output.textures_delta.clear();
                        let mut labels = Vec::new();
                        for shape in &output.shapes {
                            collect_text(&shape.shape, &mut labels);
                        }
                        labels
                    };
                    let labels = frame(Vec::new());
                    let find = |label| {
                        labels
                            .iter()
                            .find(|(text, _)| text == label)
                            .unwrap_or_else(|| panic!("Missing {label:?} at {width}: {labels:?}"))
                            .1
                    };
                    let play = find(play_pause_icon(false));
                    let settings = find(icons::CARET_DOWN);
                    if width >= 185.0 {
                        let time = find("00:00:00:00");
                        assert!(time.right() < play.left(), "{labels:?}");
                    }
                    assert!(play.right() < settings.left(), "{labels:?}");
                    assert!(settings.right() <= width);
                    assert_eq!(
                        labels.iter().any(|(text, _)| text == icons::SKIP_BACK),
                        width >= 520.0,
                    );
                    for pressed in [true, false] {
                        frame(vec![
                            egui::Event::PointerMoved(play.center()),
                            egui::Event::PointerButton {
                                pos: play.center(),
                                button: egui::PointerButton::Primary,
                                pressed,
                                modifiers: egui::Modifiers::NONE,
                            },
                        ]);
                    }
                    assert!(matches!(
                        commands.pop_front(),
                        Some(ShellAction::Command(Command::TogglePlayback))
                    ));
                }
            }
        }
    }

    #[test]
    fn transport_step_and_keyframe_icons_match_media_semantics() {
        let ctx = egui::Context::default();
        crate::fonts::install_fonts(&ctx);
        let mut preview = PreviewPaneState::new(
            12.0,
            crate::app::SceneDimensions {
                width: 960,
                height: 540,
            },
        );
        let mut commands = ActionQueue::new();
        let shortcuts = ShortcutRegistry::new();
        let mut frame = |commands: &mut ActionQueue, events| {
            let mut output = ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(Rect::from_min_size(
                        egui::Pos2::ZERO,
                        Vec2::new(560.0, 40.0),
                    )),
                    events,
                    ..Default::default()
                },
                |ui| transport_ui(ui, &mut preview, commands, &shortcuts),
            );
            output.textures_delta.clear();
            let mut labels = Vec::new();
            for shape in &output.shapes {
                collect_text(&shape.shape, &mut labels);
            }
            labels
        };
        let labels = frame(&mut commands, Vec::new());
        let find = |icon| {
            labels
                .iter()
                .find(|(text, _)| text == icon)
                .unwrap_or_else(|| panic!("Missing {icon:?}: {labels:?}"))
                .1
        };
        let start = find(icons::SKIP_BACK);
        let prev_kf = find(icons::CARET_DOUBLE_LEFT);
        let prev_frame = find(icons::CARET_LEFT);
        let play = find(play_pause_icon(false));
        let next_frame = find(icons::CARET_RIGHT);
        let next_kf = find(icons::CARET_DOUBLE_RIGHT);
        let end = find(icons::SKIP_FORWARD);

        assert!(start.right() < prev_kf.left());
        assert!(prev_kf.right() < prev_frame.left());
        assert!(prev_frame.right() < play.left());
        assert!(play.right() < next_frame.left());
        assert!(next_frame.right() < next_kf.left());
        assert!(next_kf.right() < end.left());

        type ActionCheck = fn(&Option<ShellAction>) -> bool;
        let cases: [(Rect, ActionCheck); 4] = [
            (prev_kf, |a| matches!(a, Some(ShellAction::Command(Command::PrevKeyframe)))),
            (prev_frame, |a| {
                matches!(a, Some(ShellAction::Command(Command::FrameStepBackward)))
            }),
            (next_frame, |a| {
                matches!(a, Some(ShellAction::Command(Command::FrameStepForward)))
            }),
            (next_kf, |a| matches!(a, Some(ShellAction::Command(Command::NextKeyframe)))),
        ];
        for (rect, check) in cases {
            for pressed in [true, false] {
                frame(
                    &mut commands,
                    vec![
                        egui::Event::PointerMoved(rect.center()),
                        egui::Event::PointerButton {
                            pos: rect.center(),
                            button: egui::PointerButton::Primary,
                            pressed,
                            modifiers: egui::Modifiers::NONE,
                        },
                    ],
                );
            }
            let action = commands.pop_front();
            assert!(check(&action), "unexpected transport action: {action:?}");
        }
    }
}
