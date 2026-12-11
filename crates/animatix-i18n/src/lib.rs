//! Embedded interface translations for Rust frontends.

pub mod diagnostics;

use std::sync::OnceLock;

pub use fluent_bundle::{FluentArgs, FluentValue};
use fluent_bundle::{FluentResource, concurrent::FluentBundle};
use unic_langid::LanguageIdentifier;

const EN_DIAGNOSTICS: &str = include_str!("../locales/en/diagnostics.ftl");
const ZH_DIAGNOSTICS: &str = include_str!("../locales/zh-Hans/diagnostics.ftl");
#[cfg(feature = "gui")]
const EN_GUI: &str = include_str!("../locales/en/gui.ftl");
#[cfg(feature = "gui")]
const ZH_GUI: &str = include_str!("../locales/zh-Hans/gui.ftl");

type Bundle = FluentBundle<FluentResource>;

/// The language of a display context.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub enum Language {
    /// The canonical English UI.
    #[default]
    English,
    /// The Simplified Chinese UI.
    SimplifiedChinese,
}

impl Language {
    /// Languages offered by the interface, in display order.
    pub const ALL: [Self; 2] = [Self::English, Self::SimplifiedChinese];

    /// Autonyms for the language switcher.
    pub const NAMES: [&str; 2] = ["English", "简体中文"];

    /// Stable value used by existing GUI settings.
    pub const fn key(self) -> &'static str {
        match self {
            Self::English => "en",
            Self::SimplifiedChinese => "zh-CN",
        }
    }

    /// Resolve a saved language key, accepting the Fluent locale identifier too.
    pub fn from_key(key: &str) -> Self {
        match key {
            "zh-CN" | "zh-Hans" => Self::SimplifiedChinese,
            _ => Self::English,
        }
    }

    /// The IETF locale identifier used by the catalog and web pages.
    pub const fn locale(self) -> &'static str {
        match self {
            Self::English => "en",
            Self::SimplifiedChinese => "zh-Hans",
        }
    }

    /// Format a message or a message attribute (using "message.attribute").
    ///
    /// English is the fallback for a missing value or failed format.
    pub fn format(self, key: &str, args: Option<&FluentArgs<'_>>) -> Option<String> {
        let (primary, english) = if key.starts_with("diagnostic-") {
            static EN: OnceLock<Bundle> = OnceLock::new();
            static ZH: OnceLock<Bundle> = OnceLock::new();
            let english = EN.get_or_init(|| load("en", EN_DIAGNOSTICS));
            let primary = match self {
                Self::English => english,
                Self::SimplifiedChinese => ZH.get_or_init(|| load("zh-Hans", ZH_DIAGNOSTICS)),
            };
            (primary, english)
        } else {
            #[cfg(feature = "gui")]
            {
                static EN: OnceLock<Bundle> = OnceLock::new();
                static ZH: OnceLock<Bundle> = OnceLock::new();
                let english = EN.get_or_init(|| load("en", EN_GUI));
                let primary = match self {
                    Self::English => english,
                    Self::SimplifiedChinese => ZH.get_or_init(|| load("zh-Hans", ZH_GUI)),
                };
                (primary, english)
            }
            #[cfg(not(feature = "gui"))]
            return None;
        };
        format_with_fallback(primary, english, key, args)
    }
}

fn format_with_fallback(
    primary: &Bundle,
    english: &Bundle,
    key: &str,
    args: Option<&FluentArgs<'_>>,
) -> Option<String> {
    format_pattern(primary, key, args).and_then(Result::ok).or_else(|| {
        (!std::ptr::eq(primary, english))
            .then(|| format_pattern(english, key, args).and_then(Result::ok))
            .flatten()
    })
}

fn pattern<'a>(bundle: &'a Bundle, key: &str) -> Option<&'a fluent_syntax::ast::Pattern<&'a str>> {
    let (id, attribute) = key.split_once('.').map_or((key, None), |(id, attr)| (id, Some(attr)));
    let message = bundle.get_message(id)?;
    match attribute {
        Some(attribute) => Some(message.get_attribute(attribute)?.value()),
        None => message.value(),
    }
}

