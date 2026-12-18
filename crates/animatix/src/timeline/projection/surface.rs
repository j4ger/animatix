//! Model-space surfaces sampled independently of camera and actor pose.

use smallvec::{SmallVec, smallvec};
use std::sync::Arc;

use super::sampler::{SampleCacheKey, cache_key, function_at, leaves, local_source};
use super::{Easing, Environment, Value};
use crate::ast::{BinaryOp, Property, UnaryOp};
use crate::scene::SpatialMesh as SurfaceMesh;
use crate::timeline::env::{CapturedEnv, FRAME_TIME_IDENT};
use crate::timeline::modifier_runtime::ir::{
    CompiledExpr, FastScalarExpr, builtin_name, compile_fast_scalar_with_env,
    evaluate_compiled_expr,
};
use crate::timeline::plot::{FuncBlendMode, FuncSource, FuncTransition, PlotFuncRef};
use crate::timeline::world::SyncMemo;

const DEFAULT_RESOLUTION: usize = 33;
const MAX_RESOLUTION: usize = 65;
const DEFAULT_DOMAIN: [f64; 2] = [-1.0, 1.0];

enum FastSurfaceKind {
    Scalar(FastScalarExpr),
    Vec3([FastScalarExpr; 3]),
}

struct FastSurfaceLeaf {
    weight: f64,
    kind: FastSurfaceKind,
    /// Slots `0` and `1` hold `(param_u, param_v)`; `slots[2..]` hold resolved env/capture numbers.
    slots: SmallVec<[f64; 8]>,
}

fn may_return_bool(expr: &CompiledExpr) -> bool {
    match expr {
        CompiledExpr::Const(Value::Bool(_)) | CompiledExpr::Unary(UnaryOp::Not, _) => true,
        CompiledExpr::Binary(_, op, _) => matches!(
            op,
            BinaryOp::Eq
                | BinaryOp::Neq
                | BinaryOp::Lt
                | BinaryOp::Gt
                | BinaryOp::Lte
                | BinaryOp::Gte
                | BinaryOp::And
                | BinaryOp::Or
        ),
        CompiledExpr::Select(_, yes, no) => may_return_bool(yes) || may_return_bool(no),
        CompiledExpr::LetChain(_, tail) => may_return_bool(tail),
        _ => false,
    }
}

fn intrinsics_unshadowed(
    expr: &CompiledExpr,
    args: &[String],
    env: &Environment,
    captures: &CapturedEnv,
) -> bool {
    match expr {
        CompiledExpr::CallBuiltin(builtin, items) => {
            let name = builtin_name(builtin);
            if args.iter().any(|a| a == name) {
                return false;
            }
            let effective = env.get_ref_excluding_canvas(name).or_else(|| captures.0.get(name));
            crate::timeline::builtins::is_standard_binding(name, effective)
                && items.iter().all(|item| intrinsics_unshadowed(item, args, env, captures))
        },
        CompiledExpr::Unary(_, inner) => intrinsics_unshadowed(inner, args, env, captures),
        CompiledExpr::Binary(l, _, r) => {
            intrinsics_unshadowed(l, args, env, captures)
                && intrinsics_unshadowed(r, args, env, captures)
        },
        CompiledExpr::Select(c, y, n) => {
            intrinsics_unshadowed(c, args, env, captures)
                && intrinsics_unshadowed(y, args, env, captures)
                && intrinsics_unshadowed(n, args, env, captures)
        },
        CompiledExpr::MakeVec(items) | CompiledExpr::MakeList(items) => {
            items.iter().all(|item| intrinsics_unshadowed(item, args, env, captures))
        },
        _ => true,
    }
}

fn resolve_surface_slot(name: &str, env: &Environment, captures: &CapturedEnv) -> Option<f64> {
    if name == FRAME_TIME_IDENT {
        return env.frame_time_seconds;
    }
    if !name.contains('.') {
        let val = env
            .get_ref_excluding_canvas(name)
            .or_else(|| captures.0.get(name))
            .or_else(|| env.get_ref(name))?;
        return match val {
            Value::Num(n) => Some(*n),
            _ => None,
        };
    }
    let root = name.split('.').next().unwrap_or(name);
    if env.get_ref_excluding_canvas(root).is_none() && captures.0.contains_key(root) {
        return None;
    }
    match env.get_path(name)? {
        Value::Num(n) => Some(n),
        _ => None,
    }
}

