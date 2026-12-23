//! Scientific color-scale domains, out-of-range policies, expression parsing,
//! and live `Graph` / plot color-scale resolution.

#[cfg(feature = "serde")]
use serde::{Deserialize, Serialize};

use super::color_palettes::ColorPalette;
use super::{FuncSource, PlotFuncRef, ProceduralPlot, ProceduralPlotKind};
use crate::ast::Expr;
use crate::diagnostics::{Diagnostic, DiagnosticCode, DiagnosticPhase};
use crate::timeline::property_track::{Interpolate, PropertyTrack};
use crate::timeline::utils::{evaluate_expr, resolve_color_in_env};
use crate::timeline::{EntityId, Environment, Timeline, Value};

/// How a plot's scalar values are mapped to the `[0, 1]` palette interval.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
#[cfg_attr(feature = "serde", derive(Serialize, Deserialize))]
pub enum ColorDomainSpec {
    /// Automatically compute `[min, max]` from finite data; diverging palettes
    /// with zero-crossing data auto-center to `[-max_abs, max_abs]`.
    #[default]
    Auto,
    /// Center symmetrically around zero: `[-max_abs, max_abs]`.
    Symmetric,
    /// Explicit fixed `[min, max]` domain.
    Fixed([f64; 2]),
}

impl Interpolate for ColorDomainSpec {
    fn interpolate(&self, other: &Self, t: f32) -> Self {
        match (*self, *other) {
            (Self::Fixed([a0, a1]), Self::Fixed([b0, b1])) => {
                let u = f64::from(t.clamp(0.0, 1.0));
                Self::Fixed([a0 + (b0 - a0) * u, a1 + (b1 - a1) * u])
            },
            _ => {
                if t < 1.0 {
                    *self
                } else {
                    *other
                }
            },
        }
    }
}

/// How values outside `[domain[0], domain[1]]` are handled.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
#[cfg_attr(feature = "serde", derive(Serialize, Deserialize))]
pub enum OutOfRangePolicy {
    /// Clamp out-of-range finite values to the endpoint palette colors.
    #[default]
    Clamp,
    /// Mask / omit out-of-range samples.
    Mask,
}

impl Interpolate for OutOfRangePolicy {
    fn interpolate(&self, other: &Self, t: f32) -> Self {
        if t < 1.0 { *self } else { *other }
    }
}

/// Snapshot of authored color-scale properties at a single timestamp.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ColorScaleConfig {
    pub palette: Option<ColorPalette>,
    pub domain: Option<ColorDomainSpec>,
    pub out_of_range: Option<OutOfRangePolicy>,
}

impl ColorScaleConfig {
    /// True if any color-scale property was explicitly authored.
    pub fn is_active(&self) -> bool {
        self.palette.is_some() || self.domain.is_some() || self.out_of_range.is_some()
    }
}

/// Keyframed color-scale tracks stored on `PlotPayload` for `Graph`, field plots,
/// and `Colorbar`.
#[derive(Clone, Debug, Default)]
#[cfg_attr(feature = "serde", derive(Serialize, Deserialize))]
pub struct ColorScaleTracks {
    pub palette: Option<PropertyTrack<ColorPalette>>,
    pub domain: Option<PropertyTrack<ColorDomainSpec>>,
    pub out_of_range: Option<PropertyTrack<OutOfRangePolicy>>,
}

impl ColorScaleTracks {
    /// True if any color-scale track is present.
    pub fn has_any(&self) -> bool {
        self.palette.is_some() || self.domain.is_some() || self.out_of_range.is_some()
    }

    /// True if any color-scale track carries keyframes beyond a single static value.
    pub fn has_keyframes(&self) -> bool {
        self.palette.as_ref().is_some_and(|t| t.keyframes.len() > 1)
            || self.domain.as_ref().is_some_and(|t| t.keyframes.len() > 1)
            || self.out_of_range.as_ref().is_some_and(|t| t.keyframes.len() > 1)
    }

    /// Evaluate the authored color-scale configuration at `time_ms`.
    pub fn evaluate(&self, time_ms: u64) -> ColorScaleConfig {
        ColorScaleConfig {
            palette: self.palette.as_ref().map(|t| t.evaluate(time_ms)),
            domain: self.domain.as_ref().map(|t| t.evaluate(time_ms)),
            out_of_range: self.out_of_range.as_ref().map(|t| t.evaluate(time_ms)),
        }
    }
}

/// Fully resolved scientific color scale ready for mapping values or rendering
/// a synchronized `Colorbar`.
#[derive(Clone, Debug, PartialEq)]
pub struct ResolvedColorScale {
    pub palette: ColorPalette,
    pub domain: [f64; 2],
    pub out_of_range: OutOfRangePolicy,
    pub is_diverging: bool,
}

