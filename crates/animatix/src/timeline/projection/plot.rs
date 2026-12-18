//! Model-space sampling. Samples retain model coordinates until projection.
use super::sampler::{SampleCacheKey, cache_key, function_at, leaves, local_source};
use super::{Easing, Environment, PropertyTrack, V3, Value, math::*, write};
use crate::ast::Property;
use crate::timeline::compiler::HirTy;
use crate::timeline::modifier_runtime::ir::evaluate_compiled_expr;
use crate::timeline::plot::vm_compile::compile_plot_program_1;
use crate::timeline::plot::{
    DEFAULT_PARAMETER_DOMAIN, FuncBlendMode, FuncSource, FuncTransition, PlotFuncRef,
};
use crate::timeline::vm::CompiledProgram;
use crate::timeline::world::SyncMemo;
use animatix_core::spatial::SpatialRole;
use smallvec::SmallVec;
use std::sync::Arc;

pub(super) type Segments = Arc<[[V3; 2]]>;

pub(super) fn model_path_property(role: SpatialRole, name: &str) -> bool {
    match role {
        SpatialRole::Line | SpatialRole::Arrow => matches!(name, "from" | "to"),
        SpatialRole::Curve => {
            matches!(
                name,
                "kind" | "func" | "points" | "domain" | "t_domain" | "tolerance" | "max_depth"
            )
        },
        SpatialRole::Tube => {
            matches!(name, "func" | "points" | "domain" | "t_domain" | "tolerance" | "max_depth")
        },
        _ => false,
    }
}

#[derive(Clone, Debug)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub(super) enum ModelPath {
    Segment(Box<Segment>),
    Curve(Box<Curve>),
    Polyline(Segments),
}

#[derive(Clone, Debug)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub(super) struct Segment {
    from: PropertyTrack<[f32; 3]>,
    to: PropertyTrack<[f32; 3]>,
}

#[derive(Clone, Debug)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub(super) struct Curve {
    initial: FuncSource,
    transitions: Vec<FuncTransition>,
    domain: [f64; 2],
    tolerance: f64,
    max_depth: usize,
    #[cfg_attr(feature = "serde", serde(default))]
    strict: bool,
    #[cfg_attr(feature = "serde", serde(skip))]
    samples: SyncMemo<(SampleCacheKey, Segments)>,
}

fn point(value: Value) -> Result<[f32; 3], String> {
    match value {
        Value::Vec3(p) if p.iter().all(|n| (*n as f32).is_finite()) => Ok(p.map(|n| n as f32)),
        _ => Err("A model endpoint requires a finite Vec3".into()),
    }
}

fn source(value: Value) -> Result<FuncSource, String> {
    match value {
        Value::Closure(args, body, captures) if args.len() == 1 => {
            Ok(FuncSource::Compiled(args, body, captures))
        },
        _ => Err("A model centerline expects func: (u) => (x,y,z)".into()),
    }
}

fn polyline_segments(value: Value) -> Result<Segments, String> {
    let Value::List(items) = value else {
        return Err("Model points expects a list of finite Vec3 values".into());
    };
    let mut pts: Vec<V3> = Vec::with_capacity(items.len());
    for item in items.iter() {
        let Value::Vec3(p) = *item else {
            return Err("Model points expects a list of finite Vec3 values".into());
        };
        if !p.iter().all(|v| v.is_finite()) {
            return Err("Model points must contain finite Vec3 values".into());
        }
        if pts.last().is_none_or(|last| {
            let d = sub(*last, p);
            dot(d, d) > 1.0e-18
        }) {
            pts.push(p);
        }
    }
    if pts.len() < 2 {
        return Err("Model points must contain at least two distinct Vec3 values".into());
    }
    let segments: Vec<[V3; 2]> = pts.windows(2).map(|w| [w[0], w[1]]).collect();
    Ok(Arc::from(segments))
}

