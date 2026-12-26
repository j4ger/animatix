//! Interactive preview-only `Work Inputs` controls inside the Studio Inspector.
//!
//! All controls update [`SessionOverrides`](crate::app::document::session_overrides::SessionOverrides)
//! via [`Command::SetWorkInputOverride`] / [`Command::ResetWorkInputOverrides`] without
//! modifying `.amx` source text or marking the document dirty.

use std::path::Path;

use animatix::timeline::{
    InputSpec, OutOfBoundsPolicy, Timeline, Value, WorkInputSchema, WorkInputType,
};
use egui::RichText;

use super::InspectorContext;
use crate::app::commands::Command;
use crate::app::i18n::text;

pub(super) fn work_inputs_editor(
    ctx: &mut InspectorContext<'_>,
    timeline: &Timeline,
    ui: &mut egui::Ui,
) {
    let (schema, effective) = match ctx.composition {
        Some(comp) => (comp.work_input_schema(), comp.effective_work_inputs()),
        None => (timeline.work_input_schema(), timeline.effective_work_inputs()),
    };
    if schema.is_empty() {
        return;
    }
    ui.add_space(crate::app::design_tokens::spatial::SPACE_4);
    ui.separator();
    ui.horizontal(|ui| {
        ui.strong(text(ui, "gui-inspector-work-inputs"));
        if !ctx.session_overrides.is_empty()
            && ui.small_button(text(ui, "gui-shortcut-reset")).clicked()
        {
            clear_draft_buffers(ui.ctx(), ctx.source_path, schema.specs());
            ctx.commands.push_back(Command::ResetWorkInputOverrides.into());
        }
    });

    for spec in schema.specs() {
        ui.push_id(("work_input_spec", ctx.source_path, &spec.name), |ui| {
            let is_overridden = ctx.session_overrides.contains(&spec.name);
            let current = ctx
                .session_overrides
                .get(&spec.name)
                .or_else(|| effective.get(&spec.name))
                .or(spec.default.as_ref());

            render_spec_header(ui, spec, is_overridden, ctx);
            render_spec_control(ui, schema, spec, current, ctx);
            if let Some(desc) = &spec.description {
                ui.small(desc);
            }
            ui.add_space(4.0);
        });
    }
}

fn render_spec_header(
    ui: &mut egui::Ui,
    spec: &InputSpec,
    is_overridden: bool,
    ctx: &mut InspectorContext<'_>,
) {
    ui.horizontal(|ui| {
        let mut header = format!("{} : {}", spec.name, spec.ty.as_str());
        match (spec.min, spec.max) {
            (Some(lo), Some(hi)) => header.push_str(&format!(" [{lo}..={hi}]")),
            (Some(lo), None) => header.push_str(&format!(" [>={lo}]")),
            (None, Some(hi)) => header.push_str(&format!(" [<={hi}]")),
            (None, None) => {},
        }
        if spec.default.is_none() {
            header.push_str(" *");
        }
        ui.label(RichText::new(header).small().strong());
        if is_overridden && ui.small_button("↺").clicked() {
            clear_single_draft(ui.ctx(), ctx.source_path, &spec.name);
            ctx.commands.push_back(
                Command::SetWorkInputOverride {
                    name: spec.name.clone(),
                    value: None,
                }
                .into(),
            );
        }
    });
}

fn render_spec_control(
    ui: &mut egui::Ui,
    schema: &WorkInputSchema,
    spec: &InputSpec,
    current: Option<&Value>,
    ctx: &mut InspectorContext<'_>,
) {
    match spec.ty {
        WorkInputType::Num => render_num_control(ui, spec, current, ctx),
        WorkInputType::Int => render_int_control(ui, spec, current, ctx),
        WorkInputType::Bool => render_bool_control(ui, spec, current, ctx),
        WorkInputType::Enum => render_enum_control(ui, spec, current, ctx),
        WorkInputType::Color => render_color_control(ui, schema, spec, current, ctx),
        WorkInputType::Str => render_str_control(ui, spec, current, ctx),
        WorkInputType::Vec2 => render_vec2_control(ui, spec, current, ctx),
        WorkInputType::Vec3 => render_vec3_control(ui, spec, current, ctx),
        WorkInputType::List | WorkInputType::Object => {
            render_structured_json_control(ui, schema, spec, current, ctx);
        },
    }
}

