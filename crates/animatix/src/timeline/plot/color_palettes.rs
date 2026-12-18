//! Dependency-free OKLab-interpolated scientific color palettes.
//!
//! Supports standard perceptually uniform sequential palettes (`viridis`,
//! `plasma`, `magma`, `inferno`, `cividis`, `turbo`, `grayscale`/`greyscale`),
//! diverging palettes (`coolwarm`, `rdbu`, `piyg`, `spectral`), `_r` reversals,
//! and custom stop lists or weighted stop tuples.

#[cfg(feature = "serde")]
use serde::{Deserialize, Serialize};

use crate::renderer::types::GradientStop;
use crate::timeline::property_track::Interpolate;

/// Whether a palette is sequential (monotonic) or diverging (centered around a
/// neutral midpoint).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
#[cfg_attr(feature = "serde", derive(Serialize, Deserialize))]
pub enum PaletteKind {
    #[default]
    Sequential,
    Diverging,
}

/// One stop on a [`ColorPalette`]: normalized offset in `[0.0, 1.0]` and sRGB
/// RGBA color in `[0.0, 1.0]`.
#[derive(Clone, Copy, Debug, PartialEq)]
#[cfg_attr(feature = "serde", derive(Serialize, Deserialize))]
pub struct ColorPaletteStop {
    pub offset: f32,
    pub color: [f32; 4],
}

/// A scientific color palette sampled via perceptual OKLab interpolation.
#[derive(Clone, Debug, PartialEq)]
#[cfg_attr(feature = "serde", derive(Serialize, Deserialize))]
pub struct ColorPalette {
    /// Canonical built-in name (including `_r` when reversed), or `None` for custom palettes.
    pub name: Option<String>,
    /// Sequential vs. diverging classification.
    pub kind: PaletteKind,
    /// Ordered control stops spanning `[0.0, 1.0]`.
    pub stops: Vec<ColorPaletteStop>,
}

impl Default for ColorPalette {
    fn default() -> Self {
        Self::from_name("viridis").expect("built-in viridis palette must exist")
    }
}

impl ColorPalette {
    /// Look up a built-in palette by name (case-insensitive), supporting `<name>_r`
    /// reversals. Returns `None` for unrecognized names.
    pub fn from_name(raw_name: &str) -> Option<Self> {
        let normalized = raw_name.trim().to_ascii_lowercase();
        let (base, reversed) = match normalized.strip_suffix("_r") {
            Some(stripped) => (stripped, true),
            None => (normalized.as_str(), false),
        };
        let (canonical, kind, rgb_stops): (&str, PaletteKind, &[[u8; 3]]) = match base {
            "viridis" => ("viridis", PaletteKind::Sequential, VIRIDIS_STOPS),
            "plasma" => ("plasma", PaletteKind::Sequential, PLASMA_STOPS),
            "magma" => ("magma", PaletteKind::Sequential, MAGMA_STOPS),
            "inferno" => ("inferno", PaletteKind::Sequential, INFERNO_STOPS),
            "cividis" => ("cividis", PaletteKind::Sequential, CIVIDIS_STOPS),
            "turbo" => ("turbo", PaletteKind::Sequential, TURBO_STOPS),
            "grayscale" | "greyscale" => ("grayscale", PaletteKind::Sequential, GRAYSCALE_STOPS),
            "coolwarm" => ("coolwarm", PaletteKind::Diverging, COOLWARM_STOPS),
            "rdbu" => ("rdbu", PaletteKind::Diverging, RDBU_STOPS),
            "piyg" => ("piyg", PaletteKind::Diverging, PIYG_STOPS),
            "spectral" => ("spectral", PaletteKind::Diverging, SPECTRAL_STOPS),
            _ => return None,
        };
        let mut palette = Self::from_rgb_u8(
            Some(if reversed {
                format!("{canonical}_r")
            } else {
                canonical.to_string()
            }),
            kind,
            rgb_stops,
        );
        if reversed {
            palette = palette.reversed();
        }
        Some(palette)
    }