impl ResolvedColorScale {
    /// Normalize a scalar value to `[0.0, 1.0]`, returning `None` for non-finite
    /// values or out-of-range values under [`OutOfRangePolicy::Mask`].
    pub fn normalize(&self, value: f64) -> Option<f64> {
        if !value.is_finite() {
            return None;
        }
        let [min, max] = self.domain;
        if self.out_of_range == OutOfRangePolicy::Mask && (value < min || value > max) {
            return None;
        }
        if (max - min).abs() <= f64::EPSILON {
            return Some(0.5);
        }
        let range = max - min;
        let norm = if range.is_finite() {
            (value - min) / range
        } else {
            (value * 0.5 - min * 0.5) / (max * 0.5 - min * 0.5)
        };
        Some(norm.clamp(0.0, 1.0))
    }

    /// Map a scalar value through the resolved domain and OKLab palette.
    /// Returns `None` when masked/omitted or non-finite.
    pub fn map_value(&self, value: f64) -> Option<[f32; 4]> {
        let t = self.normalize(value)?;
        Some(self.palette.sample(t))
    }

    /// Pre-bake an RGBA8 lookup table with `alpha_mul` pre-applied for fast
    /// per-sample mapping on scalar field grids.
    pub(crate) fn build_rgba8_lut(&self, alpha_mul: f32) -> ColorScaleLut {
        let [min, max] = self.domain;
        let is_degenerate = (max - min).abs() <= f64::EPSILON;
        let is_mask = self.out_of_range == OutOfRangePolicy::Mask;

        let (domain, under, over) = if !min.is_finite() || !max.is_finite() {
            let fallback = rgba_to_peniko_rgba8(self.palette.sample(0.0), alpha_mul);
            let oob = if is_mask { None } else { Some(fallback) };
            (
                DomainMap::Degenerate {
                    min,
                    max,
                    mid: fallback,
                },
                oob,
                oob,
            )
        } else if is_degenerate {
            let mid = rgba_to_peniko_rgba8(self.palette.sample(0.5), alpha_mul);
            let oob = if is_mask { None } else { Some(mid) };
            (DomainMap::Degenerate { min, max, mid }, oob, oob)
        } else if min > max {
            if is_mask {
                (DomainMap::AlwaysMasked, None, None)
            } else {
                let range = max - min;
                let (half_scale, eff_range) = if range.is_finite() {
                    (false, range)
                } else {
                    (true, max * 0.5 - min * 0.5)
                };
                let lo_color = rgba_to_peniko_rgba8(self.palette.sample(0.0), alpha_mul);
                let hi_color = rgba_to_peniko_rgba8(self.palette.sample(1.0), alpha_mul);
                (
                    DomainMap::Inverted {
                        min,
                        max,
                        half_scale,
                        range: eff_range,
                    },
                    Some(lo_color),
                    Some(hi_color),
                )
            }
        } else {
            let range = max - min;
            let domain_map = if range.is_finite() {
                DomainMap::Linear {
                    min,
                    max,
                    inv_range: 1.0 / range,
                }
            } else {
                DomainMap::Wide {
                    min,
                    max,
                    half_min: min * 0.5,
                    half_range: max * 0.5 - min * 0.5,
                }
            };
            let (under, over) = if is_mask {
                (None, None)
            } else {
                (
                    Some(rgba_to_peniko_rgba8(self.palette.sample(0.0), alpha_mul)),
                    Some(rgba_to_peniko_rgba8(self.palette.sample(1.0), alpha_mul)),
                )
            };
            (domain_map, under, over)
        };

        let backing = build_discrete_backing(&self.palette, alpha_mul).unwrap_or_else(|| {
            let mut table = vec![[0u8; 4]; COLOR_SCALE_LUT_SIZE];
            let denom = (COLOR_SCALE_LUT_SIZE - 1) as f64;
            for (i, slot) in table.iter_mut().enumerate() {
                let t = i as f64 / denom;
                *slot = rgba_to_peniko_rgba8(self.palette.sample(t), alpha_mul);
            }
            let boxed: Box<[[u8; 4]; COLOR_SCALE_LUT_SIZE]> = table
                .into_boxed_slice()
                .try_into()
                .expect("LUT size matches COLOR_SCALE_LUT_SIZE");
            LutBacking::Continuous(boxed)
        });

        ColorScaleLut {
            domain,
            backing,
            under,
            over,
            nan: None,
        }
    }
}

/// Number of entries in the pre-baked continuous RGBA8 color-scale lookup table.
pub(crate) const COLOR_SCALE_LUT_SIZE: usize = 1024;

#[inline]
fn rgba_to_peniko_rgba8(rgba: [f32; 4], alpha_mul: f32) -> [u8; 4] {
    let a = (rgba[3] * alpha_mul).clamp(0.0, 1.0);
    let c = peniko::Color::from_rgba8(
        (rgba[0].clamp(0.0, 1.0) * 255.0).round() as u8,
        (rgba[1].clamp(0.0, 1.0) * 255.0).round() as u8,
        (rgba[2].clamp(0.0, 1.0) * 255.0).round() as u8,
        (a * 255.0).round() as u8,
    )
    .to_rgba8();
    [c.r, c.g, c.b, c.a]
}

