//! Compact bitmask summarizing special draw categories present in a [`super::Scene`].

use super::{BlendMode, Draw};

/// Compact bitmask summarizing special draw categories present in a [`super::Scene`].
///
/// Maintained conservatively in O(1) as draws are recorded or appended so
/// renderers can skip O(N) scans over [`super::Scene::draws`] on plain 2D frames.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct SceneFlags(u8);

impl SceneFlags {
    /// No special draw categories present.
    pub const EMPTY: Self = Self(0);
    /// Scene contains at least one `Draw::Filter` or `Draw::Backdrop`.
    pub const HAS_EFFECTS: Self = Self(1 << 0);
    /// Scene contains at least one `Draw::Push` with a non-default blend mode.
    pub const HAS_BACKDROP_BLEND: Self = Self(1 << 1);
    /// Scene contains at least one `Draw::Spatial`.
    pub const HAS_SPATIAL: Self = Self(1 << 2);
    /// Scene contains at least one `Draw::Sampled`.
    pub const HAS_SAMPLED: Self = Self(1 << 3);
    /// Scene contains at least one `Draw::Texture`.
    pub const HAS_TEXTURE: Self = Self(1 << 4);
    /// Scene contains at least one `Draw::Filter`.
    pub const HAS_FILTER: Self = Self(1 << 5);
    /// Conservative mask covering all flags.
    pub const ALL: Self = Self(0b0011_1111);

    /// Whether every bit in `other` is set in `self`.
    #[inline]
    pub const fn contains(self, other: Self) -> bool {
        (self.0 & other.0) == other.0
    }

    /// Whether any bit in `other` is set in `self`.
    #[inline]
    pub const fn intersects(self, other: Self) -> bool {
        (self.0 & other.0) != 0
    }

    /// Bitwise union of two flag sets.
    #[inline]
    pub const fn union(self, other: Self) -> Self {
        Self(self.0 | other.0)
    }

    /// Whether no flags are set.
    #[inline]
    pub const fn is_empty(self) -> bool {
        self.0 == 0
    }

    /// Classify a single [`Draw`] into its flag bits.
    #[inline]
    pub fn from_draw(draw: &Draw) -> Self {
        match draw {
            Draw::Filter(_) => Self::HAS_EFFECTS.union(Self::HAS_FILTER),
            Draw::Backdrop(_) => Self::HAS_EFFECTS,
            Draw::Push {
                blend: Some(mode), ..
            } if *mode != BlendMode::default() => Self::HAS_BACKDROP_BLEND,
            Draw::Spatial { .. } => Self::HAS_SPATIAL,
            Draw::Sampled(_) => Self::HAS_SAMPLED,
            Draw::Texture { .. } => Self::HAS_TEXTURE,
            _ => Self::EMPTY,
        }
    }

    /// Compute flags by scanning a slice of draws.
    pub fn from_draws(draws: &[Draw]) -> Self {
        draws.iter().fold(Self::EMPTY, |acc, draw| acc.union(Self::from_draw(draw)))
    }
}
