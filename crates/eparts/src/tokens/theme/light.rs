use egui::{Color32, Shadow};

use crate::tokens::{primitive as p, semantic};

use super::components::{ComponentSlots, Components};
use super::elevation::Elevation;
use super::model::Theme;
use super::palette::{Accent, Border, Lines, Overlay, Palette, Status, Surface, Text};
use super::seeds;
use super::slots::{
    ButtonSlots, ButtonStateSlots, ColorPickerSlots, EasingCurveSlots, Fill, InputSlots, ListSlots,
    MenuItemSlots, ProgressSlots, ScrollbarSlots, SkeletonSlots, Slot, TabSlot, TabSlots, TagSlots,
    ToggleSlots,
};

impl Theme {
    /// Hand-authored Editorial warm-paper light-mode palette.
    ///
    /// Light-mode surfaces, text, borders, accents, and status roles are all
    /// tuned specifically for warm-paper legibility rather than sharing dark
    /// mode's high-luminance amber/coral accents.
    pub fn light() -> Self {
        let paint = LightPaint {
            base: p::PAPER_BASE,
            panel: p::PAPER_PANEL,
            surface: p::PAPER_SURFACE,
            widget: p::PAPER_WIDGET,
            hover: p::PAPER_HOVER,
            active: p::PAPER_ACTIVE,
            primary: p::LIGHT_INK_PRIMARY,
            secondary: p::LIGHT_INK_SECONDARY,
            muted: p::LIGHT_INK_SECONDARY,
            disabled: p::LIGHT_INK_DISABLED,
            on_accent: Color32::WHITE,
            border_subtle: Color32::from_rgba_unmultiplied(
                p::LIGHT_INK_PRIMARY.r(),
                p::LIGHT_INK_PRIMARY.g(),
                p::LIGHT_INK_PRIMARY.b(),
                31,
            ),
            border_default: Color32::from_rgba_unmultiplied(
                p::LIGHT_INK_PRIMARY.r(),
                p::LIGHT_INK_PRIMARY.g(),
                p::LIGHT_INK_PRIMARY.b(),
                56,
            ),
            border_strong: Color32::from_rgba_unmultiplied(
                p::LIGHT_INK_PRIMARY.r(),
                p::LIGHT_INK_PRIMARY.g(),
                p::LIGHT_INK_PRIMARY.b(),
                87,
            ),
            danger_active: Color32::from_rgb(138, 35, 22),
            badge_bg: Color32::from_rgba_unmultiplied(
                p::PAPER_BASE.r(),
                p::PAPER_BASE.g(),
                p::PAPER_BASE.b(),
                235,
            ),
            tooltip_bg: Color32::from_rgba_unmultiplied(
                p::PAPER_PANEL.r(),
                p::PAPER_PANEL.g(),
                p::PAPER_PANEL.b(),
                245,
            ),
        };
        let accent = seeds::light_accent();
        let status = seeds::light_status();

        Self {
            palette: light_palette(&paint, accent, status),
            components: light_components(&paint, &accent, &status),
            elevation: light_elevation(),
        }
    }
}

/// Build the light-mode palette from the authored paint colors.
fn light_palette(p: &LightPaint, accent: Accent, status: Status) -> Palette {
    Palette {
        surface: Surface {
            base: p.base,
            panel: p.panel,
            surface: p.surface,
            widget: p.widget,
            hover: p.hover,
            active: p.active,
            floating_card_bg: Color32::from_rgba_unmultiplied(
                p.panel.r(),
                p.panel.g(),
                p.panel.b(),
                245,
            ),
        },
        text: Text {
            primary: p.primary,
            secondary: p.secondary,
            muted: p.muted,
            disabled: p.disabled,
            on_accent: p.on_accent,
            faint: Color32::from_rgba_unmultiplied(p.primary.r(), p.primary.g(), p.primary.b(), 80),
            subtle: Color32::from_rgba_unmultiplied(
                p.primary.r(),
                p.primary.g(),
                p.primary.b(),
                140,
            ),
            hover: Color32::from_rgba_unmultiplied(
                p.primary.r(),
                p.primary.g(),
                p.primary.b(),
                200,
            ),
            dim: Color32::from_rgba_unmultiplied(p.primary.r(), p.primary.g(), p.primary.b(), 150),
        },
        accent,
        status,
        border: Border {
            default: p.border_default,
            strong: p.border_strong,
            focus: accent.primary,
            subtle: p.border_subtle,
            rim_highlight: Color32::from_rgba_unmultiplied(255, 255, 255, 80),
        },
        overlay: Overlay {
            backdrop: Color32::from_rgba_unmultiplied(
                p.primary.r(),
                p.primary.g(),
                p.primary.b(),
                140,
            ),
            badge_bg: p.badge_bg,
            tooltip_bg: p.tooltip_bg,
            shadow_ambient: Color32::from_rgba_unmultiplied(0, 0, 0, 30),
            shadow_direct: Color32::from_rgba_unmultiplied(0, 0, 0, 50),
            floating_hud_bg: Color32::from_rgba_unmultiplied(
                p.panel.r(),
                p.panel.g(),
                p.panel.b(),
                235,
            ),
        },
        // White-alpha lines are invisible on a near-white surface; light
        // surfaces need dark ink instead.
        lines: Lines {
            grid: semantic::lines::grid_line_light(),
            guide: semantic::lines::guide_line_light(),
        },
    }
}