#[derive(Clone, Debug)]
enum DomainMap {
    Linear {
        min: f64,
        max: f64,
        inv_range: f64,
    },
    Wide {
        min: f64,
        max: f64,
        half_min: f64,
        half_range: f64,
    },
    Inverted {
        min: f64,
        max: f64,
        half_scale: bool,
        range: f64,
    },
    Degenerate {
        min: f64,
        max: f64,
        mid: [u8; 4],
    },
    AlwaysMasked,
}

#[derive(Clone, Debug)]
enum LutBacking {
    Continuous(Box<[[u8; 4]; COLOR_SCALE_LUT_SIZE]>),
    Discrete {
        first_stop: Option<(f32, [u8; 4])>,
        thresholds: Vec<f32>,
        colors: Vec<[u8; 4]>,
    },
}

fn build_discrete_backing(palette: &ColorPalette, alpha_mul: f32) -> Option<LutBacking> {
    let stops = &palette.stops;
    if stops.is_empty() {
        return Some(LutBacking::Discrete {
            first_stop: None,
            thresholds: Vec::new(),
            colors: vec![rgba_to_peniko_rgba8([1.0, 1.0, 1.0, 1.0], alpha_mul)],
        });
    }
    let is_piecewise_constant = stops.windows(2).all(|w| {
        w[1].offset >= w[0].offset
            && ((w[1].offset - w[0].offset) <= f32::EPSILON || w[0].color == w[1].color)
    });
    if !is_piecewise_constant {
        return None;
    }

    let start_offset = stops[0].offset;
    let start_color = rgba_to_peniko_rgba8(stops[0].color, alpha_mul);
    let last = stops.len() - 1;
    let end_offset = stops[last].offset;
    let end_color = rgba_to_peniko_rgba8(stops[last].color, alpha_mul);

    if start_offset == end_offset {
        return Some(LutBacking::Discrete {
            first_stop: (start_color != end_color).then_some((start_offset, start_color)),
            thresholds: Vec::new(),
            colors: vec![end_color],
        });
    }

    let mut thresholds = Vec::new();
    let mut colors = Vec::new();
    for i in 0..last {
        if stops[i].offset < stops[i + 1].offset {
            let c = rgba_to_peniko_rgba8(stops[i + 1].color, alpha_mul);
            if colors.is_empty() {
                colors.push(c);
            } else if c != *colors.last().unwrap() {
                thresholds.push(stops[i].offset);
                colors.push(c);
            }
        }
    }
    if colors.is_empty() {
        colors.push(end_color);
    } else if end_color != *colors.last().unwrap() {
        thresholds.push(end_offset);
        colors.push(end_color);
    }
    let first_stop = (start_color != colors[0]).then_some((start_offset, start_color));
    Some(LutBacking::Discrete {
        first_stop,
        thresholds,
        colors,
    })
}

/// Pre-baked RGBA8 lookup table for fast per-sample mapping from a [`ResolvedColorScale`].
#[derive(Clone, Debug)]
pub(crate) struct ColorScaleLut {
    domain: DomainMap,
    backing: LutBacking,
    under: Option<[u8; 4]>,
    over: Option<[u8; 4]>,
    nan: Option<[u8; 4]>,
}

impl ColorScaleLut {
    #[inline]
    fn sample_normalized(&self, t: f64) -> [u8; 4] {
        match &self.backing {
            LutBacking::Continuous(table) => {
                let idx = ((t * (COLOR_SCALE_LUT_SIZE - 1) as f64 + 0.5) as usize)
                    .min(COLOR_SCALE_LUT_SIZE - 1);
                table[idx]
            },
            LutBacking::Discrete {
                first_stop,
                thresholds,
                colors,
            } => {
                let t_f32 = t as f32;
                if let Some((start_offset, start_color)) = *first_stop
                    && t_f32 <= start_offset
                {
                    return start_color;
                }
                let bin = thresholds.partition_point(|&bound| bound <= t_f32);
                colors[bin]
            },
        }
    }