fn build_surface_slots(
    slot_names: &[&str],
    env: &Environment,
    captures: &CapturedEnv,
) -> Option<SmallVec<[f64; 8]>> {
    let mut slots = SmallVec::with_capacity(slot_names.len());
    slots.push(0.0);
    slots.push(0.0);
    for &name in &slot_names[2..] {
        slots.push(resolve_surface_slot(name, env, captures)?);
    }
    Some(slots)
}

fn try_compile_fast_surface_leaf(
    weight: f64,
    source: &FuncSource,
    env: &Environment,
) -> Option<FastSurfaceLeaf> {
    if !env.let_scopes.borrow().is_empty() || !env.bindings.iter().all(Option::is_none) {
        return None;
    }
    let FuncSource::Compiled(args, body, captures) = source else {
        return None;
    };
    if args.len() != 2 || !intrinsics_unshadowed(body, args, env, captures) {
        return None;
    }
    match body.as_ref() {
        CompiledExpr::Const(Value::Vec3(pt)) => Some(FastSurfaceLeaf {
            weight,
            kind: FastSurfaceKind::Vec3(pt.map(FastScalarExpr::Const)),
            slots: smallvec![0.0, 0.0],
        }),
        CompiledExpr::MakeVec(items) if items.len() == 3 => {
            if items.iter().any(may_return_bool) {
                return None;
            }
            let mut slot_names = vec![args[0].as_str(), args[1].as_str()];
            let fx = compile_fast_scalar_with_env(&items[0], "\0", &mut slot_names, env)?;
            let fy = compile_fast_scalar_with_env(&items[1], "\0", &mut slot_names, env)?;
            let fz = compile_fast_scalar_with_env(&items[2], "\0", &mut slot_names, env)?;
            let slots = build_surface_slots(&slot_names, env, captures)?;
            Some(FastSurfaceLeaf {
                weight,
                kind: FastSurfaceKind::Vec3([fx, fy, fz]),
                slots,
            })
        },
        _ => {
            if may_return_bool(body) {
                return None;
            }
            let mut slot_names = vec![args[0].as_str(), args[1].as_str()];
            let fz = compile_fast_scalar_with_env(body, "\0", &mut slot_names, env)?;
            let slots = build_surface_slots(&slot_names, env, captures)?;
            Some(FastSurfaceLeaf {
                weight,
                kind: FastSurfaceKind::Scalar(fz),
                slots,
            })
        },
    }
}

#[derive(Clone, Debug)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub(super) struct SurfacePlot {
    initial: FuncSource,
    transitions: Vec<FuncTransition>,
    x_domain: [f64; 2],
    y_domain: [f64; 2],
    resolution: usize,
    #[cfg_attr(feature = "serde", serde(skip))]
    cached_mesh: SyncMemo<(SampleCacheKey, Arc<SurfaceMesh>)>,
}

impl SurfacePlot {
    pub(super) fn declare(
        old: Option<&Self>,
        props: &[Property],
        env: &Environment,
        time: u64,
    ) -> Result<Self, String> {
        let property = |name: &str| {
            props
                .iter()
                .find(|p| p.name == name)
                .map(|p| super::super::evaluate_expr(&p.value, env).map_err(|e| e.to_string()))
                .transpose()
        };

        let func = property("func")?;
        let mut plot = if let Some(plot) = old {
            plot.clone()
        } else {
            Self {
                initial: source(func.clone().ok_or("SurfacePlot requires func")?)?,
                transitions: Vec::new(),
                x_domain: DEFAULT_DOMAIN,
                y_domain: DEFAULT_DOMAIN,
                resolution: DEFAULT_RESOLUTION,
                cached_mesh: SyncMemo::default(),
            }
        };
        let x_domain = domain(property("x_domain")?, plot.x_domain, "x_domain")?;
        let y_domain = domain(property("y_domain")?, plot.y_domain, "y_domain")?;
        let resolution = match property("resolution")? {
            Some(Value::Num(n))
                if n.fract() == 0.0 && (2.0..=MAX_RESOLUTION as f64).contains(&n) =>
            {
                n as usize
            },
            None => plot.resolution,
            _ => {
                return Err(format!(
                    "SurfacePlot resolution must be an integer between 2 and {MAX_RESOLUTION}"
                ));
            },
        };

        if old.is_some_and(|old| {
            x_domain != old.x_domain || y_domain != old.y_domain || resolution != old.resolution
        }) {
            return Err(
                "SurfacePlot sampling domains and resolution are fixed at declaration".into()
            );
        }
        plot.x_domain = x_domain;
        plot.y_domain = y_domain;
        plot.resolution = resolution;
        if old.is_some()
            && let Some(func) = func
        {
            plot.assign("func", func, time, time, Easing::Linear)?;
        }
        Ok(plot)
    }