/// Build the light-mode component slots from the authored paint colors.
fn light_components(p: &LightPaint, accent: &Accent, status: &Status) -> Components {
    let slots = light_component_slots(p, accent, status);
    Components {
        button: light_button_slots(p, accent, status),
        list: ListSlots {
            even: Fill {
                bg: p.surface,
                fg: p.primary,
            },
            odd: Fill {
                bg: p.widget,
                fg: p.primary,
            },
            selected: Fill {
                bg: accent.selection,
                fg: p.primary,
            },
            hover: Fill {
                bg: p.hover,
                fg: p.primary,
            },
        },
        tab: TabSlots {
            active: TabSlot {
                bg: p.surface,
                fg: p.primary,
                indicator: accent.primary,
            },
            inactive: TabSlot {
                bg: p.widget,
                fg: p.secondary,
                indicator: Color32::TRANSPARENT,
            },
            hover: TabSlot {
                bg: p.hover,
                fg: p.primary,
                indicator: Color32::TRANSPARENT,
            },
        },
        menu_item: MenuItemSlots {
            normal: Slot {
                bg: Color32::TRANSPARENT,
                fg: p.primary,
                border: Color32::TRANSPARENT,
            },
            hover: Slot {
                bg: p.hover,
                fg: p.primary,
                border: Color32::TRANSPARENT,
            },
            active: Slot {
                bg: p.active,
                fg: p.primary,
                border: Color32::TRANSPARENT,
            },
            disabled: Slot {
                bg: Color32::TRANSPARENT,
                fg: p.disabled,
                border: Color32::TRANSPARENT,
            },
        },
        input: InputSlots {
            normal: Slot {
                bg: p.widget,
                fg: p.primary,
                border: p.border_default,
            },
            hover: Slot {
                bg: p.widget,
                fg: p.primary,
                border: p.border_strong,
            },
            focus: Slot {
                bg: p.widget,
                fg: p.primary,
                border: accent.primary,
            },
            invalid: Slot {
                bg: p.widget,
                fg: p.primary,
                border: status.error,
            },
            disabled: Slot {
                bg: p.widget,
                fg: p.disabled,
                border: p.border_default,
            },
        },
        scrollbar: ScrollbarSlots {
            thumb: p.border_strong,
            thumb_hover: accent.primary,
        },
        toggle: slots.toggle,
        progress: slots.progress,
        badge: slots.badge,
        tag: slots.tag,
        kbd: slots.kbd,
        tooltip: slots.tooltip,
        alert: slots.alert,
        toast: slots.toast,
        skeleton: slots.skeleton,
        color_picker: slots.color_picker,
        easing_curve: slots.easing_curve,
    }
}

/// Build the light-mode elevation shadows.
fn light_elevation() -> Elevation {
    Elevation {
        // Light: raised shadow — slightly stronger offset/blur for light bg
        raised: Shadow {
            offset: [0, 3],
            blur: 6,
            spread: 0,
            color: Color32::from_rgba_unmultiplied(0, 0, 0, 50),
        },
        // Light: overlay shadow — larger for dialog/modal
        overlay: Shadow {
            offset: [0, 12],
            blur: 32,
            spread: 0,
            color: Color32::from_rgba_unmultiplied(0, 0, 0, 60),
        },
    }
}