    /// Map a scalar value directly to a pre-baked RGBA8 pixel, returning `None`
    /// for non-finite values or masked out-of-range values.
    #[inline]
    pub(crate) fn map_value_rgba8(&self, val: f64) -> Option<[u8; 4]> {
        if !val.is_finite() {
            return self.nan;
        }
        let t = match self.domain {
            DomainMap::Linear {
                min,
                max,
                inv_range,
            } => {
                if val < min {
                    return self.under;
                }
                if val > max {
                    return self.over;
                }
                ((val - min) * inv_range).clamp(0.0, 1.0)
            },
            DomainMap::Wide {
                min,
                max,
                half_min,
                half_range,
            } => {
                if val < min {
                    return self.under;
                }
                if val > max {
                    return self.over;
                }
                ((val * 0.5 - half_min) / half_range).clamp(0.0, 1.0)
            },
            DomainMap::Inverted {
                min,
                max,
                half_scale,
                range,
            } => {
                if val > min {
                    return self.under;
                }
                if val < max {
                    return self.over;
                }
                let norm = if half_scale {
                    (val * 0.5 - min * 0.5) / range
                } else {
                    (val - min) / range
                };
                norm.clamp(0.0, 1.0)
            },
            DomainMap::Degenerate { min, max, mid } => {
                if val < min {
                    return self.under;
                }
                if val > max {
                    return self.over;
                }
                return Some(mid);
            },
            DomainMap::AlwaysMasked => return None,
        };
        Some(self.sample_normalized(t))
    }

    #[cfg(test)]
    pub(crate) fn is_discrete(&self) -> bool {
        matches!(self.backing, LutBacking::Discrete { .. })
    }
}

/// Resolve a [`ColorDomainSpec`] against optional sampled finite data `[min, max]`.
pub fn resolve_domain(
    spec: ColorDomainSpec,
    data_range: Option<[f64; 2]>,
    is_diverging: bool,
) -> [f64; 2] {
    match spec {
        ColorDomainSpec::Fixed([lo, hi]) => [lo, hi],
        ColorDomainSpec::Symmetric => {
            if let Some([lo, hi]) = data_range {
                let max_abs = lo.abs().max(hi.abs());
                if max_abs <= f64::EPSILON {
                    [-1.0, 1.0]
                } else {
                    [-max_abs, max_abs]
                }
            } else {
                [-1.0, 1.0]
            }
        },
        ColorDomainSpec::Auto => {
            if let Some([lo, hi]) = data_range {
                if is_diverging && lo < 0.0 && hi > 0.0 {
                    let max_abs = lo.abs().max(hi.abs());
                    [-max_abs, max_abs]
                } else {
                    [lo, hi]
                }
            } else if is_diverging {
                [-1.0, 1.0]
            } else {
                [0.0, 1.0]
            }
        },
    }
}

/// Emit an `InvalidPropertyValue` warning diagnostic.
fn warn_invalid(diagnostics: &mut Vec<Diagnostic>, subject: &str, message: String) {
    diagnostics.push(
        Diagnostic::warning(DiagnosticCode::InvalidPropertyValue, DiagnosticPhase::Build, message)
            .with_subject(subject),
    );
}

fn value_to_rgba(value: &Value) -> Option<[f32; 4]> {
    match value {
        Value::Color([r, g, b, a]) => Some([*r as f32, *g as f32, *b as f32, *a as f32]),
        Value::Vec4([r, g, b, a]) => Some([*r as f32, *g as f32, *b as f32, *a as f32]),
        Value::Vec3([r, g, b]) => Some([*r as f32, *g as f32, *b as f32, 1.0]),
        _ => None,
    }
}

fn parse_palette_stop_expr(item: &Expr, env: &Environment) -> Option<(Option<f32>, [f32; 4])> {
    if let Expr::Tuple(parts) = item
        && parts.len() == 2
    {
        if let Ok(Some(color)) = resolve_color_in_env(&parts[0], env)
            && let Ok(Value::Num(pos)) = evaluate_expr(&parts[1], env)
            && pos.is_finite()
        {
            return Some((Some(pos as f32), color));
        }
        if let Ok(Value::Num(pos)) = evaluate_expr(&parts[0], env)
            && pos.is_finite()
            && let Ok(Some(color)) = resolve_color_in_env(&parts[1], env)
        {
            return Some((Some(pos as f32), color));
        }
    }
    if let Ok(Some(color)) = resolve_color_in_env(item, env) {
        return Some((None, color));
    }
    None
}