impl ModelPath {
    pub(super) fn declare(
        old: Option<&Self>,
        role: SpatialRole,
        props: &[Property],
        env: &Environment,
        time: u64,
    ) -> Result<Self, String> {
        let property = |name: &str| {
            props
                .iter()
                .find(|p| p.name == name)
                .map(|p| {
                    if let Some(s) =
                        crate::timeline::lookup::extract_enum_ident_or_str(name, &p.value, env)
                    {
                        Ok(Value::Str(s))
                    } else {
                        super::super::evaluate_expr(&p.value, env).map_err(|e| e.to_string())
                    }
                })
                .transpose()
        };
        if !matches!(role, SpatialRole::Curve | SpatialRole::Tube) {
            let mut path = old.cloned().unwrap_or_else(|| {
                Self::Segment(Box::new(Segment {
                    from: PropertyTrack::new([0.; 3]),
                    to: PropertyTrack::new([1., 0., 0.]),
                }))
            });
            for name in ["from", "to"] {
                match property(name)? {
                    Some(value) => path.assign(name, value, time, time, Easing::Linear)?,
                    None if old.is_none() => return Err(format!("A model stroke requires {name}")),
                    None => {},
                }
            }
            return Ok(path);
        }
        if role == SpatialRole::Curve
            && let Some(kind) = property("kind")?
            && !matches!(&kind,Value::Str(s) if s=="parametric")
        {
            return Err("A model PlotCurve uses kind:\"parametric\"".into());
        }
        if let Some(pts_val) = property("points")? {
            if property("func")?.is_some() {
                return Err("Specify either points or func on a model curve/Tube, not both".into());
            }
            return Ok(Self::Polyline(polyline_segments(pts_val)?));
        }
        if let Some(Self::Polyline(segs)) = old {
            return Ok(Self::Polyline(Arc::clone(segs)));
        }
        let mut curve = if let Some(Self::Curve(c)) = old {
            c.clone()
        } else {
            Box::new(Curve {
                initial: source(property("func")?.ok_or("A model PlotCurve requires func")?)?,
                transitions: vec![],
                domain: DEFAULT_PARAMETER_DOMAIN,
                tolerance: if role == SpatialRole::Tube {
                    0.015
                } else {
                    0.5
                },
                max_depth: if role == SpatialRole::Tube { 6 } else { 5 },
                strict: role == SpatialRole::Tube,
                samples: SyncMemo::default(),
            })
        };
        if let Some(v) = property("t_domain")?.or(property("domain")?) {
            match v {
                Value::Vec2(domain)
                    if domain.iter().all(|x| x.is_finite()) && domain[0] < domain[1] =>
                {
                    curve.domain = domain
                },
                _ => return Err("t_domain must have two increasing finite values".into()),
            }
        }
        if let Some(v) = property("tolerance")? {
            match v {
                Value::Num(n) if n.is_finite() && n > 0. => curve.tolerance = n,
                _ => return Err("Curve tolerance must be positive and finite".into()),
            }
        }
        if let Some(v) = property("max_depth")? {
            match v {
                Value::Num(n) if n.fract() == 0. && (0. ..=6.).contains(&n) => {
                    curve.max_depth = n as usize
                },
                _ => return Err("A model PlotCurve accepts max_depth from 0 to 6".into()),
            }
        }
        if let Some(Self::Curve(old)) = old
            && (old.domain != curve.domain
                || old.tolerance != curve.tolerance
                || old.max_depth != curve.max_depth)
        {
            return Err("Model PlotCurve sampling settings are fixed at declaration".into());
        }
        let mut path = Self::Curve(curve);
        if old.is_some()
            && let Some(value) = property("func")?
        {
            path.assign("func", value, time, time, Easing::Linear)?;
        }
        Ok(path)
    }
    pub(super) fn endpoint(&self, name: &str) -> Option<&PropertyTrack<[f32; 3]>> {
        match (self, name) {
            (Self::Segment(segment), "from") => Some(&segment.from),
            (Self::Segment(segment), "to") => Some(&segment.to),
            _ => None,
        }
    }
    pub(super) fn owns(&self, name: &str) -> bool {
        self.endpoint(name).is_some()
            || (matches!(self, Self::Curve(_))
                && matches!(
                    name,
                    "func" | "kind" | "domain" | "t_domain" | "tolerance" | "max_depth"
                ))
            || (matches!(self, Self::Polyline(_)) && name == "points")
    }
    pub(super) fn assign(
        &mut self,
        name: &str,
        value: Value,
        start: u64,
        end: u64,
        ease: Easing,
    ) -> Result<(), String> {
        match (self, name) {
            (Self::Segment(segment), "from") => {
                write(&mut segment.from, point(value)?, start, end, ease)
            },
            (Self::Segment(segment), "to") => {
                write(&mut segment.to, point(value)?, start, end, ease)
            },
            (Self::Curve(c), "func") => {
                let to = source(value)?;
                let from = function_at(&c.initial, &c.transitions, start).1.to_func_source();
                c.transitions.retain(|tr| tr.start_ms < start);
                c.transitions.push(FuncTransition::new(
                    start,
                    end,
                    ease,
                    from,
                    to,
                    FuncBlendMode::Output,
                ));
                c.samples.take();
            },
            (Self::Curve(_), _) => {
                return Err(format!("Model PlotCurve {name} is fixed at declaration"));
            },
            (Self::Polyline(segs), "points") => {
                *segs = polyline_segments(value)?;
            },
            _ => return Err(format!("{name} is not a model path input")),
        }
        Ok(())
    }
    pub(super) fn animated(&self) -> bool {
        match self {
            Self::Segment(segment) => {
                segment.from.keyframes.len() > 1 || segment.to.keyframes.len() > 1
            },
            Self::Curve(c) => !c.transitions.is_empty() || !local_source(&c.initial, None),
            Self::Polyline(_) => false,
        }
    }
    pub(super) fn freeze(&mut self, t: u64) {
        match self {
            Self::Segment(segment) => {
                segment.from = PropertyTrack::new(segment.from.evaluate(t));
                segment.to = PropertyTrack::new(segment.to.evaluate(t));
            },
            Self::Curve(c) => {
                c.initial = function_at(&c.initial, &c.transitions, t).1.to_func_source();
                c.transitions.clear();
                c.samples.take();
            },
            Self::Polyline(_) => {},
        }
    }
    pub(super) fn segments(
        &self,
        t: u64,
        env: &Environment,
        overrides: Option<crate::timeline::modifier_runtime::ir::NodeOverrides<'_>>,
    ) -> Result<Segments, String> {
        match self {
            Self::Curve(curve) => {
                curve.sample(t, env, overrides.and_then(|values| values.get("func")))
            },
            Self::Polyline(segments) => Ok(Arc::clone(segments)),
            Self::Segment(segment) => {
                let get = |name: &str, track: &PropertyTrack<[f32; 3]>| {
                    overrides
                        .and_then(|values| values.get(name))
                        .cloned()
                        .map_or_else(|| Ok(track.evaluate(t)), point)
                };
                Ok(Arc::new([[
                    get("from", &segment.from)?.map(f64::from),
                    get("to", &segment.to)?.map(f64::from),
                ]]))
            },
        }
    }
}