    pub(super) fn assign(
        &mut self,
        name: &str,
        value: Value,
        start: u64,
        end: u64,
        easing: Easing,
    ) -> Result<(), String> {
        if name != "func" {
            return Err(format!("SurfacePlot {name} is fixed at declaration"));
        }
        let to = source(value)?;
        let from = function_at(&self.initial, &self.transitions, start).1.to_func_source();
        self.transitions.retain(|transition| transition.start_ms < start);
        self.transitions.push(FuncTransition::new(
            start,
            end,
            easing,
            from,
            to,
            FuncBlendMode::Output,
        ));
        self.cached_mesh.take();
        Ok(())
    }

    pub(super) fn animated(&self) -> bool {
        !self.transitions.is_empty() || !local_source(&self.initial, None)
    }

    pub(super) fn freeze(&mut self, t: u64) {
        self.initial = function_at(&self.initial, &self.transitions, t).1.to_func_source();
        self.transitions.clear();
        self.cached_mesh.take();
    }

    pub(super) fn mesh(
        &self,
        t: u64,
        env: &Environment,
        func_override: Option<&Value>,
    ) -> Result<Arc<SurfaceMesh>, String> {
        let override_source = func_override.cloned().map(source).transpose()?;
        let (key, function) = override_source.as_ref().map_or_else(
            || function_at(&self.initial, &self.transitions, t),
            |source| (None, PlotFuncRef::Single(source)),
        );
        let key = cache_key(key, &function, env);
        if let Some(key) = &key
            && let Some((cached_key, mesh)) = &*self.cached_mesh.lock()
            && key == cached_key
        {
            return Ok(Arc::clone(mesh));
        }

        let raw_leaves = leaves(function);
        let fast_leaves: Option<Vec<FastSurfaceLeaf>> = raw_leaves
            .iter()
            .map(|(weight, src)| try_compile_fast_surface_leaf(*weight, src, env))
            .collect();

        let sampled_mesh = if let Some(mut fast_leaves) = fast_leaves {
            let mut sample = |x: f64, y: f64| {
                let mut point = [0.0; 3];
                for leaf in &mut fast_leaves {
                    leaf.slots[0] = x;
                    leaf.slots[1] = y;
                    match &leaf.kind {
                        FastSurfaceKind::Scalar(fz) => {
                            let height = fz.eval(0.0, &leaf.slots);
                            if !height.is_finite() {
                                return Ok(None);
                            }
                            point[0] += x * leaf.weight;
                            point[1] += y * leaf.weight;
                            point[2] += height * leaf.weight;
                        },
                        FastSurfaceKind::Vec3([fx, fy, fz]) => {
                            let px = fx.eval(0.0, &leaf.slots);
                            let py = fy.eval(0.0, &leaf.slots);
                            let pz = fz.eval(0.0, &leaf.slots);
                            if !(px.is_finite() && py.is_finite() && pz.is_finite()) {
                                return Ok(None);
                            }
                            point[0] += px * leaf.weight;
                            point[1] += py * leaf.weight;
                            point[2] += pz * leaf.weight;
                        },
                    }
                }
                Ok(point.iter().all(|value| value.is_finite()).then_some(point))
            };
            self.sample_grid(&mut sample)?
        } else {
            let mut evaluators: Vec<_> = raw_leaves
                .into_iter()
                .map(|(weight, source)| {
                    let FuncSource::Compiled(args, body, captures) = source else {
                        unreachable!()
                    };
                    let mut env = env.clone();
                    env.clear_bindings();
                    captures.merge_missing_into(&mut env);
                    (weight, &args[0], &args[1], body, env)
                })
                .collect();
            let mut sample = |x: f64, y: f64| {
                let mut point = [0.0; 3];
                for (weight, x_arg, y_arg, body, env) in &mut evaluators {
                    env.set_binding(x_arg, Value::Num(x));
                    env.set_binding(y_arg, Value::Num(y));
                    match evaluate_compiled_expr(body, env).map_err(|err| err.to_string())? {
                        // A scalar keeps the original height-field interpretation. A Vec3
                        // is a general parametric point; both forms are promoted before
                        // blending so transitions between forms interpolate model positions.
                        Value::Num(height) if height.is_finite() => {
                            point[0] += x * *weight;
                            point[1] += y * *weight;
                            point[2] += height * *weight;
                        },
                        Value::Vec3(position) if position.iter().all(|value| value.is_finite()) => {
                            for (component, value) in point.iter_mut().zip(position) {
                                *component += value * *weight;
                            }
                        },
                        Value::Num(_) | Value::Vec3(_) | Value::Null => return Ok(None),
                        _ => {
                            return Err(
                                "SurfacePlot func must return a number, Vec3, or null".into()
                            );
                        },
                    }
                }
                Ok(point.iter().all(|value| value.is_finite()).then_some(point))
            };
            self.sample_grid(&mut sample)?
        };

        let mesh = Arc::new(sampled_mesh);
        if let Some(key) = key {
            *self.cached_mesh.lock() = Some((key, Arc::clone(&mesh)));
        }
        Ok(mesh)
    }

