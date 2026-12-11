//! Palette and component-slot seed helpers for dark and light themes.
//!
//! Dark and light themes use independent accent and status palettes tuned for
//! contrast against their respective surfaces, while sharing the structural
//! derivation for `alert_levels` and `toast_levels`.

use egui::Color32;

use crate::tokens::{primitive as p, semantic};

use super::components::{alert_level_slots, toast_level_slots};
use super::palette::{Accent, Status};
use super::slots::{AlertSlots, ToastSlots};

/// Dark-mode Editorial accent roles, matching `semantic::accent`.
pub(super) fn dark_accent() -> Accent {
    Accent {
        primary: semantic::accent::PRIMARY,
        cyan: semantic::accent::CYAN,
        primary_hover: semantic::accent::PRIMARY_HOVER,
        primary_active: semantic::accent::PRIMARY_ACTIVE,
        faint: semantic::accent::faint(),
        ghost: semantic::accent::ghost(),
        subtle: semantic::accent::subtle(),
        hover: semantic::accent::hover(),
        strong: semantic::accent::strong(),
        selection: semantic::accent::selection(),
    }
}

/// Light-mode Editorial accent roles tuned for warm-paper surfaces.
pub(super) fn light_accent() -> Accent {
    let primary = p::LIGHT_AMBER_PRIMARY;
    Accent {
        primary,
        cyan: p::LIGHT_CYAN,
        primary_hover: p::LIGHT_AMBER_HOVER,
        primary_active: p::LIGHT_AMBER_ACTIVE,
        faint: Color32::from_rgba_unmultiplied(primary.r(), primary.g(), primary.b(), 31),
        ghost: Color32::from_rgba_unmultiplied(primary.r(), primary.g(), primary.b(), 80),
        subtle: Color32::from_rgba_unmultiplied(primary.r(), primary.g(), primary.b(), 120),
        hover: Color32::from_rgba_unmultiplied(primary.r(), primary.g(), primary.b(), 140),
        strong: Color32::from_rgba_unmultiplied(primary.r(), primary.g(), primary.b(), 200),
        selection: Color32::from_rgba_unmultiplied(primary.r(), primary.g(), primary.b(), 46),
    }
}

/// Dark-mode Editorial status roles, matching `semantic::status`.
pub(super) fn dark_status() -> Status {
    Status {
        success: semantic::status::SUCCESS,
        warning: semantic::status::WARNING,
        error: semantic::status::ERROR,
        info: semantic::status::INFO,
        playing_text: semantic::status::PLAYING_TEXT,
        diagnostic_error: semantic::status::DIAGNOSTIC_ERROR,
        diagnostic_warning: semantic::status::DIAGNOSTIC_WARNING,
        success_faint: semantic::status::success_faint(),
        success_ultra_faint: semantic::status::success_ultra_faint(),
        warning_subtle: semantic::status::warning_subtle(),
        error_faint: semantic::status::error_faint(),
        error_ultra_faint: semantic::status::error_ultra_faint(),
    }
}

/// Light-mode Editorial status roles tuned for warm-paper surfaces.
pub(super) fn light_status() -> Status {
    let success = p::LIGHT_EMERALD;
    let warning = p::LIGHT_GOLD;
    let error = p::LIGHT_CRIMSON;
    Status {
        success,
        warning,
        error,
        info: p::LIGHT_CYAN,
        playing_text: success,
        diagnostic_error: error,
        diagnostic_warning: warning,
        success_faint: Color32::from_rgba_unmultiplied(success.r(), success.g(), success.b(), 36),
        success_ultra_faint: Color32::from_rgba_unmultiplied(
            success.r(),
            success.g(),
            success.b(),
            20,
        ),
        warning_subtle: Color32::from_rgba_unmultiplied(warning.r(), warning.g(), warning.b(), 40),
        error_faint: p::LIGHT_CRIMSON_FAINT,
        error_ultra_faint: Color32::from_rgba_unmultiplied(error.r(), error.g(), error.b(), 20),
    }
}

/// Alert slots — derived from the theme's accent and status roles plus body text.
pub(super) fn alert_levels(accent: &Accent, status: &Status, text: Color32) -> AlertSlots {
    AlertSlots {
        info: alert_level_slots(accent.faint, status.info, text),
        success: alert_level_slots(status.success_faint, status.success, text),
        warning: alert_level_slots(status.warning_subtle, status.warning, text),
        error: alert_level_slots(status.error_faint, status.error, text),
    }
}

/// Toast slots — derived from the theme's surface/text/border and accent/status roles.
pub(super) fn toast_levels(
    accent: &Accent,
    status: &Status,
    surface: Color32,
    text: Color32,
    border: Color32,
) -> ToastSlots {
    ToastSlots {
        info: toast_level_slots(surface, text, border, accent.primary),
        success: toast_level_slots(surface, text, border, status.success),
        warning: toast_level_slots(surface, text, border, status.warning),
        error: toast_level_slots(surface, text, border, status.error),
    }
}
