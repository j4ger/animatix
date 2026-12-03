//! Read-only composition navigation. Ordering is authored in the DSL.
use super::*;
use eparts::Select;

pub(super) fn scene_picker_ui(ctx: &mut ScenesContext<'_>, ui: &mut egui::Ui) {
    let Some(composition) = ctx.composition.filter(|c| c.declaration_order.len() > 1) else {
        return;
    };
    let scenes = &composition.declaration_order;
    let mut selected = scenes.iter().position(|name| ctx.active_scene == Some(name.as_str()));
    let placeholder = crate::app::i18n::text(ui, "gui-scenes-pick");
    let option_tooltip = |ui: &egui::Ui, index: usize| scene_info(ui, composition, &scenes[index]);
    let mut select_scene = |index: usize| {
        ctx.commands.push_back(Command::SelectScene(scenes[index].clone()).into());
    };
    let picker = Select::new(ui.scope_id().with("navigator_scene"), &mut selected, scenes)
        .placeholder(&placeholder)
        .with_width(ui.available_width())
        .with_option_tooltip(&option_tooltip)
        .on_select(&mut select_scene);
    ui.add(picker).on_hover_text(crate::app::i18n::text(ui, "gui-scene-switch"));
}

fn scene_info(
    ui: &egui::Ui,
    composition: &animatix::composition::Composition,
    name: &str,
) -> String {
    let mut info = name.to_owned();
    if let Some(start) = composition.scene_start_times.get(name) {
        info.push('\n');
        info.push_str(&crate::app::i18n::render(
            ui,
            "gui-scenes-start",
            &[("time", format!("{start:.2}"))],
        ));
    }
    if let Some(edge) = composition.edges.get(name) {
        info.push('\n');
        info.push_str(&crate::app::i18n::render(
            ui,
            "gui-scenes-transition",
            &[
                ("scene", edge.to_scene.clone()),
                ("duration", edge.transition.duration_ms.to_string()),
            ],
        ));
    }
    info
}