fn light_button_slots(p: &LightPaint, accent: &Accent, status: &Status) -> ButtonSlots {
    let transparent = Color32::TRANSPARENT;
    let a = accent.primary;
    let a_hover = accent.primary_hover;
    let a_active = accent.primary_active;
    let focus = Slot {
        bg: transparent,
        fg: transparent,
        border: a,
    };
    ButtonSlots {
        primary: ButtonStateSlots {
            normal: Slot {
                bg: a,
                fg: p.on_accent,
                border: a,
            },
            hover: Slot {
                bg: a_hover,
                fg: p.on_accent,
                border: a_hover,
            },
            active: Slot {
                bg: a_active,
                fg: p.on_accent,
                border: a_active,
            },
            selected: Slot {
                bg: a_active,
                fg: p.on_accent,
                border: a_active,
            },
            disabled: Slot {
                bg: p.widget,
                fg: p.disabled,
                border: p.widget,
            },
            focus,
        },
        secondary: ButtonStateSlots {
            normal: Slot {
                bg: p.widget,
                fg: p.primary,
                border: p.border_default,
            },
            hover: Slot {
                bg: p.hover,
                fg: p.primary,
                border: a,
            },
            active: Slot {
                bg: p.active,
                fg: p.primary,
                border: a,
            },
            selected: Slot {
                bg: p.active,
                fg: p.primary,
                border: a,
            },
            disabled: Slot {
                bg: p.widget,
                fg: p.disabled,
                border: p.border_default,
            },
            focus,
        },
        ghost: ButtonStateSlots {
            normal: Slot {
                bg: transparent,
                fg: p.secondary,
                border: transparent,
            },
            hover: Slot {
                bg: p.hover,
                fg: p.primary,
                border: transparent,
            },
            active: Slot {
                bg: p.active,
                fg: a,
                border: transparent,
            },
            selected: Slot {
                bg: p.active,
                fg: a,
                border: a,
            },
            disabled: Slot {
                bg: transparent,
                fg: p.disabled,
                border: transparent,
            },
            focus,
        },
        icon: ButtonStateSlots {
            normal: Slot {
                bg: transparent,
                fg: p.secondary,
                border: transparent,
            },
            hover: Slot {
                bg: p.hover,
                fg: p.primary,
                border: a,
            },
            active: Slot {
                bg: p.active,
                fg: p.primary,
                border: a,
            },
            selected: Slot {
                bg: p.active,
                fg: p.primary,
                border: a,
            },
            disabled: Slot {
                bg: transparent,
                fg: p.disabled,
                border: transparent,
            },
            focus,
        },
        danger: ButtonStateSlots {
            normal: Slot {
                bg: status.error_faint,
                fg: status.error,
                border: Color32::from_rgb(217, 107, 91),
            },
            hover: Slot {
                bg: status.error,
                fg: p.on_accent,
                border: status.error,
            },
            active: Slot {
                bg: p.danger_active,
                fg: p.on_accent,
                border: p.danger_active,
            },
            selected: Slot {
                bg: status.error,
                fg: p.on_accent,
                border: status.error,
            },
            disabled: Slot {
                bg: p.widget,
                fg: p.disabled,
                border: p.widget,
            },
            focus,
        },
    }
}

/// Light-mode inputs the palette and component slots need. Threading these
/// avoids re-deriving the light palette inside the seeding functions (the
/// palette is authored once in `Theme::light()`).
struct LightPaint {
    base: Color32,
    panel: Color32,
    surface: Color32,
    widget: Color32,
    hover: Color32,
    active: Color32,
    primary: Color32,
    secondary: Color32,
    muted: Color32,
    disabled: Color32,
    on_accent: Color32,
    border_subtle: Color32,
    border_default: Color32,
    border_strong: Color32,
    badge_bg: Color32,
    tooltip_bg: Color32,
    danger_active: Color32,
}

fn light_component_slots(p: &LightPaint, accent: &Accent, status: &Status) -> ComponentSlots {
    let transparent = Color32::TRANSPARENT;
    ComponentSlots {
        toggle: ToggleSlots {
            checked: Slot {
                bg: accent.primary,
                fg: p.on_accent,
                border: accent.primary,
            },
            unchecked: Slot {
                bg: p.widget,
                fg: p.on_accent,
                border: p.border_default,
            },
            hover: Slot {
                bg: p.hover,
                fg: p.on_accent,
                border: accent.primary,
            },
            disabled: Slot {
                bg: p.widget,
                fg: p.disabled,
                border: p.border_default,
            },
            thumb: p.on_accent,
            mark: p.on_accent,
        },
        progress: ProgressSlots {
            track: p.widget,
            fill: accent.primary,
            label: p.primary,
            label_on_fill: p.on_accent,
        },
        badge: Slot {
            bg: p.badge_bg,
            fg: accent.primary,
            border: transparent,
        },
        tag: TagSlots {
            normal: Slot {
                bg: p.widget,
                fg: p.primary,
                border: p.border_default,
            },
            hover: Slot {
                bg: p.hover,
                fg: p.primary,
                border: accent.primary,
            },
        },
        kbd: Slot {
            bg: p.badge_bg,
            fg: p.secondary,
            border: p.border_default,
        },
        tooltip: Slot {
            bg: p.tooltip_bg,
            fg: p.primary,
            border: p.border_default,
        },
        alert: seeds::alert_levels(accent, status, p.primary),
        toast: seeds::toast_levels(accent, status, p.surface, p.primary, p.border_default),
        skeleton: SkeletonSlots {
            base: p.widget,
            shimmer: accent.primary,
        },
        color_picker: ColorPickerSlots {
            swatch_border: p.border_default,
            swatch_hover: p.border_strong,
            checker_light: Color32::WHITE,
            checker_dark: p.disabled,
        },
        easing_curve: EasingCurveSlots {
            bg: p.base,
            grid: semantic::lines::grid_line_light(),
            curve: accent.primary,
            handle: accent.primary,
            handle_active: status.warning,
        },
    }
}