fn format_pattern(
    bundle: &Bundle,
    key: &str,
    args: Option<&FluentArgs<'_>>,
) -> Option<Result<String, String>> {
    let pattern = pattern(bundle, key)?;
    let mut errors = Vec::new();
    let result = bundle.format_pattern(pattern, args, &mut errors);
    Some(if errors.is_empty() {
        Ok(result.into_owned())
    } else {
        Err(format!("{errors:?}"))
    })
}

/// Validate and canonicalize a project language tag before using it in resource paths.
pub fn normalize_locale(locale: &str) -> Result<String, String> {
    locale
        .parse::<LanguageIdentifier>()
        .map(|locale| locale.to_string())
        .map_err(|error| format!("invalid locale '{locale}': {error}"))
}

/// A Fluent catalog loaded from a project file or an embedded interface resource.
pub struct Catalog {
    bundle: Bundle,
    keys: Vec<String>,
}

impl Catalog {
    /// Parse a catalog and reject malformed or duplicate Fluent entries.
    pub fn load(locale: &str, source: &str) -> Result<Self, String> {
        let locale: LanguageIdentifier =
            locale.parse().map_err(|error| format!("invalid locale: {error}"))?;
        let mut bundle = Bundle::new_concurrent(vec![locale]);
        bundle.set_use_isolating(false);
        let resource = FluentResource::try_new(source.to_owned())
            .map_err(|(_, errors)| format!("invalid Fluent source: {errors:?}"))?;
        let mut keys = Vec::new();
        for entry in resource.entries() {
            if let fluent_syntax::ast::Entry::Message(message) = entry {
                if message.value.is_some() {
                    keys.push(message.id.name.to_owned());
                }
                for attribute in &message.attributes {
                    keys.push(format!("{}.{}", message.id.name, attribute.id.name));
                }
            }
        }
        bundle
            .add_resource(resource)
            .map_err(|errors| format!("invalid Fluent catalog: {errors:?}"))?;
        Ok(Self { bundle, keys })
    }

    /// Message values and attributes, identified by their original Fluent keys.
    pub fn keys(&self) -> impl Iterator<Item = &str> {
        self.keys.iter().map(String::as_str)
    }

    /// Whether the exact message value or attribute exists in this catalog.
    pub fn contains(&self, key: &str) -> bool {
        pattern(&self.bundle, key).is_some()
    }

    /// Format one pattern, distinguishing an absent key from a format error.
    pub fn format(
        &self,
        key: &str,
        args: Option<&FluentArgs<'_>>,
    ) -> Option<Result<String, String>> {
        format_pattern(&self.bundle, key, args)
    }
}

fn load(locale: &str, source: &str) -> Bundle {
    Catalog::load(locale, source).expect("valid embedded Fluent catalog").bundle
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn falls_back_by_value_or_attribute_and_keeps_authored_parameters() {
        let english =
            load("en", "only-en = English\ncontrol = Control\n    .hint = Open { $target }");
        let chinese = load("zh-Hans", "control = 控件");
        let mut args = FluentArgs::new();
        args.set("target", "镜头.amx");
        let translate = |key| format_with_fallback(&chinese, &english, key, Some(&args));
        assert_eq!(translate("control").as_deref(), Some("控件"));
        assert_eq!(translate("control.hint").as_deref(), Some("Open 镜头.amx"));
        assert_eq!(translate("only-en").as_deref(), Some("English"));
    }

    #[test]
    fn array_slice_fixit_is_localized_in_both_catalogs() {
        let english = Language::English
            .format("diagnostic-parse-array-slice", None)
            .expect("English array-slice diagnostic");
        let chinese = Language::SimplifiedChinese
            .format("diagnostic-parse-array-slice", None)
            .expect("Simplified Chinese array-slice diagnostic");
        assert!(english.contains("..="), "English fix-it suggests `..=`: {english}");
        assert!(chinese.contains("..="), "Chinese fix-it suggests `..=`: {chinese}");
        assert_ne!(english, chinese, "the Chinese catalog must translate the message");
    }

    #[cfg(feature = "gui")]
    #[test]
    fn both_embedded_catalogs_are_valid_and_use_existing_language_keys() {
        let chosen = Language::from_key("zh-CN");
        assert_eq!(chosen.key(), "zh-CN");
        assert_eq!(chosen, Language::from_key("zh-Hans"));
        assert_eq!(chosen.format("gui-settings-title", None).as_deref(), Some("设置"));
        assert_eq!(
            Language::default().format("gui-settings-title", None).as_deref(),
            Some("Settings")
        );
    }
}