impl Curve {
    fn sample(
        &self,
        t: u64,
        env: &Environment,
        override_func: Option<&Value>,
    ) -> Result<Segments, String> {
        let override_source = override_func.cloned().map(source).transpose()?;
        let (key, function) = override_source.as_ref().map_or_else(
            || function_at(&self.initial, &self.transitions, t),
            |source| (None, PlotFuncRef::Single(source)),
        );
        let key = cache_key(key, &function, env);
        if let Some(key) = &key
            && let Some((cached, segments)) = &*self.samples.lock()
            && key == cached
        {
            return Ok(segments.clone());
        }
        let raw_leaves = leaves(function);
        let fast_leaves: Option<Vec<(f64, Arc<CompiledProgram>)>> = raw_leaves
            .iter()
            .map(|(weight, leaf)| {
                let FuncSource::Compiled(args, body, captured) = leaf else {
                    unreachable!()
                };
                let prog =
                    compile_plot_program_1(body, &args[0], HirTy::Vec3, env, Some(captured))?;
                Some((*weight, prog))
            })
            .collect();
        let [lo, hi] = self.domain;
        let steps = 32;
        let mut segments = Vec::new();
        if let Some(fast_leaves) = fast_leaves {
            let strict = self.strict;
            let mut scratch = SmallVec::<[f64; 32]>::new();
            let mut sample = |u: f64| {
                let mut p = [0.; 3];
                for (weight, prog) in &fast_leaves {
                    let [px, py, pz] = prog.eval_vec3_2(u, 0.0, &mut scratch);
                    p[0] += px * *weight;
                    p[1] += py * *weight;
                    p[2] += pz * *weight;
                }
                if strict && !p.iter().all(|value| value.is_finite()) {
                    return Err("A Tube centerline function must return finite Vec3 values".into());
                }
                Ok(p)
            };
            let mut a = (lo, sample(lo)?);
            for i in 1..=steps {
                let u = lo + (hi - lo) * i as f64 / steps as f64;
                let b = (u, sample(u)?);
                subdivide(a, b, self.max_depth, self.tolerance, &mut sample, &mut segments)?;
                a = b;
            }
        } else {
            let mut leaves: Vec<_> = raw_leaves
                .into_iter()
                .map(|(weight, leaf)| {
                    let FuncSource::Compiled(args, body, captured) = leaf else {
                        unreachable!()
                    };
                    let mut env = env.clone();
                    env.clear_bindings();
                    captured.merge_missing_into(&mut env);
                    (weight, &args[0], body, env)
                })
                .collect();
            let mut sample = |u: f64| {
                let mut p = [0.; 3];
                for (weight, arg, body, env) in &mut leaves {
                    env.set_binding(arg, Value::Num(u));
                    let value = evaluate_compiled_expr(body, env);
                    match value {
                        Ok(Value::Vec3(v)) => p = add(p, mul(v, *weight)),
                        Ok(_) => {
                            return Err("A model centerline function must return Vec3".to_owned());
                        },
                        Err(e) => return Err(e.to_string()),
                    }
                }
                if self.strict && !p.iter().all(|value| value.is_finite()) {
                    return Err("A Tube centerline function must return finite Vec3 values".into());
                }
                Ok(p)
            };
            let mut a = (lo, sample(lo)?);
            for i in 1..=steps {
                let u = lo + (hi - lo) * i as f64 / steps as f64;
                let b = (u, sample(u)?);
                subdivide(a, b, self.max_depth, self.tolerance, &mut sample, &mut segments)?;
                a = b;
            }
        }
        let segments: Segments = segments.into();
        if let Some(key) = key {
            *self.samples.lock() = Some((key, segments.clone()));
        }
        Ok(segments)
    }
}

