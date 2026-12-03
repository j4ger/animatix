//! Typography roles and compatibility font-size constants.
//!
//! `TextRole` selects a font family and size; `FONT_SIZE_*` constants remain
//! available for callers that only need a size.

use egui::{FontDefinitions, FontFamily, FontId};

/// 11-level type scale with weight and tabular digit specialisations.
///
/// Each variant maps to a size and a font family (proportional, medium, semibold, or monospace).
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum TextRole {
    Display,
    Heading,
    Subheading,
    Title,
    Body,
    BodyMedium,
    BodyS,
    Caption,
    Mono,
    MonoDigits,
    Micro,
}

impl TextRole {
    /// Returns the `egui::FontId` for this role.
    pub fn font_id(&self) -> FontId {
        match self {
            Self::Display => FontId::new(26.0, FontFamily::Name("GeistSemiBold".into())),
            Self::Heading => FontId::new(20.0, FontFamily::Name("GeistSemiBold".into())),
            Self::Subheading => FontId::new(16.0, FontFamily::Name("GeistMedium".into())),
            Self::Title => FontId::new(14.0, FontFamily::Name("GeistMedium".into())),
            Self::Body => FontId::proportional(13.0),
            Self::BodyMedium => FontId::new(13.0, FontFamily::Name("GeistMedium".into())),
            Self::BodyS => FontId::proportional(12.0),
            Self::Caption => FontId::new(11.0, FontFamily::Name("GeistMedium".into())),
            Self::Mono => FontId::monospace(12.0),
            Self::MonoDigits => FontId::new(12.0, FontFamily::Name("JetBrainsMonoMedium".into())),
            Self::Micro => FontId::proportional(10.0),
        }
    }

    /// Returns the font size in pixels.
    pub const fn size(&self) -> f32 {
        match self {
            Self::Display => 26.0,
            Self::Heading => 20.0,
            Self::Subheading => 16.0,
            Self::Title => 14.0,
            Self::Body => 13.0,
            Self::BodyMedium => 13.0,
            Self::BodyS => 12.0,
            Self::Caption => 11.0,
            Self::Mono => 12.0,
            Self::MonoDigits => 12.0,
            Self::Micro => 10.0,
        }
    }
}

// ── Legacy font-size constants (for compatibility facade) ──

pub const FONT_SIZE_XS: f32 = TextRole::Micro.size();
pub const FONT_SIZE_S: f32 = TextRole::BodyS.size();
pub const FONT_SIZE_M: f32 = TextRole::Body.size();
pub const FONT_SIZE_L: f32 = TextRole::Title.size();
pub const FONT_SIZE_XL: f32 = TextRole::Heading.size();

/// Install the eparts font additions into an existing [`egui::FontDefinitions`].
///
/// This is deliberately an in-place operation. A host can install its own
/// faces and fallback fonts first, then call this function without losing
/// those definitions. The Phosphor regular face is installed as a fallback
/// and the named type-role families are completed from the host's current
/// proportional/monospace chains.
pub fn install_font_definitions(fonts: &mut FontDefinitions) {
    install_phosphor_fonts(fonts);
    install_font_families(fonts);
}

/// Install the regular Phosphor icon face into an existing font definition.
///
/// Repeated calls remain idempotent with respect to family ordering, which is
/// useful for hosts that reapply their font policy during setup or tests.
fn install_phosphor_fonts(fonts: &mut FontDefinitions) {
    egui_phosphor::add_to_fonts(fonts, egui_phosphor::Variant::Regular);
    for family in fonts.families.values_mut() {
        dedupe(family);
    }
}

/// Register fallback font aliases for named font families on an
/// [`egui::FontDefinitions`].
///
/// When running in a host app (like `animatix-gui`), custom TTFs (Geist, JetBrains Mono)
/// are installed for these names. In headless environments or tests where custom fonts
/// are not loaded, this ensures `FontFamily::Name` falls back gracefully to `Proportional`
/// or `Monospace` without panicking.
fn install_font_families(fonts: &mut FontDefinitions) {
    let prop_fonts = fonts.families.get(&FontFamily::Proportional).cloned().unwrap_or_default();
    let mono_fonts = fonts.families.get(&FontFamily::Monospace).cloned().unwrap_or_default();

    install_named_family(fonts, "GeistMedium", &prop_fonts);
    install_named_family(fonts, "GeistSemiBold", &prop_fonts);
    install_named_family(fonts, "JetBrainsMonoMedium", &mono_fonts);
}

fn install_named_family(fonts: &mut FontDefinitions, name: &str, fallbacks: &[String]) {
    let family_name = FontFamily::Name(name.to_owned().into());
    let mut family = fonts.families.get(&family_name).cloned().unwrap_or_default();

    // A host may provide a real face under the role name. Prefer that face,
    // but retain any host-provided family ordering after it.
    if fonts.font_data.contains_key(name) {
        family.retain(|font| font != name);
        family.insert(0, name.to_owned());
    }
    for fallback in fallbacks {
        if fallback != name && !family.contains(fallback) {
            family.push(fallback.clone());
        }
    }
    fonts.families.insert(family_name, family);
}

fn dedupe(family: &mut Vec<String>) {
    let mut seen = std::collections::BTreeSet::new();
    family.retain(|name| seen.insert(name.clone()));
}

/// Convenience to ensure standard font families are registered on a context.
pub fn register_font_families(ctx: &egui::Context) {
    let mut fonts = FontDefinitions::default();
    install_font_definitions(&mut fonts);
    ctx.set_fonts(fonts);
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;

    #[test]
    fn host_fonts_survive_alias_and_phosphor_installation() {
        let mut fonts = FontDefinitions::default();
        fonts
            .font_data
            .insert("HostRegular".to_owned(), Arc::new(egui::FontData::from_static(&[0; 16])));
        fonts
            .families
            .entry(FontFamily::Proportional)
            .or_default()
            .insert(0, "HostRegular".to_owned());

        install_font_definitions(&mut fonts);

        assert!(fonts.font_data.contains_key("HostRegular"));
        assert!(fonts.families[&FontFamily::Proportional].contains(&"HostRegular".to_owned()));
        assert!(fonts.font_data.contains_key("phosphor"));
        assert!(
            fonts.families[&FontFamily::Name("GeistMedium".into())]
                .contains(&"HostRegular".to_owned())
        );
    }

    #[test]
    fn repeated_install_does_not_duplicate_families() {
        let mut fonts = FontDefinitions::default();
        install_font_definitions(&mut fonts);
        install_font_definitions(&mut fonts);

        for family in fonts.families.values() {
            let unique = family.iter().collect::<std::collections::BTreeSet<_>>();
            assert_eq!(family.len(), unique.len());
        }
    }
}