    /// Build a custom sequential palette from evenly spaced RGBA colors.
    pub fn from_colors(colors: Vec<[f32; 4]>) -> Option<Self> {
        if colors.is_empty() {
            return None;
        }
        if colors.len() == 1 {
            return Some(Self {
                name: None,
                kind: PaletteKind::Sequential,
                stops: vec![
                    ColorPaletteStop {
                        offset: 0.0,
                        color: colors[0],
                    },
                    ColorPaletteStop {
                        offset: 1.0,
                        color: colors[0],
                    },
                ],
            });
        }
        let denom = (colors.len() - 1) as f32;
        let stops = colors
            .into_iter()
            .enumerate()
            .map(|(i, color)| ColorPaletteStop {
                offset: i as f32 / denom,
                color,
            })
            .collect();
        Some(Self {
            name: None,
            kind: PaletteKind::Sequential,
            stops,
        })
    }

    /// Build a custom sequential palette from `(offset, color)` pairs.
    /// Offsets are clamped to `[0.0, 1.0]` and sorted ascending.
    pub fn from_weighted_stops(mut weighted: Vec<(f32, [f32; 4])>) -> Option<Self> {
        if weighted.is_empty() {
            return None;
        }
        for (offset, _) in &mut weighted {
            *offset = if offset.is_finite() {
                offset.clamp(0.0, 1.0)
            } else {
                0.0
            };
        }
        weighted.sort_by(|a, b| a.0.total_cmp(&b.0));
        if weighted.len() == 1 {
            let color = weighted[0].1;
            return Some(Self {
                name: None,
                kind: PaletteKind::Sequential,
                stops: vec![
                    ColorPaletteStop { offset: 0.0, color },
                    ColorPaletteStop { offset: 1.0, color },
                ],
            });
        }
        let stops = weighted
            .into_iter()
            .map(|(offset, color)| ColorPaletteStop { offset, color })
            .collect();
        Some(Self {
            name: None,
            kind: PaletteKind::Sequential,
            stops,
        })
    }

    /// Whether this palette is classified as diverging.
    pub fn is_diverging(&self) -> bool {
        self.kind == PaletteKind::Diverging
    }

    /// Return a reversed copy of this palette (`offset -> 1.0 - offset`).
    pub fn reversed(&self) -> Self {
        let mut stops: Vec<ColorPaletteStop> = self
            .stops
            .iter()
            .rev()
            .map(|stop| ColorPaletteStop {
                offset: (1.0 - stop.offset).clamp(0.0, 1.0),
                color: stop.color,
            })
            .collect();
        stops.sort_by(|a, b| a.offset.total_cmp(&b.offset));
        Self {
            name: self.name.clone(),
            kind: self.kind,
            stops,
        }
    }

    /// Sample the palette at normalized `t` in `[0.0, 1.0]` using OKLab interpolation.
    pub fn sample(&self, t: f64) -> [f32; 4] {
        if self.stops.is_empty() {
            return [1.0, 1.0, 1.0, 1.0];
        }
        let t = if t.is_finite() {
            t.clamp(0.0, 1.0) as f32
        } else {
            0.0
        };
        if t <= self.stops[0].offset {
            return self.stops[0].color;
        }
        let last = self.stops.len() - 1;
        if t >= self.stops[last].offset {
            return self.stops[last].color;
        }
        // Binary search for the enclosing stop interval.
        let idx = self.stops.partition_point(|s| s.offset <= t);
        let lo = idx.saturating_sub(1);
        let hi = idx.min(last);
        if lo == hi {
            return self.stops[lo].color;
        }
        let a = self.stops[lo];
        let b = self.stops[hi];
        let span = b.offset - a.offset;
        if span <= f32::EPSILON {
            return b.color;
        }
        let frac = ((t - a.offset) / span).clamp(0.0, 1.0);
        lerp_oklab(a.color, b.color, frac)
    }

    /// Materialize evenly spaced [`GradientStop`]s sampled in OKLab for rendering
    /// smooth `Colorbar` strips.
    pub fn gradient_stops(&self, count: usize) -> Vec<GradientStop> {
        let n = count.max(2);
        let denom = (n - 1) as f64;
        (0..n)
            .map(|i| {
                let u = i as f64 / denom;
                GradientStop {
                    offset: u as f32,
                    color: self.sample(u),
                }
            })
            .collect()
    }

    fn from_rgb_u8(name: Option<String>, kind: PaletteKind, rgb: &[[u8; 3]]) -> Self {
        let denom = (rgb.len().saturating_sub(1)).max(1) as f32;
        let stops = rgb
            .iter()
            .enumerate()
            .map(|(i, &[r, g, b])| ColorPaletteStop {
                offset: i as f32 / denom,
                color: [r as f32 / 255.0, g as f32 / 255.0, b as f32 / 255.0, 1.0],
            })
            .collect();
        Self { name, kind, stops }
    }
}

