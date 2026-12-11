//! Semantic token modules — the public color API for all UI code.
//!
//! Only the generic (domain-free) roles live here: `surface`, `text`, `accent`,
//! `status`, `border`, `overlay`.  App-specific roles (`canvas`, `timeline`,
//! `diagnostic`, `curve`, `editor`, `category`) are defined in
//! `animatix-gui/src/app/design_tokens/semantic.rs` and re-exported alongside
//! these generic modules so that existing paths like
//! `design_tokens::semantic::surface::BASE` continue to resolve.

use egui::Color32;

use super::primitive as p;

// ── Surface (6 levels) ──

pub mod surface {
    use super::*;

    /// Depth 0: window bottom layer (replaces BG_BASE).
    pub const BASE: Color32 = p::INK_950;
    /// Depth 1: panel background (replaces BG_PANEL).
    pub const PANEL: Color32 = p::INK_900;
    /// Depth 2: cards / floating surfaces (replaces BG_SURFACE).
    pub const SURFACE: Color32 = p::INK_850;
    /// Depth 3: widgets, inputs, buttons (replaces BG_WIDGET).
    pub const WIDGET: Color32 = p::INK_800;
    /// Depth 4: hover overlay (replaces BG_HOVER).
    pub const HOVER: Color32 = p::INK_700;
    /// Depth 4+: active / pressed (replaces BG_ACTIVE).
    pub const ACTIVE: Color32 = p::INK_600;

    /// Floating card / popup background (alpha).
    pub fn floating_card_bg() -> Color32 {
        Color32::from_rgba_unmultiplied(p::INK_900.r(), p::INK_900.g(), p::INK_900.b(), 235)
    }
}

// ── Text ──

pub mod text {
    use super::*;

    pub const PRIMARY: Color32 = p::CREAM_100;
    pub const SECONDARY: Color32 = p::SLATE_400;
    pub const MUTED: Color32 = p::SLATE_400;
    pub const DISABLED: Color32 = p::SLATE_600;

    /// Text on accent fills (explicit dark ink for contrast on warm amber).
    pub const ON_ACCENT: Color32 = Color32::from_rgb(9, 11, 15);

    pub fn faint() -> Color32 {
        Color32::from_rgba_unmultiplied(PRIMARY.r(), PRIMARY.g(), PRIMARY.b(), 80)
    }
    pub fn subtle() -> Color32 {
        Color32::from_rgba_unmultiplied(PRIMARY.r(), PRIMARY.g(), PRIMARY.b(), 160)
    }
    pub fn hover() -> Color32 {
        Color32::from_rgba_unmultiplied(PRIMARY.r(), PRIMARY.g(), PRIMARY.b(), 220)
    }
    pub fn dim() -> Color32 {
        Color32::from_rgba_unmultiplied(PRIMARY.r(), PRIMARY.g(), PRIMARY.b(), 180)
    }
}

// ── Accent ──

pub mod accent {
    use super::*;

    pub const PRIMARY: Color32 = p::EDITORIAL_AMBER_500;
    pub const CYAN: Color32 = p::EDITORIAL_CYAN_400;
    pub const PRIMARY_HOVER: Color32 = p::EDITORIAL_AMBER_400;
    pub const PRIMARY_ACTIVE: Color32 = p::EDITORIAL_AMBER_600;

    /// Pre-computed alpha variants.
    pub fn faint() -> Color32 {
        Color32::from_rgba_unmultiplied(PRIMARY.r(), PRIMARY.g(), PRIMARY.b(), 36)
    }
    pub fn ghost() -> Color32 {
        Color32::from_rgba_unmultiplied(PRIMARY.r(), PRIMARY.g(), PRIMARY.b(), 80)
    }
    pub fn subtle() -> Color32 {
        Color32::from_rgba_unmultiplied(PRIMARY.r(), PRIMARY.g(), PRIMARY.b(), 120)
    }
    pub fn hover() -> Color32 {
        Color32::from_rgba_unmultiplied(PRIMARY.r(), PRIMARY.g(), PRIMARY.b(), 140)
    }
    pub fn strong() -> Color32 {
        Color32::from_rgba_unmultiplied(PRIMARY.r(), PRIMARY.g(), PRIMARY.b(), 200)
    }
    pub fn selection() -> Color32 {
        Color32::from_rgba_unmultiplied(PRIMARY.r(), PRIMARY.g(), PRIMARY.b(), 56)
    }
}