    fn sample_grid(
        &self,
        sample: &mut impl FnMut(f64, f64) -> Result<Option<[f64; 3]>, String>,
    ) -> Result<SurfaceMesh, String> {
        let count = self.resolution;
        let total_samples = count * count;
        let mut vertices = Vec::with_capacity(total_samples);
        let mut uv = Vec::with_capacity(total_samples);
        let mut hole_index: Option<Vec<Option<usize>>> = None;
        let denom = (count.saturating_sub(1)).max(1) as f32;
        for row in 0..count {
            let y = coordinate(self.y_domain, row, count);
            let v_coord = row as f32 / denom;
            for column in 0..count {
                let x = coordinate(self.x_domain, column, count);
                let u_coord = column as f32 / denom;
                let linear = row * count + column;
                match sample(x, y)? {
                    Some(position) => {
                        let next = vertices.len();
                        vertices.push(position);
                        uv.push([u_coord, v_coord]);
                        if let Some(ref mut index) = hole_index {
                            index.push(Some(next));
                        }
                    },
                    None => {
                        let index = hole_index.get_or_insert_with(|| {
                            let mut idx = Vec::with_capacity(total_samples);
                            idx.extend((0..linear).map(Some));
                            idx
                        });
                        index.push(None);
                    },
                }
            }
        }

        let mut triangles = Vec::with_capacity(2 * (count - 1) * (count - 1));
        if let Some(index) = hole_index {
            for row in index.windows(2 * count).step_by(count) {
                let (bottom, top) = row.split_at(count);
                for column in 0..count - 1 {
                    let (a, b, c, d) =
                        (bottom[column], bottom[column + 1], top[column], top[column + 1]);
                    match (a, b, c, d) {
                        (Some(a), Some(b), Some(c), Some(d)) => {
                            triangles.extend([[a, b, d], [a, d, c]]);
                        },
                        (Some(a), Some(b), Some(c), None) => triangles.push([a, b, c]),
                        (Some(a), Some(b), None, Some(d)) => triangles.push([a, b, d]),
                        (Some(a), None, Some(c), Some(d)) => triangles.push([a, d, c]),
                        (None, Some(b), Some(c), Some(d)) => triangles.push([b, d, c]),
                        _ => {},
                    }
                }
            }
        } else {
            for row in 0..count - 1 {
                let bottom = row * count;
                let top = bottom + count;
                for column in 0..count - 1 {
                    let a = bottom + column;
                    let b = a + 1;
                    let c = top + column;
                    let d = c + 1;
                    triangles.push([a, b, d]);
                    triangles.push([a, d, c]);
                }
            }
        }
        let mut bounds = [[f64::INFINITY; 3], [f64::NEG_INFINITY; 3]];
        for vertex in &vertices {
            for (i, &v) in vertex.iter().enumerate() {
                bounds[0][i] = bounds[0][i].min(v);
                bounds[1][i] = bounds[1][i].max(v);
            }
        }
        let normals = smooth_vertex_normals(&vertices, &triangles);
        Ok(SurfaceMesh {
            prefix: None,
            buffer_origin: bounds[0],
            bounds,
            vertices,
            triangles,
            uv: Some(uv),
            normals: Some(normals),
            two_sided: true,
        })
    }
}