fn subdivide(
    a: (f64, V3),
    b: (f64, V3),
    depth: usize,
    tolerance: f64,
    sample: &mut impl FnMut(f64) -> Result<V3, String>,
    out: &mut Vec<[V3; 2]>,
) -> Result<(), String> {
    let u = a.0 + (b.0 - a.0) * 0.5;
    let m = sample(u)?;
    let finite = a.1.into_iter().chain(b.1).chain(m).all(f64::is_finite);
    let delta = sub(m, mul(add(a.1, b.1), 0.5));
    if depth > 0 && (!finite || dot(delta, delta) > tolerance * tolerance) {
        subdivide(a, (u, m), depth - 1, tolerance, sample, out)?;
        subdivide((u, m), b, depth - 1, tolerance, sample, out)?;
    } else if finite {
        out.push([a.1, b.1]);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ast::Expr;

    #[test]
    fn curve_samples_use_current_numeric_captures_and_support_reverse_seek() {
        let func = Expr::Closure(
            vec!["u".into()],
            Box::new(Expr::Tuple(vec![
                Expr::Ident("u".into()),
                Expr::Ident("height".into()),
                Expr::Num(0.),
            ])),
        );
        let mut env = Environment::new();
        env.set("height", Value::Num(4.));
        let path =
            ModelPath::declare(None, SpatialRole::Curve, &[Property::new("func", func)], &env, 0)
                .unwrap();
        let first = path.segments(0, &env, None).unwrap();
        assert_eq!(first[0][0], [0., 4., 0.]);
        assert!(Arc::ptr_eq(&first, &path.segments(300, &env, None).unwrap()));
        env.set("height", Value::Num(10.));
        assert_eq!(path.segments(800, &env, None).unwrap()[0][0], [0., 10., 0.]);
        env.set("height", Value::Num(4.));
        assert_eq!(path.segments(0, &env, None).unwrap(), first);
    }
}
