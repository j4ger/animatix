//! Raw palette — public so that app-specific token submodules in `animatix-gui`
//! can reference primitive entries through the `eparts::tokens::primitive` path.
//!
//! # Visibility
//! All entries are `pub` because the animatix-gui app-specific semantic
//! submodules (category, diagnostic, curve, editor, timeline, canvas) access
//! raw palette values directly via `super::primitive as p`.
//!
//! # Values
//! Matches the spec (docs/gui_design_language.md). Values are unchanged.

use egui::Color32;

// ── Core palette (Electric Indigo + Studio Status Accents) ──

pub const BLUE_600: Color32 = Color32::from_rgb(70, 94, 230);
pub const BLUE_500: Color32 = Color32::from_rgb(84, 110, 255);
pub const BLUE_400: Color32 = Color32::from_rgb(115, 138, 255);

pub const CYAN_500: Color32 = Color32::from_rgb(56, 189, 248);

pub const GREEN_500: Color32 = Color32::from_rgb(16, 185, 129);
pub const AMBER_500: Color32 = Color32::from_rgb(245, 158, 11);
pub const RED_500: Color32 = Color32::from_rgb(244, 63, 94);
pub const PURPLE_500: Color32 = Color32::from_rgb(168, 85, 247);

// ── Surface / text palette (Obsidian Studio) ──

pub const GRAY_950: Color32 = Color32::from_rgb(14, 16, 19);
pub const GRAY_900: Color32 = Color32::from_rgb(20, 23, 28);
pub const GRAY_850: Color32 = Color32::from_rgb(26, 30, 36);
pub const GRAY_800: Color32 = Color32::from_rgb(32, 36, 44);
pub const GRAY_700: Color32 = Color32::from_rgb(41, 47, 58);
pub const GRAY_600: Color32 = Color32::from_rgb(51, 59, 73);
pub const GRAY_500: Color32 = Color32::from_rgb(100, 116, 139);
pub const GRAY_400: Color32 = Color32::from_rgb(148, 163, 184);
pub const GRAY_100: Color32 = Color32::from_rgb(248, 250, 252);

// ── Editorial dark palette ──

pub const INK_950: Color32 = Color32::from_rgb(9, 11, 15);
pub const INK_900: Color32 = Color32::from_rgb(13, 17, 24);
pub const INK_850: Color32 = Color32::from_rgb(17, 21, 29);
pub const INK_800: Color32 = Color32::from_rgb(22, 27, 38);
pub const INK_700: Color32 = Color32::from_rgb(30, 37, 52);
pub const INK_600: Color32 = Color32::from_rgb(40, 49, 69);

pub const CREAM_100: Color32 = Color32::from_rgb(245, 242, 235);
pub const SLATE_400: Color32 = Color32::from_rgb(152, 162, 179);
pub const SLATE_600: Color32 = Color32::from_rgb(82, 91, 107);

pub const EDITORIAL_AMBER_400: Color32 = Color32::from_rgb(255, 192, 61);
pub const EDITORIAL_AMBER_500: Color32 = Color32::from_rgb(255, 173, 8);
pub const EDITORIAL_AMBER_600: Color32 = Color32::from_rgb(224, 150, 0);
pub const EDITORIAL_CYAN_400: Color32 = Color32::from_rgb(0, 205, 214);
pub const EDITORIAL_CORAL_300: Color32 = Color32::from_rgb(255, 182, 166);
pub const EDITORIAL_CORAL_900: Color32 = Color32::from_rgb(54, 29, 28);
pub const EDITORIAL_GOLD_400: Color32 = Color32::from_rgb(240, 191, 104);

// ── Editorial light palette ──

pub const PAPER_BASE: Color32 = Color32::from_rgb(248, 246, 240);
pub const PAPER_PANEL: Color32 = Color32::from_rgb(252, 251, 247);
pub const PAPER_SURFACE: Color32 = Color32::from_rgb(239, 236, 227);
pub const PAPER_WIDGET: Color32 = Color32::from_rgb(244, 241, 232);
pub const PAPER_HOVER: Color32 = Color32::from_rgb(230, 226, 214);
pub const PAPER_ACTIVE: Color32 = Color32::from_rgb(218, 212, 197);

pub const LIGHT_INK_PRIMARY: Color32 = Color32::from_rgb(20, 24, 32);
pub const LIGHT_INK_SECONDARY: Color32 = Color32::from_rgb(82, 93, 110);
pub const LIGHT_INK_DISABLED: Color32 = Color32::from_rgb(154, 160, 171);

pub const LIGHT_AMBER_PRIMARY: Color32 = Color32::from_rgb(184, 107, 0);
pub const LIGHT_AMBER_HOVER: Color32 = Color32::from_rgb(158, 91, 0);
pub const LIGHT_AMBER_ACTIVE: Color32 = Color32::from_rgb(130, 74, 0);
pub const LIGHT_CYAN: Color32 = Color32::from_rgb(0, 124, 133);
pub const LIGHT_CRIMSON: Color32 = Color32::from_rgb(166, 44, 28);
pub const LIGHT_CRIMSON_FAINT: Color32 = Color32::from_rgb(249, 229, 226);
pub const LIGHT_GOLD: Color32 = Color32::from_rgb(136, 96, 15);
pub const LIGHT_EMERALD: Color32 = Color32::from_rgb(15, 118, 80);

// ── Domain raw colors ──

/// Canvas background (separate from surface palette).
pub const CANVAS_BG: Color32 = Color32::from_rgb(8, 9, 11);

/// Diagnostic phase colors.
pub const DIAG_PARSE: Color32 = Color32::from_rgb(137, 180, 250);
pub const DIAG_RESOLVE: Color32 = Color32::from_rgb(180, 190, 254);
pub const DIAG_COMPILE: Color32 = Color32::from_rgb(203, 166, 126);

/// Playing indicator text.
pub const PLAYING_TEXT_RAW: Color32 = Color32::from_rgb(216, 249, 235);

/// Diagnostic status (non-phase) colors.
pub const DIAGNOSTIC_RED_RAW: Color32 = Color32::from_rgb(255, 136, 136);
pub const DIAGNOSTIC_AMBER_RAW: Color32 = Color32::from_rgb(255, 214, 102);

/// Curve editor.
pub const CURVE_GREEN_RAW: Color32 = Color32::from_rgb(100, 255, 100);
pub const CURVE_BLUE_RAW: Color32 = Color32::from_rgb(80, 140, 255);
pub const CURVE_GRAY_RAW: Color32 = Color32::from_rgb(200, 200, 200);

/// Keyframe flash.
pub const KF_FLASH_RAW: Color32 = Color32::from_rgb(255, 200, 50);

/// Insertion palette snippet highlight.
pub const SNIPPET_BLUE_RAW: Color32 = Color32::from_rgb(108, 153, 187);