impl Interpolate for ColorPalette {
    fn interpolate(&self, other: &Self, t: f32) -> Self {
        if t <= 0.0 {
            return self.clone();
        }
        if t >= 1.0 {
            return other.clone();
        }
        const BLEND_STOPS: usize = 17;
        let denom = (BLEND_STOPS - 1) as f64;
        let stops = (0..BLEND_STOPS)
            .map(|i| {
                let u = i as f64 / denom;
                let a = self.sample(u);
                let b = other.sample(u);
                ColorPaletteStop {
                    offset: u as f32,
                    color: lerp_oklab(a, b, t),
                }
            })
            .collect();
        Self {
            name: None,
            kind: if t < 0.5 { self.kind } else { other.kind },
            stops,
        }
    }
}

/// Convert a single sRGB channel in `[0, 1]` to linear light.
#[inline]
fn srgb_to_linear(c: f32) -> f32 {
    let c = c.clamp(0.0, 1.0);
    if c <= 0.04045 {
        c / 12.92
    } else {
        ((c + 0.055) / 1.055).powf(2.4)
    }
}

/// Convert a single linear-light channel in `[0, 1]` to sRGB.
#[inline]
fn linear_to_srgb(c: f32) -> f32 {
    let c = c.clamp(0.0, 1.0);
    if c <= 0.0031308 {
        12.92 * c
    } else {
        1.055 * c.powf(1.0 / 2.4) - 0.055
    }
}

/// Convert sRGB `[r, g, b]` in `[0, 1]` to Björn Ottosson's perceptual OKLab `[L, a, b]`.
#[allow(clippy::excessive_precision)]
pub fn srgb_to_oklab(rgb: [f32; 3]) -> [f32; 3] {
    let r = srgb_to_linear(rgb[0]);
    let g = srgb_to_linear(rgb[1]);
    let b = srgb_to_linear(rgb[2]);

    let l = 0.4122214708 * r + 0.5363325363 * g + 0.0514459929 * b;
    let m = 0.2119034982 * r + 0.6806995451 * g + 0.1073969566 * b;
    let s = 0.0883024619 * r + 0.2817188376 * g + 0.6299787005 * b;

    let l_ = l.cbrt();
    let m_ = m.cbrt();
    let s_ = s.cbrt();

    [
        0.2104542553 * l_ + 0.7936177850 * m_ - 0.0040720468 * s_,
        1.9779984951 * l_ - 2.4285922050 * m_ + 0.4505937099 * s_,
        0.0259040371 * l_ + 0.7827717662 * m_ - 0.8086757660 * s_,
    ]
}

/// Convert OKLab `[L, a, b]` back to clamped sRGB `[r, g, b]` in `[0, 1]`.
#[allow(clippy::excessive_precision)]
pub fn oklab_to_srgb(lab: [f32; 3]) -> [f32; 3] {
    let l_ = lab[0] + 0.3963377774 * lab[1] + 0.2158037573 * lab[2];
    let m_ = lab[0] - 0.1055613458 * lab[1] - 0.0638541728 * lab[2];
    let s_ = lab[0] - 0.0894841775 * lab[1] - 1.2914855480 * lab[2];

    let l = l_ * l_ * l_;
    let m = m_ * m_ * m_;
    let s = s_ * s_ * s_;

    let r = 4.0767416621 * l - 3.3077115913 * m + 0.2309699292 * s;
    let g = -1.2684380046 * l + 2.6097574011 * m - 0.3413193965 * s;
    let b = -0.0041960863 * l - 0.7034186147 * m + 1.7076147010 * s;

    [linear_to_srgb(r), linear_to_srgb(g), linear_to_srgb(b)]
}

/// Perceptually interpolate two sRGB RGBA colors in OKLab (linear alpha).
pub fn lerp_oklab(a: [f32; 4], b: [f32; 4], t: f32) -> [f32; 4] {
    let t = t.clamp(0.0, 1.0);
    if t <= 0.0 || a == b {
        return a;
    }
    if t >= 1.0 {
        return b;
    }
    let lab_a = srgb_to_oklab([a[0], a[1], a[2]]);
    let lab_b = srgb_to_oklab([b[0], b[1], b[2]]);
    let lab = [
        lab_a[0] + (lab_b[0] - lab_a[0]) * t,
        lab_a[1] + (lab_b[1] - lab_a[1]) * t,
        lab_a[2] + (lab_b[2] - lab_a[2]) * t,
    ];
    let [r, g, b_ch] = oklab_to_srgb(lab);
    let alpha = (a[3] + (b[3] - a[3]) * t).clamp(0.0, 1.0);
    [r, g, b_ch, alpha]
}