fn smooth_vertex_normals(vertices: &[[f64; 3]], triangles: &[[usize; 3]]) -> Vec<[f32; 3]> {
    let mut accum = vec![[0.0; 3]; vertices.len()];
    for &[a, b, c] in triangles {
        let ab = std::array::from_fn::<_, 3, _>(|i| vertices[b][i] - vertices[a][i]);
        let ac = std::array::from_fn::<_, 3, _>(|i| vertices[c][i] - vertices[a][i]);
        let n = [
            ab[1] * ac[2] - ab[2] * ac[1],
            ab[2] * ac[0] - ab[0] * ac[2],
            ab[0] * ac[1] - ab[1] * ac[0],
        ];
        for index in [a, b, c] {
            for axis in 0..3 {
                accum[index][axis] += n[axis];
            }
        }
    }
    accum
        .into_iter()
        .map(|n| {
            let len = (n[0] * n[0] + n[1] * n[1] + n[2] * n[2]).sqrt();
            if len.is_finite() && len > 1e-12 {
                n.map(|v| (v / len) as f32)
            } else {
                [0., 0., 1.]
            }
        })
        .collect()
}

fn domain(value: Option<Value>, default: [f64; 2], name: &str) -> Result<[f64; 2], String> {
    match value {
        Some(Value::Vec2([lo, hi])) if lo.is_finite() && hi.is_finite() && lo < hi => Ok([lo, hi]),
        None => Ok(default),
        _ => Err(format!("SurfacePlot {name} must contain two increasing finite values")),
    }
}

fn coordinate([lo, hi]: [f64; 2], index: usize, count: usize) -> f64 {
    let u = index as f64 / (count - 1) as f64;
    lo * (1.0 - u) + hi * u
}