// ── Status ──

pub mod status {
    use super::*;

    pub const SUCCESS: Color32 = p::GREEN_500;
    pub const WARNING: Color32 = p::EDITORIAL_GOLD_400;
    pub const ERROR: Color32 = p::EDITORIAL_CORAL_300;
    pub const INFO: Color32 = p::EDITORIAL_CYAN_400;

    pub const PLAYING_TEXT: Color32 = p::PLAYING_TEXT_RAW;
    pub const DIAGNOSTIC_ERROR: Color32 = p::DIAGNOSTIC_RED_RAW;
    pub const DIAGNOSTIC_WARNING: Color32 = p::DIAGNOSTIC_AMBER_RAW;

    pub fn success_faint() -> Color32 {
        Color32::from_rgba_unmultiplied(SUCCESS.r(), SUCCESS.g(), SUCCESS.b(), 60)
    }
    pub fn success_ultra_faint() -> Color32 {
        Color32::from_rgba_unmultiplied(SUCCESS.r(), SUCCESS.g(), SUCCESS.b(), 20)
    }
    pub fn warning_subtle() -> Color32 {
        Color32::from_rgba_unmultiplied(WARNING.r(), WARNING.g(), WARNING.b(), 120)
    }
    pub fn error_faint() -> Color32 {
        p::EDITORIAL_CORAL_900
    }
    pub fn error_ultra_faint() -> Color32 {
        Color32::from_rgba_unmultiplied(ERROR.r(), ERROR.g(), ERROR.b(), 20)
    }
}

// ── Borders ──

pub mod border {
    use super::*;

    /// Default hairline border (`rgba(255, 255, 255, 0.16)`).
    pub const DEFAULT: Color32 = Color32::from_rgba_premultiplied(41, 41, 41, 41);
    /// Strong / hover border (`rgba(255, 255, 255, 0.26)`).
    pub const HOVER: Color32 = Color32::from_rgba_premultiplied(66, 66, 66, 66);
    pub const FOCUS: Color32 = p::EDITORIAL_AMBER_500;
    /// Subtle divider stroke (`rgba(255, 255, 255, 0.09)`).
    pub const SUBTLE: Color32 = Color32::from_rgba_premultiplied(23, 23, 23, 23);
    /// 1px top edge highlight / rim bevel for elevated containers.
    pub const RIM_HIGHLIGHT: Color32 = Color32::from_rgba_premultiplied(24, 24, 24, 24);
}

// ── Lines (neutral grid/guide) ─────────────────────────────────────────

pub mod lines {
    use super::*;

    /// Grid line for dark surfaces (white, alpha 12).
    pub fn grid_line() -> Color32 {
        Color32::from_rgba_unmultiplied(255, 255, 255, 12)
    }
    /// Guide / reference line for dark surfaces (white, alpha 30).
    pub fn guide_line() -> Color32 {
        Color32::from_rgba_unmultiplied(255, 255, 255, 30)
    }
    /// Grid line for light surfaces (dark ink, alpha 20).
    pub fn grid_line_light() -> Color32 {
        Color32::from_rgba_unmultiplied(10, 12, 16, 20)
    }
    /// Guide line for light surfaces (dark ink, alpha 48).
    pub fn guide_line_light() -> Color32 {
        Color32::from_rgba_unmultiplied(10, 12, 16, 48)
    }
}

// ── Overlay ──

pub mod overlay {
    use super::*;

    pub fn backdrop() -> Color32 {
        Color32::from_rgba_unmultiplied(0, 0, 0, 120)
    }
    pub fn badge_bg() -> Color32 {
        Color32::from_rgba_unmultiplied(p::INK_950.r(), p::INK_950.g(), p::INK_950.b(), 220)
    }
    pub fn tooltip_bg() -> Color32 {
        Color32::from_rgba_unmultiplied(p::INK_950.r(), p::INK_950.g(), p::INK_950.b(), 235)
    }
    pub fn shadow_ambient() -> Color32 {
        Color32::from_rgba_unmultiplied(0, 0, 0, 40)
    }
    pub fn shadow_direct() -> Color32 {
        Color32::from_rgba_unmultiplied(0, 0, 0, 60)
    }
    /// Translucent floating HUD background (pill capsule over canvas).
    pub fn floating_hud_bg() -> Color32 {
        Color32::from_rgba_unmultiplied(p::INK_900.r(), p::INK_900.g(), p::INK_900.b(), 230)
    }
}
