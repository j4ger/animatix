//! Authoritative mathematical constants and named color literals.
//!
//! Static typing, runtime environment loading, expression purity checks, and
//! HIR/VM lowering all derive from these tables so constant/color names and
//! values cannot drift across layers.

/// Unified theme color tokens accessible under `theme.color.*`.
pub const THEME_COLOR_TOKENS: &[&str] = &[
    "bg",
    "surface",
    "surface_raised",
    "surface_glass",
    "scrim",
    "ink",
    "ink_secondary",
    "ink_muted",
    "line",
    "line_subtle",
    "accent",
    "accent_2",
    "info",
    "ok",
    "warn",
    "danger",
];

/// Unified theme shape and spacing tokens accessible under `theme.shape.*`.
pub const THEME_SHAPE_TOKENS: &[&str] = &["margin", "gap", "inset", "radius", "stroke"];

/// Unified theme motion timing tokens accessible under `theme.motion.*`.
pub const THEME_MOTION_TOKENS: &[&str] = &["beat", "stagger"];

/// Built-in mathematical constants.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[repr(u8)]
pub enum MathConst {
    /// Archimedes' constant ($\pi$).
    Pi = 0,
    /// Full circle constant ($\tau = 2\pi$).
    Tau = 1,
    /// Euler's number ($e$).
    E = 2,
    /// Golden ratio ($\varphi = (1 + \sqrt{5}) / 2$).
    Phi = 3,
}

/// Golden ratio $\varphi = (1 + \sqrt{5}) / 2$.
#[allow(clippy::approx_constant)]
pub const PHI: f64 = 1.618_033_988_749_895;

impl MathConst {
    /// Every built-in mathematical constant, in canonical order.
    pub const ALL: &'static [Self] = &[Self::Pi, Self::Tau, Self::E, Self::Phi];

    /// Every accepted source identifier (canonical names and aliases).
    pub const ALL_NAMES: &'static [&'static str] =
        &["pi", "PI", "tau", "TAU", "two_pi", "e", "E", "phi", "PHI"];

    /// Canonical lowercase name.
    #[inline]
    pub const fn canonical_name(self) -> &'static str {
        match self {
            Self::Pi => "pi",
            Self::Tau => "tau",
            Self::E => "e",
            Self::Phi => "phi",
        }
    }

    /// All accepted source identifiers for this constant (including canonical name).
    #[inline]
    pub const fn names(self) -> &'static [&'static str] {
        match self {
            Self::Pi => &["pi", "PI"],
            Self::Tau => &["tau", "TAU", "two_pi"],
            Self::E => &["e", "E"],
            Self::Phi => &["phi", "PHI"],
        }
    }

    /// Numeric `f64` value of this constant.
    #[inline]
    pub const fn value(self) -> f64 {
        match self {
            Self::Pi => std::f64::consts::PI,
            Self::Tau => std::f64::consts::TAU,
            Self::E => std::f64::consts::E,
            Self::Phi => PHI,
        }
    }

    /// Resolve a bare or `std::`-qualified constant identifier.
    #[inline]
    pub fn from_name(name: &str) -> Option<Self> {
        let bare = name.strip_prefix("std::").unwrap_or(name);
        match bare {
            "pi" | "PI" => Some(Self::Pi),
            "tau" | "TAU" | "two_pi" => Some(Self::Tau),
            "e" | "E" => Some(Self::E),
            "phi" | "PHI" => Some(Self::Phi),
            _ => None,
        }
    }
}

/// Built-in named color literals.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[repr(u8)]
pub enum NamedColor {
    /// Pure red (`[1, 0, 0, 1]`).
    Red = 0,
    /// Pure green (`[0, 1, 0, 1]`).
    Green = 1,
    /// Pure blue (`[0, 0, 1, 1]`).
    Blue = 2,
    /// Opaque black (`[0, 0, 0, 1]`).
    Black = 3,
    /// Opaque white (`[1, 1, 1, 1]`).
    White = 4,
    /// Pure yellow (`[1, 1, 0, 1]`).
    Yellow = 5,
    /// Orange (`[1, 0.65, 0, 1]`).
    Orange = 6,
}