/// Parse a `palette` property expression (built-in name, `<name>_r`, custom color
/// list `{#112233, #eeddcc}`, or weighted stop tuples `{(#112233, 0.0), ...}`).
pub fn parse_palette_expr(
    expr: &Expr,
    env: &Environment,
    diagnostics: &mut Vec<Diagnostic>,
    subject: &str,
) -> Option<ColorPalette> {
    if let Expr::List(items) = expr {
        if items.is_empty() {
            warn_invalid(
                diagnostics,
                subject,
                format!("Property '{subject}' custom palette list cannot be empty."),
            );
            return None;
        }
        let mut parsed = Vec::with_capacity(items.len());
        let mut any_weighted = false;
        for item in items {
            if let Some((weight, color)) = parse_palette_stop_expr(item, env) {
                any_weighted |= weight.is_some();
                parsed.push((weight, color));
            } else {
                warn_invalid(
                    diagnostics,
                    subject,
                    format!(
                        "Property '{subject}' contains an invalid palette stop; expected a color or (color, offset) tuple."
                    ),
                );
                return None;
            }
        }
        if any_weighted {
            let denom = (parsed.len().saturating_sub(1)).max(1) as f32;
            let weighted = parsed
                .into_iter()
                .enumerate()
                .map(|(i, (w, c))| (w.unwrap_or(i as f32 / denom), c))
                .collect();
            return ColorPalette::from_weighted_stops(weighted);
        }
        let colors = parsed.into_iter().map(|(_, c)| c).collect();
        return ColorPalette::from_colors(colors);
    }

    let raw_name = if let Some(name) =
        crate::timeline::lookup::extract_enum_ident_or_str("palette", expr, env)
    {
        Some(name)
    } else {
        match expr {
            Expr::Str(s) => Some(s.clone()),
            Expr::Ident(name) => match evaluate_expr(expr, env) {
                Ok(Value::Str(s)) => Some(s),
                Ok(Value::List(items)) => {
                    let colors: Option<Vec<[f32; 4]>> = items.iter().map(value_to_rgba).collect();
                    if let Some(colors) = colors
                        && let Some(palette) = ColorPalette::from_colors(colors)
                    {
                        return Some(palette);
                    }
                    warn_invalid(
                        diagnostics,
                        subject,
                        format!("Property '{subject}' list must contain valid colors."),
                    );
                    return None;
                },
                _ => Some(name.clone()),
            },
            _ => match evaluate_expr(expr, env) {
                Ok(Value::Str(s)) => Some(s),
                Ok(Value::List(items)) => {
                    let colors: Option<Vec<[f32; 4]>> = items.iter().map(value_to_rgba).collect();
                    if let Some(colors) = colors
                        && let Some(palette) = ColorPalette::from_colors(colors)
                    {
                        return Some(palette);
                    }
                    warn_invalid(
                        diagnostics,
                        subject,
                        format!("Property '{subject}' list must contain valid colors."),
                    );
                    return None;
                },
                _ => None,
            },
        }
    };

    if let Some(name) = raw_name {
        if let Some(palette) = ColorPalette::from_name(&name) {
            return Some(palette);
        }
        warn_invalid(
            diagnostics,
            subject,
            format!(
                "Unknown palette '{name}' on '{subject}'. Expected a built-in palette \
                 (viridis, plasma, magma, inferno, cividis, turbo, grayscale, coolwarm, rdbu, piyg, spectral, \
                 optional '_r' suffix) or a list of colors."
            ),
        );
        return None;
    }

    warn_invalid(
        diagnostics,
        subject,
        format!("Property '{subject}' expects a palette name or list of color stops."),
    );
    None
}

/// Parse a `color_domain` property expression: `"auto"`, `"symmetric"`, or `(min, max)`.
pub fn parse_color_domain_expr(
    expr: &Expr,
    env: &Environment,
    diagnostics: &mut Vec<Diagnostic>,
    subject: &str,
) -> Option<ColorDomainSpec> {
    if let Some(s) = crate::timeline::lookup::extract_enum_ident_or_str("color_domain", expr, env) {
        return match s.trim().to_ascii_lowercase().as_str() {
            "auto" => Some(ColorDomainSpec::Auto),
            "symmetric" => Some(ColorDomainSpec::Symmetric),
            other => {
                warn_invalid(
                    diagnostics,
                    subject,
                    format!(
                        "Invalid color_domain '{other}' on '{subject}'; expected \"auto\", \"symmetric\", or (min, max)."
                    ),
                );
                None
            },
        };
    }

    if let Expr::Ident(name) = expr
        && env.get(name).is_none()
    {
        return match name.to_ascii_lowercase().as_str() {
            "auto" => Some(ColorDomainSpec::Auto),
            "symmetric" => Some(ColorDomainSpec::Symmetric),
            _ => {
                warn_invalid(
                    diagnostics,
                    subject,
                    format!(
                        "Invalid color_domain '{name}' on '{subject}'; expected \"auto\", \"symmetric\", or (min, max)."
                    ),
                );
                None
            },
        };
    }

    match evaluate_expr(expr, env) {
        Ok(Value::Str(s)) => match s.trim().to_ascii_lowercase().as_str() {
            "auto" => Some(ColorDomainSpec::Auto),
            "symmetric" => Some(ColorDomainSpec::Symmetric),
            other => {
                warn_invalid(
                    diagnostics,
                    subject,
                    format!(
                        "Invalid color_domain '{other}' on '{subject}'; expected \"auto\", \"symmetric\", or (min, max)."
                    ),
                );
                None
            },
        },
        Ok(Value::Vec2([lo, hi])) => {
            if !lo.is_finite() || !hi.is_finite() || lo > hi {
                warn_invalid(
                    diagnostics,
                    subject,
                    format!(
                        "Invalid color_domain ({lo}, {hi}) on '{subject}'; bounds must be finite with min <= max."
                    ),
                );
                None
            } else {
                Some(ColorDomainSpec::Fixed([lo, hi]))
            }
        },
        _ => {
            warn_invalid(
                diagnostics,
                subject,
                format!(
                    "Invalid color_domain on '{subject}'; expected \"auto\", \"symmetric\", or (min, max)."
                ),
            );
            None
        },
    }
}