fn emit_override(ctx: &mut InspectorContext<'_>, name: &str, value: Value) {
    ctx.commands.push_back(
        Command::SetWorkInputOverride {
            name: name.to_owned(),
            value: Some(value),
        }
        .into(),
    );
}

fn render_num_control(
    ui: &mut egui::Ui,
    spec: &InputSpec,
    current: Option<&Value>,
    ctx: &mut InspectorContext<'_>,
) {
    let mut val = match current {
        Some(Value::Num(n)) => *n,
        _ => spec.min.unwrap_or(0.0),
    };
    let resp = match (spec.min, spec.max) {
        (Some(lo), Some(hi)) if lo < hi => ui.add(egui::Slider::new(&mut val, lo..=hi)),
        (lo, hi) => {
            let mut drag = egui::DragValue::new(&mut val).speed(0.1);
            let min_b = lo.unwrap_or(f64::NEG_INFINITY);
            let max_b = hi.unwrap_or(f64::INFINITY);
            if lo.is_some() || hi.is_some() {
                drag = drag.range(min_b..=max_b);
            }
            ui.add(drag)
        },
    };
    if resp.changed() {
        emit_override(ctx, &spec.name, Value::Num(val));
    }
}

fn render_int_control(
    ui: &mut egui::Ui,
    spec: &InputSpec,
    current: Option<&Value>,
    ctx: &mut InspectorContext<'_>,
) {
    let mut val = match current {
        Some(Value::Num(n)) => n.round() as i64,
        _ => spec.min.map(|m| m.ceil() as i64).unwrap_or(0),
    };
    let lo_i = spec.min.map(|m| m.ceil() as i64);
    let hi_i = spec.max.map(|m| m.floor() as i64);
    let resp = match (lo_i, hi_i) {
        (Some(lo), Some(hi)) if lo < hi => ui.add(egui::Slider::new(&mut val, lo..=hi)),
        (lo, hi) => {
            let mut drag = egui::DragValue::new(&mut val).speed(1.0);
            if lo.is_some() || hi.is_some() {
                drag = drag.range(lo.unwrap_or(i64::MIN)..=hi.unwrap_or(i64::MAX));
            }
            ui.add(drag)
        },
    };
    if resp.changed() {
        emit_override(ctx, &spec.name, Value::Num(val as f64));
    }
}

fn render_bool_control(
    ui: &mut egui::Ui,
    spec: &InputSpec,
    current: Option<&Value>,
    ctx: &mut InspectorContext<'_>,
) {
    let mut flag = matches!(current, Some(Value::Bool(true)));
    if ui.checkbox(&mut flag, "").changed() {
        emit_override(ctx, &spec.name, Value::Bool(flag));
    }
}

fn render_enum_control(
    ui: &mut egui::Ui,
    spec: &InputSpec,
    current: Option<&Value>,
    ctx: &mut InspectorContext<'_>,
) {
    let selected_str = match current {
        Some(Value::Str(s)) => s.as_str(),
        _ => spec.options.first().map(String::as_str).unwrap_or(""),
    };
    let mut chosen = selected_str.to_owned();
    egui::ComboBox::from_id_salt(("work_input_enum", ctx.source_path, &spec.name))
        .selected_text(selected_str)
        .show_ui(ui, |ui| {
            for option in &spec.options {
                ui.selectable_value(&mut chosen, option.clone(), option);
            }
        });
    if chosen != selected_str && !chosen.is_empty() {
        emit_override(ctx, &spec.name, Value::Str(chosen));
    }
}

fn render_str_control(
    ui: &mut egui::Ui,
    spec: &InputSpec,
    current: Option<&Value>,
    ctx: &mut InspectorContext<'_>,
) {
    let mut s = match current {
        Some(Value::Str(v)) => v.clone(),
        _ => String::new(),
    };
    if ui.text_edit_singleline(&mut s).changed() {
        emit_override(ctx, &spec.name, Value::Str(s));
    }
}