impl NamedColor {
    /// Every built-in named color, in canonical order.
    pub const ALL: &'static [Self] = &[
        Self::Red,
        Self::Green,
        Self::Blue,
        Self::Black,
        Self::White,
        Self::Yellow,
        Self::Orange,
    ];

    /// Canonical lowercase name.
    #[inline]
    pub const fn canonical_name(self) -> &'static str {
        match self {
            Self::Red => "red",
            Self::Green => "green",
            Self::Blue => "blue",
            Self::Black => "black",
            Self::White => "white",
            Self::Yellow => "yellow",
            Self::Orange => "orange",
        }
    }

    /// Uppercase constant alias.
    #[inline]
    pub const fn uppercase_name(self) -> &'static str {
        match self {
            Self::Red => "RED",
            Self::Green => "GREEN",
            Self::Blue => "BLUE",
            Self::Black => "BLACK",
            Self::White => "WHITE",
            Self::Yellow => "YELLOW",
            Self::Orange => "ORANGE",
        }
    }

    /// Normalized RGBA value in `[0.0, 1.0]`.
    #[inline]
    pub const fn rgba(self) -> [f64; 4] {
        match self {
            Self::Red => [1.0, 0.0, 0.0, 1.0],
            Self::Green => [0.0, 1.0, 0.0, 1.0],
            Self::Blue => [0.0, 0.0, 1.0, 1.0],
            Self::Black => [0.0, 0.0, 0.0, 1.0],
            Self::White => [1.0, 1.0, 1.0, 1.0],
            Self::Yellow => [1.0, 1.0, 0.0, 1.0],
            Self::Orange => [1.0, 0.65, 0.0, 1.0],
        }
    }

    /// Resolve a named color identifier (lowercase or uppercase).
    #[inline]
    pub fn from_name(name: &str) -> Option<Self> {
        match name {
            "red" | "RED" => Some(Self::Red),
            "green" | "GREEN" => Some(Self::Green),
            "blue" | "BLUE" => Some(Self::Blue),
            "black" | "BLACK" => Some(Self::Black),
            "white" | "WHITE" => Some(Self::White),
            "yellow" | "YELLOW" => Some(Self::Yellow),
            "orange" | "ORANGE" => Some(Self::Orange),
            _ => None,
        }
    }
}

/// Named color literals accepted by the runtime and static type layer.
pub const COLOR_NAMES: &[&str] = &[
    "red", "RED", "green", "GREEN", "blue", "BLUE", "black", "BLACK", "white", "WHITE", "yellow",
    "YELLOW", "orange", "ORANGE",
];

/// Named color literal values in RGBA order.
#[inline]
pub fn named_color_rgba(name: &str) -> Option<[f64; 4]> {
    NamedColor::from_name(name).map(NamedColor::rgba)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_math_const_name_resolves_and_matches_all_names() {
        let mut count = 0;
        for c in MathConst::ALL {
            for &name in c.names() {
                assert_eq!(MathConst::from_name(name), Some(*c));
                assert_eq!(MathConst::from_name(&format!("std::{name}")), Some(*c));
                assert!(MathConst::ALL_NAMES.contains(&name));
                count += 1;
            }
        }
        assert_eq!(count, MathConst::ALL_NAMES.len());
    }

    #[test]
    fn every_named_color_round_trips() {
        assert_eq!(COLOR_NAMES.len(), NamedColor::ALL.len() * 2);
        for c in NamedColor::ALL {
            assert_eq!(NamedColor::from_name(c.canonical_name()), Some(*c));
            assert_eq!(NamedColor::from_name(c.uppercase_name()), Some(*c));
            assert_eq!(named_color_rgba(c.canonical_name()), Some(c.rgba()));
            assert_eq!(named_color_rgba(c.uppercase_name()), Some(c.rgba()));
        }
    }
}