fn source(value: Value) -> Result<FuncSource, String> {
    match value {
        Value::Closure(args, body, captures) if args.len() == 2 && args[0] != args[1] => {
            Ok(FuncSource::Compiled(args, body, captures))
        },
        _ => Err("SurfacePlot expects func: (x, y) => z or (u, v) => (x, y, z)".into()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ast::Expr;
    use crate::timeline::modifier_runtime::ir::BuiltinFn;

    fn declared(body: Expr, resolution: usize) -> SurfacePlot {
        SurfacePlot::declare(
            None,
            &[
                Property::new("func", Expr::Closure(vec!["x".into(), "y".into()], Box::new(body))),
                Property::new("resolution", Expr::Num(resolution as f64)),
            ],
            &Environment::new(),
            0,
        )
        .unwrap()
    }

    fn constant(value: f64) -> Value {
        Value::Closure(
            vec!["x".into(), "y".into()],
            Box::new(CompiledExpr::Const(Value::Num(value))),
            CapturedEnv::default(),
        )
    }

    fn constant_point(point: [f64; 3]) -> Value {
        Value::Closure(
            vec!["u".into(), "v".into()],
            Box::new(CompiledExpr::Const(Value::Vec3(point))),
            CapturedEnv::default(),
        )
    }

    fn distance_squared(a: [f64; 3], b: [f64; 3]) -> f64 {
        a.into_iter().zip(b).map(|(a, b)| (a - b).powi(2)).sum()
    }

    fn height(plot: &SurfacePlot, t: u64, env: &Environment) -> f64 {
        plot.mesh(t, env, None).unwrap().vertices[0][2]
    }

    #[test]
    fn fast_scalar_compiles_scalar_and_vec3_surface_closures_with_captures() {
        let mut env = crate::timeline::builtins::standard_environment();
        env.set("amp", Value::Num(2.5));
        let captures = CapturedEnv(
            std::collections::HashMap::from([
                ("phase".into(), Value::Num(0.75)),
                ("amp".into(), Value::Num(99.0)),
            ])
            .into(),
        );

        let scalar_src = FuncSource::Compiled(
            vec!["u".into(), "v".into()],
            Box::new(CompiledExpr::Binary(
                Box::new(CompiledExpr::CallBuiltin(
                    BuiltinFn::Sin,
                    vec![CompiledExpr::Binary(
                        Box::new(CompiledExpr::LoadEnv("u".into())),
                        BinaryOp::Add,
                        Box::new(CompiledExpr::LoadEnv("phase".into())),
                    )],
                )),
                BinaryOp::Mul,
                Box::new(CompiledExpr::Binary(
                    Box::new(CompiledExpr::CallBuiltin(
                        BuiltinFn::Cos,
                        vec![CompiledExpr::LoadEnv("v".into())],
                    )),
                    BinaryOp::Mul,
                    Box::new(CompiledExpr::LoadEnv("amp".into())),
                )),
            )),
            captures.clone(),
        );
        let fast_scalar = try_compile_fast_surface_leaf(1.0, &scalar_src, &env)
            .expect("scalar (u, v) closure should compile to FastScalarExpr");
        // Live frame env (`amp = 2.5`) shadows closure capture (`amp = 99.0`),
        // while `phase = 0.75` is read from closure capture.
        assert_eq!(fast_scalar.slots.as_slice(), &[0.0, 0.0, 0.75, 2.5]);

        let vec3_src = FuncSource::Compiled(
            vec!["u".into(), "v".into()],
            Box::new(CompiledExpr::MakeVec(vec![
                CompiledExpr::Binary(
                    Box::new(CompiledExpr::LoadEnv("v".into())),
                    BinaryOp::Mul,
                    Box::new(CompiledExpr::CallBuiltin(
                        BuiltinFn::Cos,
                        vec![CompiledExpr::LoadEnv("u".into())],
                    )),
                ),
                CompiledExpr::Binary(
                    Box::new(CompiledExpr::LoadEnv("v".into())),
                    BinaryOp::Mul,
                    Box::new(CompiledExpr::CallBuiltin(
                        BuiltinFn::Sin,
                        vec![CompiledExpr::LoadEnv("u".into())],
                    )),
                ),
                CompiledExpr::LoadEnv("amp".into()),
            ])),
            captures,
        );
        assert!(
            try_compile_fast_surface_leaf(1.0, &vec3_src, &env).is_some(),
            "3-tuple parametric (u, v) closure should compile to 3 FastScalarExprs"
        );
    }

    #[test]
    fn cell_with_one_missing_height_keeps_ccw_triangle() {
        let plot = declared(
            Expr::Conditional(
                Box::new(Expr::Binary(
                    Box::new(Expr::Ident("x".into())),
                    BinaryOp::Add,
                    Box::new(Expr::Ident("y".into())),
                )),
                Box::new(Expr::Num(4.0)),
                Box::new(Expr::Null),
            ),
            2,
        );
        // A hole at the lower-left corner requires the other diagonal.
        let mesh = plot
            .sample_grid(&mut |x, y| Ok(((x, y) != (-1.0, -1.0)).then_some([x, y, x + y])))
            .unwrap();
        assert_eq!(mesh.vertices, [[1.0, -1.0, 0.0], [-1.0, 1.0, 0.0], [1.0, 1.0, 2.0]]);
        assert_eq!(mesh.triangles, [[0, 2, 1]]);

        // A closure can explicitly leave out samples.
        let mesh = plot.mesh(0, &Environment::new(), None).unwrap();
        assert_eq!(mesh.vertices, [[-1.0, -1.0, 4.0], [1.0, 1.0, 4.0]]);
        assert!(mesh.triangles.is_empty());
    }

    #[test]
    fn model_mesh_cache_reuses_time_independent_samples() {
        let mut plot = declared(Expr::Num(0.0), 2);
        plot.initial = FuncSource::Compiled(
            vec!["x".into(), "y".into()],
            Box::new(CompiledExpr::CallBuiltin(
                BuiltinFn::Sin,
                vec![CompiledExpr::LoadEnv("x".into())],
            )),
            CapturedEnv::default(),
        );
        let mut env = crate::timeline::builtins::standard_environment();
        let first = plot.mesh(0, &env, None).unwrap();
        let orbit = plot.mesh(2050, &env, None).unwrap();
        assert!(Arc::ptr_eq(&first, &orbit));
        assert_eq!(first.vertices[0][2], (-1.0_f64).sin());

        env.set("sin", constant(4.0));
        // A shadowed builtin must go through the ordinary evaluator.
        assert!(plot.mesh(4050, &env, None).is_err());
    }

    #[test]
    fn model_mesh_reuses_helper_samples_and_tracks_callable_rebinding() {
        let mut plot = declared(Expr::Num(0.0), 2);
        plot.initial = FuncSource::Compiled(
            vec!["x".into(), "y".into()],
            Box::new(CompiledExpr::CallNamed(
                "height".into(),
                vec![(None, CompiledExpr::LoadEnv("x".into()))],
            )),
            CapturedEnv::default(),
        );
        let helper = |scale: f64| {
            Value::Closure(
                vec!["x".into()],
                Box::new(CompiledExpr::Binary(
                    Box::new(CompiledExpr::LoadEnv("x".into())),
                    BinaryOp::Mul,
                    Box::new(CompiledExpr::LoadEnv("scale".into())),
                )),
                CapturedEnv(
                    std::collections::HashMap::from([("scale".into(), Value::Num(scale))]).into(),
                ),
            )
        };
        let mut env = Environment::new();
        env.set("height", helper(2.));
        let first = plot.mesh(0, &env, None).unwrap();
        assert_eq!(first.vertices[0][2], -2.);
        // The helper's lexical capture wins within the invocation.
        env.set("scale", Value::Num(100.));
        assert!(Arc::ptr_eq(&first, &plot.mesh(2050, &env, None).unwrap()));

        env.set("height", helper(3.));
        let changed = plot.mesh(2050, &env, None).unwrap();
        assert_eq!(changed.vertices[0][2], -3.);
        assert!(!Arc::ptr_eq(&first, &changed));
        env.set("height", Value::Num(0.));
        assert!(plot.mesh(2050, &env, None).is_err());
        env.set("height", helper(2.));
        assert_eq!(plot.mesh(0, &env, None).unwrap().vertices, first.vertices);
    }

    #[test]
    fn time_dependent_mesh_uses_current_frame_binding() {
        let plot = declared(Expr::Ident("t".into()), 2);
        let mut env = Environment::new();
        env.set("t", Value::Num(20.0));
        let late = plot.mesh(2000, &env, None).unwrap();
        env.set("t", Value::Num(10.0));
        let early = plot.mesh(1000, &env, None).unwrap();
        assert_eq!(late.vertices[0][2], 20.0);
        assert_eq!(early.vertices[0][2], 10.0);
        assert!(plot.animated());
    }

    #[test]
    fn vec3_closure_samples_parametric_positions_over_xy_domains() {
        let body = Expr::Tuple(vec![
            Expr::Ident("u".into()),
            Expr::Ident("v".into()),
            Expr::Num(7.0),
        ]);
        let plot = SurfacePlot::declare(
            None,
            &[
                Property::new("func", Expr::Closure(vec!["u".into(), "v".into()], Box::new(body))),
                Property::new("x_domain", Expr::Tuple(vec![Expr::Num(0.0), Expr::Num(4.0)])),
                Property::new("y_domain", Expr::Tuple(vec![Expr::Num(-2.0), Expr::Num(2.0)])),
                Property::new("resolution", Expr::Num(3.0)),
            ],
            &Environment::new(),
            0,
        )
        .unwrap();
        let mesh = plot.mesh(0, &Environment::new(), None).unwrap();
        assert_eq!(
            mesh.vertices,
            [
                [0., -2., 7.],
                [2., -2., 7.],
                [4., -2., 7.],
                [0., 0., 7.],
                [2., 0., 7.],
                [4., 0., 7.],
                [0., 2., 7.],
                [2., 2., 7.],
                [4., 2., 7.],
            ]
        );
        assert_eq!(mesh.triangles.len(), 8);
        assert_eq!(mesh.bounds, [[0., -2., 7.], [4., 2., 7.]]);
        assert!(Arc::ptr_eq(&mesh, &plot.mesh(2050, &Environment::new(), None).unwrap()));
    }

    #[test]
    fn inclusive_domains_close_a_periodic_torus_without_extra_wrap_cells() {
        let tau = std::f64::consts::TAU;
        let plot = SurfacePlot::declare(
            None,
            &[
                Property::new(
                    "func",
                    Expr::Closure(vec!["u".into(), "v".into()], Box::new(Expr::Num(0.0))),
                ),
                Property::new("x_domain", Expr::Tuple(vec![Expr::Num(0.0), Expr::Num(tau)])),
                Property::new("y_domain", Expr::Tuple(vec![Expr::Num(0.0), Expr::Num(tau)])),
                Property::new("resolution", Expr::Num(17.0)),
            ],
            &Environment::new(),
            0,
        )
        .unwrap();
        let mesh = plot
            .sample_grid(&mut |u, v| {
                let radius = 3.0 + v.cos();
                Ok(Some([radius * u.cos(), radius * u.sin(), v.sin()]))
            })
            .unwrap();
        let count = plot.resolution;
        for index in 0..count {
            let start_u = mesh.vertices[index * count];
            let end_u = mesh.vertices[index * count + count - 1];
            let start_v = mesh.vertices[index];
            let end_v = mesh.vertices[(count - 1) * count + index];
            assert!(distance_squared(start_u, end_u) < 1e-24);
            assert!(distance_squared(start_v, end_v) < 1e-24);
        }
        assert_eq!(mesh.triangles.len(), 2 * (count - 1).pow(2));
    }

    #[test]
    fn vector_and_scalar_samples_transition_in_model_space() {
        let mut plot = declared(Expr::Num(0.0), 2);
        let env = Environment::new();
        plot.assign("func", constant_point([2., 4., 6.]), 100, 500, Easing::Linear)
            .unwrap();
        let start = plot.mesh(100, &env, None).unwrap();
        let middle = plot.mesh(300, &env, None).unwrap();
        let end = plot.mesh(500, &env, None).unwrap();
        assert_eq!(start.vertices[0], [-1., -1., 0.]);
        assert_eq!(middle.vertices[0], [0.5, 1.5, 3.]);
        assert_eq!(end.vertices[0], [2., 4., 6.]);
        assert_eq!(plot.mesh(300, &env, None).unwrap().vertices[0], middle.vertices[0]);
        assert_eq!(plot.mesh(100, &env, None).unwrap().vertices[0], start.vertices[0]);
    }

    #[test]
    fn non_finite_vec3_sample_is_omitted_and_wrong_result_type_errors() {
        let plot = declared(
            Expr::Tuple(vec![
                Expr::Ident("x".into()),
                Expr::Ident("y".into()),
                Expr::Num(f64::NAN),
            ]),
            2,
        );
        let mesh = plot.mesh(0, &Environment::new(), None).unwrap();
        assert!(mesh.vertices.is_empty());
        assert!(mesh.triangles.is_empty());

        let invalid = declared(Expr::Bool(true), 2);
        assert!(invalid.mesh(0, &Environment::new(), None).unwrap_err().contains("Vec3"));
    }

    #[test]
    fn frame_override_leaves_the_baseline_mesh_cache_intact() {
        let plot = declared(Expr::Ident("x".into()), 2);
        let env = Environment::new();
        let baseline = plot.mesh(0, &env, None).unwrap();
        let overridden = plot.mesh(400, &env, Some(&constant(5.0))).unwrap();
        assert_eq!(overridden.vertices[0][2], 5.0);
        assert!(Arc::ptr_eq(&baseline, &plot.mesh(800, &env, None).unwrap()));
    }

    #[test]
    fn interrupted_height_transition_supports_backward_scrub() {
        let mut plot = declared(Expr::Num(0.0), 2);
        let env = Environment::new();
        plot.assign("func", constant(8.0), 100, 500, Easing::Linear).unwrap();
        plot.assign("func", constant(20.0), 300, 700, Easing::Linear).unwrap();

        let settled = plot.mesh(700, &env, None).unwrap();
        assert_eq!(settled.vertices[0][2], 20.0);
        assert!(Arc::ptr_eq(&settled, &plot.mesh(800, &env, None).unwrap()));
        assert_eq!(height(&plot, 500, &env), 12.0);
        assert_eq!(height(&plot, 300, &env), 4.0);
        assert_eq!(height(&plot, 200, &env), 2.0);
        assert_eq!(height(&plot, 0, &env), 0.0);
        plot.freeze(500);
        assert!(!plot.animated());
        assert_eq!(height(&plot, 0, &env), 12.0);
        assert_eq!(height(&plot, 850, &env), 12.0);
    }

    #[test]
    fn sampling_limit_applies_to_construction() {
        let plot = declared(Expr::Num(0.0), MAX_RESOLUTION);
        let maximum = plot.mesh(0, &Environment::new(), None).unwrap();
        assert_eq!(maximum.vertices.len(), MAX_RESOLUTION.pow(2));
        assert_eq!(maximum.triangles.len(), 2 * (MAX_RESOLUTION - 1).pow(2));

        assert!(
            SurfacePlot::declare(
                Some(&plot),
                &[Property::new(
                    "resolution",
                    Expr::Num((MAX_RESOLUTION + 1) as f64)
                )],
                &Environment::new(),
                0,
            )
            .unwrap_err()
            .contains("resolution")
        );
    }

    #[test]
    fn surface_mesh_emits_smooth_unit_normals_and_two_sided_flag() {
        let plot = declared(Expr::Num(0.0), 4);
        let mesh = plot.mesh(0, &Environment::new(), None).unwrap();
        assert!(mesh.two_sided);
        let normals = mesh.normals.as_ref().expect("SurfacePlot emits smooth normals");
        assert_eq!(normals.len(), mesh.vertices.len());
        for n in normals {
            let len = (n[0] * n[0] + n[1] * n[1] + n[2] * n[2]).sqrt();
            assert!((len - 1.0).abs() < 1e-5);
            assert!((n[2] - 1.0).abs() < 1e-5);
        }
    }
}