fn render_color_control(
    ui: &mut egui::Ui,
    schema: &WorkInputSchema,
    spec: &InputSpec,
    current: Option<&Value>,
    ctx: &mut InspectorContext<'_>,
) {
    let rgba = match current {
        Some(Value::Color(c)) => *c,
        _ => [1.0, 1.0, 1.0, 1.0],
    };
    let mut srgba = egui::Color32::from_rgba_unmultiplied(
        (rgba[0].clamp(0.0, 1.0) * 255.0).round() as u8,
        (rgba[1].clamp(0.0, 1.0) * 255.0).round() as u8,
        (rgba[2].clamp(0.0, 1.0) * 255.0).round() as u8,
        (rgba[3].clamp(0.0, 1.0) * 255.0).round() as u8,
    );
    let canonical_hex = format_rgba_hex(rgba);
    let draft_id = color_draft_id(ctx.source_path, &spec.name);
    let mut hex_buf = ui
        .ctx()
        .data_mut(|d| d.get_temp::<String>(draft_id))
        .unwrap_or_else(|| canonical_hex.clone());

    ui.horizontal(|ui| {
        if ui.color_edit_button_srgba(&mut srgba).changed() {
            let [r, g, b, a] = srgba.to_array();
            let next = [
                f64::from(r) / 255.0,
                f64::from(g) / 255.0,
                f64::from(b) / 255.0,
                f64::from(a) / 255.0,
            ];
            ui.ctx().data_mut(|d| d.remove::<String>(draft_id));
            emit_override(ctx, &spec.name, Value::Color(next));
        }
        let resp = ui.add(
            egui::TextEdit::singleline(&mut hex_buf)
                .desired_width(96.0)
                .font(egui::TextStyle::Monospace),
        );
        if resp.changed() {
            if let Ok(validated) = schema.validate_value(
                &spec.name,
                &Value::Str(hex_buf.trim().to_owned()),
                OutOfBoundsPolicy::Clamp,
            ) {
                ui.ctx().data_mut(|d| d.insert_temp(draft_id, hex_buf.clone()));
                emit_override(ctx, &spec.name, validated);
            } else {
                ui.ctx().data_mut(|d| d.insert_temp(draft_id, hex_buf.clone()));
            }
        } else if !resp.has_focus() && hex_buf != canonical_hex {
            ui.ctx().data_mut(|d| d.remove::<String>(draft_id));
        }
    });
}

fn format_rgba_hex(rgba: [f64; 4]) -> String {
    let r = (rgba[0].clamp(0.0, 1.0) * 255.0).round() as u8;
    let g = (rgba[1].clamp(0.0, 1.0) * 255.0).round() as u8;
    let b = (rgba[2].clamp(0.0, 1.0) * 255.0).round() as u8;
    let a = (rgba[3].clamp(0.0, 1.0) * 255.0).round() as u8;
    if a == 255 {
        format!("#{r:02x}{g:02x}{b:02x}")
    } else {
        format!("#{r:02x}{g:02x}{b:02x}{a:02x}")
    }
}

fn render_vec2_control(
    ui: &mut egui::Ui,
    spec: &InputSpec,
    current: Option<&Value>,
    ctx: &mut InspectorContext<'_>,
) {
    let mut v = match current {
        Some(Value::Vec2(arr)) => *arr,
        _ => [0.0, 0.0],
    };
    let mut changed = false;
    ui.horizontal(|ui| {
        changed |= ui.add(egui::DragValue::new(&mut v[0]).prefix("x: ").speed(0.5)).changed();
        changed |= ui.add(egui::DragValue::new(&mut v[1]).prefix("y: ").speed(0.5)).changed();
    });
    if changed {
        emit_override(ctx, &spec.name, Value::Vec2(v));
    }
}