/// Parse an `out_of_range` property expression: `"clamp"`, `"mask"`, or `"omit"`.
pub fn parse_out_of_range_expr(
    expr: &Expr,
    env: &Environment,
    diagnostics: &mut Vec<Diagnostic>,
    subject: &str,
) -> Option<OutOfRangePolicy> {
    let raw = match expr {
        Expr::Str(s) => Some(s.clone()),
        Expr::Ident(name) => match evaluate_expr(expr, env) {
            Ok(Value::Str(s)) => Some(s),
            _ => Some(name.clone()),
        },
        _ => match evaluate_expr(expr, env) {
            Ok(Value::Str(s)) => Some(s),
            _ => None,
        },
    };
    if let Some(name) = raw {
        match name.trim().to_ascii_lowercase().as_str() {
            "clamp" => return Some(OutOfRangePolicy::Clamp),
            "mask" | "omit" => return Some(OutOfRangePolicy::Mask),
            other => {
                warn_invalid(
                    diagnostics,
                    subject,
                    format!(
                        "Invalid out_of_range policy '{other}' on '{subject}'; expected \"clamp\", \"mask\", or \"omit\"."
                    ),
                );
                return None;
            },
        }
    }
    warn_invalid(
        diagnostics,
        subject,
        format!("Invalid out_of_range on '{subject}'; expected \"clamp\", \"mask\", or \"omit\"."),
    );
    None
}

/// Combine two optional `[min, max]` ranges into their union.
fn union_range(a: Option<[f64; 2]>, b: Option<[f64; 2]>) -> Option<[f64; 2]> {
    match (a, b) {
        (Some([a0, a1]), Some([b0, b1])) => Some([a0.min(b0), a1.max(b1)]),
        (Some(r), None) | (None, Some(r)) => Some(r),
        (None, None) => None,
    }
}

/// Resolve the active `FuncSource` for a procedural plot at `time_ms`.
fn active_func_source_at(
    plot: &ProceduralPlot,
    transitions: &[super::FuncTransition],
    time_ms: u64,
) -> FuncSource {
    if let Some((progress, from, to, _)) = transitions.iter().find_map(|t| t.active_at(time_ms)) {
        return FuncSource::Blend {
            from: Box::new(from.clone()),
            to: Box::new(to.clone()),
            frozen_progress: progress,
        };
    }
    if let Some(last) = transitions.iter().rev().find(|t| t.is_complete_at(time_ms)) {
        return last.to.clone();
    }
    PlotFuncRef::Declaration(&plot.func_args, &plot.func_body, &plot.extra_captures)
        .to_func_source()
}

impl Timeline {
    /// Look up an actor's [`EntityId`] by direct label or dotted path (`g.heat`).
    pub(crate) fn resolve_actor_id(&self, name: &str) -> Option<EntityId> {
        if let Some(id) = self.world.get_id(name) {
            return Some(id);
        }
        if name.contains('.') {
            let segments: Vec<&str> = name.split('.').collect();
            return self.world.resolve_path(&segments).and_then(|s| self.world.get_id(&s));
        }
        None
    }

    /// Evaluate the authored color-scale config directly stored on `id` at `time_ms`.
    pub(crate) fn own_color_scale_config(&self, id: EntityId, time_ms: u64) -> ColorScaleConfig {
        self.world
            .plot_payload(id)
            .and_then(|p| p.color_scale.as_deref())
            .map(|tracks| tracks.evaluate(time_ms))
            .unwrap_or_default()
    }

    /// Whether a field child participates in its parent `Graph`'s shared color scale.
    ///
    /// A child participates when the parent `Graph` declares a color scale and the
    /// child does not override `palette` or `color_domain` independently.
    fn child_participates_in_graph_scale(
        &self,
        child_id: EntityId,
        graph_config: &ColorScaleConfig,
        time_ms: u64,
    ) -> bool {
        let Some(plot) = self.world.procedural_plot(child_id) else {
            return false;
        };
        if !matches!(
            plot.plot_type,
            ProceduralPlotKind::Heatmap
                | ProceduralPlotKind::ContourSet
                | ProceduralPlotKind::VectorField
        ) {
            return false;
        }
        if !graph_config.is_active() {
            return false;
        }
        if matches!(
            plot.plot_type,
            ProceduralPlotKind::ContourSet | ProceduralPlotKind::VectorField
        ) && plot.has_authored_stroke
        {
            return false;
        }
        let child_cfg = self.own_color_scale_config(child_id, time_ms);
        child_cfg.palette.is_none() && child_cfg.domain.is_none()
    }