// ── Scientific palette control stops ─────────────────────────────────────────
// Evenly spaced 11-stop sRGB control tables derived from Matplotlib / ColorBrewer /
// Google Turbo reference LUTs, smoothly interpolated in OKLab between stops.

const VIRIDIS_STOPS: &[[u8; 3]] = &[
    [68, 1, 84],
    [72, 40, 120],
    [62, 74, 137],
    [49, 104, 142],
    [38, 130, 142],
    [31, 158, 137],
    [53, 183, 121],
    [109, 205, 89],
    [180, 222, 44],
    [253, 231, 37],
];

const PLASMA_STOPS: &[[u8; 3]] = &[
    [13, 8, 135],
    [70, 3, 159],
    [114, 1, 168],
    [156, 23, 158],
    [189, 55, 134],
    [216, 87, 107],
    [237, 121, 83],
    [251, 159, 58],
    [253, 202, 38],
    [240, 249, 33],
];

const MAGMA_STOPS: &[[u8; 3]] = &[
    [0, 0, 4],
    [24, 15, 62],
    [68, 15, 118],
    [114, 31, 129],
    [158, 47, 127],
    [205, 64, 113],
    [241, 96, 93],
    [253, 149, 103],
    [254, 201, 141],
    [252, 253, 191],
];

const INFERNO_STOPS: &[[u8; 3]] = &[
    [0, 0, 4],
    [27, 12, 65],
    [74, 12, 107],
    [120, 28, 109],
    [165, 44, 96],
    [207, 68, 70],
    [237, 105, 37],
    [251, 155, 6],
    [247, 209, 61],
    [252, 255, 164],
];

const CIVIDIS_STOPS: &[[u8; 3]] = &[
    [0, 32, 77],
    [0, 51, 111],
    [57, 72, 107],
    [87, 92, 109],
    [112, 113, 115],
    [138, 135, 121],
    [166, 157, 117],
    [195, 179, 105],
    [225, 204, 85],
    [253, 234, 69],
];

const TURBO_STOPS: &[[u8; 3]] = &[
    [48, 18, 59],
    [70, 107, 227],
    [40, 188, 235],
    [50, 242, 152],
    [164, 252, 60],
    [238, 207, 58],
    [251, 126, 33],
    [208, 47, 5],
    [122, 4, 3],
];

const GRAYSCALE_STOPS: &[[u8; 3]] = &[[0, 0, 0], [128, 128, 128], [255, 255, 255]];

const COOLWARM_STOPS: &[[u8; 3]] = &[
    [59, 76, 192],
    [98, 130, 234],
    [141, 176, 254],
    [184, 208, 249],
    [221, 221, 221],
    [245, 196, 173],
    [244, 154, 123],
    [222, 96, 77],
    [180, 4, 38],
];

const RDBU_STOPS: &[[u8; 3]] = &[
    [103, 0, 31],
    [178, 24, 43],
    [214, 96, 77],
    [244, 165, 130],
    [253, 219, 199],
    [247, 247, 247],
    [209, 229, 240],
    [146, 197, 222],
    [67, 147, 195],
    [33, 102, 172],
    [5, 48, 97],
];

const PIYG_STOPS: &[[u8; 3]] = &[
    [142, 1, 82],
    [197, 27, 125],
    [222, 119, 174],
    [241, 182, 218],
    [253, 224, 239],
    [247, 247, 247],
    [230, 245, 208],
    [184, 225, 134],
    [127, 188, 65],
    [77, 146, 33],
    [39, 100, 25],
];

const SPECTRAL_STOPS: &[[u8; 3]] = &[
    [158, 1, 66],
    [213, 62, 79],
    [244, 109, 67],
    [253, 174, 97],
    [254, 224, 139],
    [255, 255, 191],
    [230, 245, 152],
    [171, 221, 164],
    [102, 194, 165],
    [50, 136, 189],
    [94, 79, 162],
];