fn render_vec3_control(
    ui: &mut egui::Ui,
    spec: &InputSpec,
    current: Option<&Value>,
    ctx: &mut InspectorContext<'_>,
) {
    let mut v = match current {
        Some(Value::Vec3(arr)) => *arr,
        _ => [0.0, 0.0, 0.0],
    };
    let mut changed = false;
    ui.horizontal(|ui| {
        changed |= ui.add(egui::DragValue::new(&mut v[0]).prefix("x: ").speed(0.5)).changed();
        changed |= ui.add(egui::DragValue::new(&mut v[1]).prefix("y: ").speed(0.5)).changed();
        changed |= ui.add(egui::DragValue::new(&mut v[2]).prefix("z: ").speed(0.5)).changed();
    });
    if changed {
        emit_override(ctx, &spec.name, Value::Vec3(v));
    }
}

fn render_structured_json_control(
    ui: &mut egui::Ui,
    schema: &WorkInputSchema,
    spec: &InputSpec,
    current: Option<&Value>,
    ctx: &mut InspectorContext<'_>,
) {
    let canonical = current
        .and_then(animatix::timeline::input_schema::value_to_json)
        .map(|j| j.to_string())
        .unwrap_or_else(|| match spec.ty {
            WorkInputType::List => "[]".to_owned(),
            _ => "{}".to_owned(),
        });
    let draft_id = json_draft_id(ctx.source_path, &spec.name);
    let err_id = json_err_id(ctx.source_path, &spec.name);
    let mut buf = ui
        .ctx()
        .data_mut(|d| d.get_temp::<String>(draft_id))
        .unwrap_or_else(|| canonical.clone());

    let resp = ui.add(
        egui::TextEdit::multiline(&mut buf)
            .desired_rows(2)
            .font(egui::TextStyle::Monospace),
    );
    if resp.changed() {
        ui.ctx().data_mut(|d| d.insert_temp(draft_id, buf.clone()));
        match parse_and_validate_structured_json(schema, &spec.name, &buf) {
            Ok(validated) => {
                ui.ctx().data_mut(|d| d.remove::<String>(err_id));
                emit_override(ctx, &spec.name, validated);
            },
            Err(err) => {
                ui.ctx().data_mut(|d| d.insert_temp(err_id, err));
            },
        }
    } else if !resp.has_focus()
        && ui.ctx().data_mut(|d| d.get_temp::<String>(err_id)).is_none()
        && buf != canonical
    {
        ui.ctx().data_mut(|d| d.remove::<String>(draft_id));
    }

    if let Some(err) = ui.ctx().data_mut(|d| d.get_temp::<String>(err_id)) {
        let warn_color = eparts::theme(ui).palette.status.warning;
        ui.label(RichText::new(err).small().color(warn_color));
    }
}

pub(crate) fn parse_and_validate_structured_json(
    schema: &WorkInputSchema,
    name: &str,
    raw_json: &str,
) -> Result<Value, String> {
    let parsed: serde_json::Value =
        serde_json::from_str(raw_json).map_err(|e| format!("JSON: {e}"))?;
    let untyped = animatix::timeline::input_schema::json_to_untyped_value(&parsed)?;
    schema
        .validate_value(name, &untyped, OutOfBoundsPolicy::Clamp)
        .map_err(|e| e.to_string())
}

pub(crate) fn color_draft_id(source_path: &Path, name: &str) -> egui::Id {
    egui::Id::unique(("work_input_color_draft", source_path, name))
}

pub(crate) fn json_draft_id(source_path: &Path, name: &str) -> egui::Id {
    egui::Id::unique(("work_input_json_draft", source_path, name))
}

pub(crate) fn json_err_id(source_path: &Path, name: &str) -> egui::Id {
    egui::Id::unique(("work_input_json_err", source_path, name))
}

pub(crate) fn clear_single_draft(ctx: &egui::Context, source_path: &Path, name: &str) {
    let c_id = color_draft_id(source_path, name);
    let j_id = json_draft_id(source_path, name);
    let e_id = json_err_id(source_path, name);
    ctx.data_mut(|d| {
        d.remove::<String>(c_id);
        d.remove::<String>(j_id);
        d.remove::<String>(e_id);
    });
}

fn clear_draft_buffers<'a>(
    ctx: &egui::Context,
    source_path: &Path,
    specs: impl IntoIterator<Item = &'a InputSpec>,
) {
    for spec in specs {
        clear_single_draft(ctx, source_path, &spec.name);
    }
}