    /// Return all hosted field children of `graph_id` that participate in its
    /// shared color scale at `time_ms`.
    fn graph_shared_scale_children(&self, graph_id: EntityId, time_ms: u64) -> Vec<EntityId> {
        let graph_cfg = self.own_color_scale_config(graph_id, time_ms);
        if !graph_cfg.is_active() {
            return Vec::new();
        }
        self.world
            .hierarchy(graph_id)
            .children
            .iter()
            .copied()
            .filter(|&child_id| {
                self.child_participates_in_graph_scale(child_id, &graph_cfg, time_ms)
            })
            .collect()
    }

    /// Sample the finite data `[min, max]` of a field plot (`Heatmap`, `ContourSet`,
    /// or `VectorField`) at `time_ms`.
    pub(crate) fn sample_field_data_range(
        &self,
        id: EntityId,
        time_ms: u64,
        env: &Environment,
    ) -> Option<[f64; 2]> {
        let plot = self.world.procedural_plot(id)?;
        let transitions = self.world.func_transitions(id);
        let source = active_func_source_at(plot, transitions, time_ms);
        let mut local_env = env.clone();
        for (name, val) in &plot.params {
            if local_env.get(name).is_none() {
                local_env.overrides.insert(name.clone(), Value::Num(*val));
            }
        }
        for name in &plot.param_names {
            if let Some(track) = self.world.plot_param_track(id, name) {
                let val = Value::Num(track.evaluate(time_ms));
                let mut key = String::new();
                crate::timeline::env_keys::property_into(&plot.actor_label, name, &mut key);
                local_env.overrides.insert(key, val.clone());
                if !plot.func_args.contains(name) {
                    local_env.overrides.insert(name.clone(), val);
                }
            }
        }
        match plot.plot_type {
            ProceduralPlotKind::Heatmap => crate::timeline::build::plot::sample_heatmap_data_range(
                &mut local_env,
                &source,
                plot.p_x_domain,
                plot.p_y_domain,
                plot.resolution.max(4),
            ),
            ProceduralPlotKind::ContourSet => {
                crate::timeline::build::plot::sample_contour_data_range(&plot.levels)
            },
            ProceduralPlotKind::VectorField => {
                crate::timeline::build::plot::sample_vector_field_data_range(
                    &mut local_env,
                    &source,
                    plot.p_x_domain,
                    plot.p_y_domain,
                    plot.density.max(4),
                )
            },
            ProceduralPlotKind::Curve(_) => None,
        }
    }

    /// Resolve the live [`ResolvedColorScale`] for a `Graph` host at `time_ms`,
    /// unifying `[min, max]` across all participating hosted field children.
    fn resolve_graph_color_scale(
        &self,
        graph_id: EntityId,
        time_ms: u64,
        env: &Environment,
    ) -> Option<ResolvedColorScale> {
        let cfg = self.own_color_scale_config(graph_id, time_ms);
        let children = self.graph_shared_scale_children(graph_id, time_ms);
        let palette = cfg.palette.clone()?;
        let domain_spec = cfg.domain.unwrap_or(ColorDomainSpec::Auto);
        let out_of_range = cfg.out_of_range.unwrap_or(OutOfRangePolicy::Clamp);
        let is_diverging = palette.is_diverging();
        let unified_range = if matches!(domain_spec, ColorDomainSpec::Fixed(_)) {
            None
        } else {
            children.iter().fold(None, |acc, &child_id| {
                union_range(acc, self.sample_field_data_range(child_id, time_ms, env))
            })
        };
        let domain = resolve_domain(domain_spec, unified_range, is_diverging);
        Some(ResolvedColorScale {
            palette,
            domain,
            out_of_range,
            is_diverging,
        })
    }

    /// Resolve the live [`ResolvedColorScale`] for an actor (`Graph`, `Heatmap`,
    /// `ContourSet`, or `VectorField`) at `time_ms`.
    ///
    /// Returns `None` when the actor uses legacy default coloring (no palette on
    /// self or parent `Graph`).
    pub(crate) fn resolve_color_scale_for(
        &self,
        id: EntityId,
        time_ms: u64,
        frame_env: Option<&Environment>,
    ) -> Option<ResolvedColorScale> {
        let fallback_env;
        let env = if let Some(env) = frame_env {
            env
        } else {
            fallback_env = self.build_eval_env(time_ms);
            &fallback_env
        };

        if self.world.caps(id).plot_host {
            return self.resolve_graph_color_scale(id, time_ms, env);
        }

        let own = self.own_color_scale_config(id, time_ms);
        let parent_graph =
            self.world.hierarchy(id).parent.filter(|&pid| self.world.caps(pid).plot_host);
        let parent_cfg = parent_graph
            .map(|pid| self.own_color_scale_config(pid, time_ms))
            .unwrap_or_default();

        // Participating child of a shared-scale Graph inherits the unified domain.
        if let Some(graph_id) = parent_graph
            && self.child_participates_in_graph_scale(id, &parent_cfg, time_ms)
            && let Some(mut shared) = self.resolve_graph_color_scale(graph_id, time_ms, env)
        {
            if let Some(oor) = own.out_of_range {
                shared.out_of_range = oor;
            }
            return Some(shared);
        }

        // Independent child or standalone plot: inherit any unset fields from parent Graph,
        // unless a ContourSet/VectorField explicitly authored a fixed stroke color.
        let allow_parent_palette = self.world.procedural_plot(id).is_none_or(|plot| {
            !(matches!(
                plot.plot_type,
                ProceduralPlotKind::ContourSet | ProceduralPlotKind::VectorField
            ) && plot.has_authored_stroke)
        });
        let palette = own
            .palette
            .or_else(|| allow_parent_palette.then_some(parent_cfg.palette).flatten())?;
        let domain_spec = own.domain.or(parent_cfg.domain).unwrap_or(ColorDomainSpec::Auto);
        let out_of_range =
            own.out_of_range.or(parent_cfg.out_of_range).unwrap_or(OutOfRangePolicy::Clamp);
        let is_diverging = palette.is_diverging();
        let data_range = if matches!(domain_spec, ColorDomainSpec::Fixed(_)) {
            None
        } else {
            self.sample_field_data_range(id, time_ms, env)
        };
        let domain = resolve_domain(domain_spec, data_range, is_diverging);
        Some(ResolvedColorScale {
            palette,
            domain,
            out_of_range,
            is_diverging,
        })
    }

    /// Resolve a target actor's live [`ResolvedColorScale`] by name or dotted path.
    pub(crate) fn resolve_target_color_scale(
        &self,
        name: &str,
        time_ms: u64,
        frame_env: Option<&Environment>,
    ) -> Option<ResolvedColorScale> {
        let id = self.resolve_actor_id(name)?;
        self.resolve_color_scale_for(id, time_ms, frame_env)
    }

    /// Whether `id` (or its shared-scale host `Graph` / siblings) requires
    /// frame-time color-scale resampling.
    pub(crate) fn plot_needs_color_scale_resample(&self, id: EntityId, time_ms: u64) -> bool {
        let own_tracks = self.world.plot_payload(id).and_then(|p| p.color_scale.as_deref());
        if own_tracks.is_some_and(ColorScaleTracks::has_keyframes) {
            return true;
        }
        if let Some(parent_id) =
            self.world.hierarchy(id).parent.filter(|&pid| self.world.caps(pid).plot_host)
        {
            let parent_tracks =
                self.world.plot_payload(parent_id).and_then(|p| p.color_scale.as_deref());
            if parent_tracks.is_some_and(ColorScaleTracks::has_keyframes) {
                return true;
            }
            let parent_cfg = self.own_color_scale_config(parent_id, time_ms);
            if self.child_participates_in_graph_scale(id, &parent_cfg, time_ms) {
                for sibling_id in self.graph_shared_scale_children(parent_id, time_ms) {
                    if let Some(sibling_plot) = self.world.procedural_plot(sibling_id)
                        && (sibling_plot.is_dynamic(&self.frame_written_vars)
                            || !self.world.func_transitions(sibling_id).is_empty())
                    {
                        return true;
                    }
                }
            }
        }
        false
    }

    /// Post-build pass: rebuild initial static vector paths for field children
    /// participating in a `Graph`'s shared color scale so `t = 0` reflects the
    /// unified `[min, max]` across all siblings.
    pub(crate) fn finalize_shared_graph_color_scales(&mut self) {
        let graph_ids: Vec<EntityId> = self
            .world
            .tracks
            .iter()
            .filter(|&(_, id)| {
                self.world.caps(id).plot_host
                    && self
                        .world
                        .plot_payload(id)
                        .and_then(|p| p.color_scale.as_deref())
                        .is_some_and(ColorScaleTracks::has_any)
            })
            .map(|(_, id)| id)
            .collect();

        for graph_id in graph_ids {
            let children = self.graph_shared_scale_children(graph_id, 0);
            if children.is_empty() {
                continue;
            }
            for child_id in children {
                let first_seen = self.world.meta(child_id).first_seen_ms;
                let env = self.build_eval_env(first_seen);
                let Some(scale) = self.resolve_color_scale_for(child_id, first_seen, Some(&env))
                else {
                    continue;
                };
                let Some(plot) = self.world.procedural_plot(child_id).cloned() else {
                    continue;
                };
                let paths = super::procedural::sample_frame_plot_with_scale(
                    &plot,
                    &env,
                    first_seen,
                    self.world.func_transitions(child_id),
                    None,
                    None,
                    Some(&scale),
                );
                use crate::timeline::TrackAccessor;
                let shape = std::sync::Arc::make_mut(&mut self.world).ensure_shape(child_id);
                let track = shape.vector_paths.ensure(paths.clone());
                track.default_value = paths.clone();
                track.add_keyframe(first_seen, paths, crate::easing::Easing::Linear);
                self.world.bump_shape_epoch();
            }
        }
    }
}
