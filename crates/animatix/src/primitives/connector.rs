//! Smart orthogonal connector primitive.

use crate::ast::{Expr, Property};
use crate::diagnostics::Diagnostic;
use crate::primitives::{AssignmentCtx, EvaluateCtx, Primitive, RenderCommand};
use crate::renderer::error::RenderError;
use crate::timeline::callout_geometry::TargetResolver;
use crate::timeline::property_track::TrackAccessor;
use crate::timeline::{
    ActorCaps, ConnectorEndpoint, ConnectorRouting, Environment, SceneAnchor, SceneDimensions,
    Value,
};

/// Helper to parse a `ConnectorEndpoint` from an expression in the build environment.
pub fn parse_connector_endpoint(expr: &Expr, env: &Environment) -> Option<ConnectorEndpoint> {
    // Preserve a verified actor anchor before numeric evaluation snapshots its
    // current position. Ordinary object fields and scene coordinates stay numeric.
    if let Some((actor, point, offset)) =
        crate::timeline::lookup::actor_point_reference_with_offset(expr, env)
    {
        return Some(match point {
            crate::timeline::ActorPoint::Bounds(anchor) => ConnectorEndpoint::Target {
                actor,
                anchor: Some(anchor),
                offset,
            },
            crate::timeline::ActorPoint::Origin | crate::timeline::ActorPoint::Centroid => {
                ConnectorEndpoint::BoundActor {
                    actor,
                    point,
                    offset,
                    id: None,
                }
            },
        });
    }
    match crate::timeline::evaluate_expr(expr, env) {
        Ok(Value::Vec2([x, y])) => return Some(ConnectorEndpoint::Point([x as f32, y as f32])),
        Ok(Value::ActorRef(actor)) => {
            return Some(ConnectorEndpoint::Target {
                actor: actor.label().to_string(),
                anchor: None,
                offset: [0.0, 0.0],
            });
        },
        _ => {}, // Authored anchor metadata and symbolic targets resolve below.
    }
    match expr {
        Expr::Tuple(items) if items.len() == 2 => {
            // Check if (x, y) numeric coordinate tuple
            let eval_x = crate::timeline::evaluate_expr(&items[0], env).ok();
            let eval_y = crate::timeline::evaluate_expr(&items[1], env).ok();
            if let (Some(Value::Num(x)), Some(Value::Num(y))) = (eval_x, eval_y) {
                return Some(ConnectorEndpoint::Point([x as f32, y as f32]));
            }

            // Otherwise check (node, anchor)
            let node_name = match &items[0] {
                Expr::Ident(s) | Expr::Str(s) => s.clone(),
                Expr::Path(_) | Expr::Field(..) => {
                    crate::timeline::lookup::parse_actor_ref_literal(&items[0])?
                },
                _ => return None,
            };
            let anchor_name = match &items[1] {
                Expr::Ident(s) | Expr::Str(s) => s.clone(),
                _ => return None,
            };
            let anchor = SceneAnchor::from_str(&anchor_name.replace('-', "_"));
            Some(ConnectorEndpoint::Target {
                actor: node_name,
                anchor,
                offset: [0.0, 0.0],
            })
        },
        Expr::Path(_) | Expr::Field(..) => Some(ConnectorEndpoint::Target {
            actor: crate::timeline::lookup::parse_actor_ref_literal(expr)?,
            anchor: None,
            offset: [0.0, 0.0],
        }),
        Expr::Ident(s) | Expr::Str(s) => Some(ConnectorEndpoint::Target {
            actor: s.clone(),
            anchor: None,
            offset: [0.0, 0.0],
        }),
        _ => None,
    }
}

/// Resolve a connector endpoint to world-space coordinates and normal direction.
pub fn resolve_connector_endpoint(
    endpoint: &ConnectorEndpoint,
    target_resolver: Option<&dyn TargetResolver>,
    time_ms: u64,
    scene_dimensions: SceneDimensions,
    other_pos: Option<[f32; 2]>,
) -> ([f32; 2], [f32; 2]) {
    match endpoint {
        ConnectorEndpoint::Point(pt) => {
            let norm = match other_pos {
                Some(other) => {
                    let dx = other[0] - pt[0];
                    let dy = other[1] - pt[1];
                    let len = (dx * dx + dy * dy).sqrt();
                    if len > 1e-4 {
                        [dx / len, dy / len]
                    } else {
                        [1.0, 0.0]
                    }
                },
                None => [1.0, 0.0],
            };
            (*pt, norm)
        },
        ConnectorEndpoint::Target {
            actor,
            anchor,
            offset,
        } => {
            if let Some(resolver) = target_resolver
                && let Some((center, half_size)) =
                    resolver.target_bounds(actor, time_ms, scene_dimensions)
            {
                let (pt, norm) = resolve_connector_anchor(center, half_size, *anchor, other_pos);
                return ([pt[0] + offset[0], pt[1] + offset[1]], norm);
            }
            ([0.0, 0.0], [1.0, 0.0])
        },
        ConnectorEndpoint::BoundActor {
            id, point, offset, ..
        } => bound_connector_point(target_resolver, *id, *point)
            .map(|(pt, norm)| ([pt[0] + offset[0], pt[1] + offset[1]], norm))
            .unwrap_or(([0.0, 0.0], [1.0, 0.0])),
    }
}

fn bound_connector_point(
    resolver: Option<&dyn TargetResolver>,
    id: Option<crate::timeline::EntityId>,
    point: crate::timeline::ActorPoint,
) -> Option<([f32; 2], [f32; 2])> {
    let p = resolver?.actor_point(id?, point)?;
    let normal = match point {
        crate::timeline::ActorPoint::Bounds(anchor) => {
            resolve_connector_anchor([0.0; 2], [0.0; 2], Some(anchor), None).1
        },
        crate::timeline::ActorPoint::Origin | crate::timeline::ActorPoint::Centroid => [0.0; 2],
    };
    Some(([p.x as f32, p.y as f32], normal))
}

/// Select an anchor using already-resolved world bounds.
fn resolve_connector_anchor(
    center: [f32; 2],
    half_size: [f32; 2],
    anchor: Option<SceneAnchor>,
    other_pos: Option<[f32; 2]>,
) -> ([f32; 2], [f32; 2]) {
    let resolved_anchor = anchor.unwrap_or_else(|| {
        // Auto-choose the most direct anchor side facing the other position
        match other_pos {
            Some(other) => {
                let dx = other[0] - center[0];
                let dy = other[1] - center[1];
                if dx.abs() >= dy.abs() {
                    if dx >= 0.0 {
                        SceneAnchor::Right
                    } else {
                        SceneAnchor::Left
                    }
                } else {
                    if dy >= 0.0 {
                        SceneAnchor::Bottom
                    } else {
                        SceneAnchor::Top
                    }
                }
            },
            None => SceneAnchor::Right,
        }
    });

    const FRAC: f32 = std::f32::consts::FRAC_1_SQRT_2;
    match resolved_anchor {
        SceneAnchor::Left => ([center[0] - half_size[0], center[1]], [-1.0, 0.0]),
        SceneAnchor::Right => ([center[0] + half_size[0], center[1]], [1.0, 0.0]),
        SceneAnchor::Top => ([center[0], center[1] - half_size[1]], [0.0, -1.0]),
        SceneAnchor::Bottom => ([center[0], center[1] + half_size[1]], [0.0, 1.0]),
        SceneAnchor::Center => (center, [0.0, 0.0]),
        SceneAnchor::TopLeft => {
            ([center[0] - half_size[0], center[1] - half_size[1]], [-FRAC, -FRAC])
        },
        SceneAnchor::TopRight => {
            ([center[0] + half_size[0], center[1] - half_size[1]], [FRAC, -FRAC])
        },
        SceneAnchor::BottomLeft => {
            ([center[0] - half_size[0], center[1] + half_size[1]], [-FRAC, FRAC])
        },
        SceneAnchor::BottomRight => {
            ([center[0] + half_size[0], center[1] + half_size[1]], [FRAC, FRAC])
        },
    }
}

/// Resolve a connector endpoint into its own command coordinate space.
/// Numeric points are authored locally; actor targets come from world bounds.
/// The renderer applies `world_from_local` once to the returned path.
pub(crate) fn resolve_connector_endpoint_local(
    endpoint: &ConnectorEndpoint,
    target_resolver: Option<&dyn TargetResolver>,
    time_ms: u64,
    scene_dimensions: SceneDimensions,
    other_local: Option<[f32; 2]>,
    world_from_local: kurbo::Affine,
) -> Option<([f32; 2], [f32; 2])> {
    if matches!(endpoint, ConnectorEndpoint::Point(_)) {
        return Some(resolve_connector_endpoint(
            endpoint,
            target_resolver,
            time_ms,
            scene_dimensions,
            other_local,
        ));
    }
    // Missing target bounds do not denote the world's origin. Omit the
    // connector rather than inventing a dangling endpoint at a transformed zero.
    // A collapsed target connector has no invertible local coordinate frame.
    // Skip its geometry for this frame instead of emitting NaN path commands.
    let determinant = world_from_local.determinant();
    if !determinant.is_finite() || determinant == 0.0 {
        return None;
    }
    let local_from_world = world_from_local.inverse();
    let other_world = other_local.map(|point| {
        let point = world_from_local * kurbo::Point::new(point[0] as f64, point[1] as f64);
        [point.x as f32, point.y as f32]
    });
    let (point, normal) = match endpoint {
        ConnectorEndpoint::Target {
            actor,
            anchor,
            offset,
        } => {
            let (center, half_size) =
                target_resolver?.target_bounds(actor, time_ms, scene_dimensions)?;
            let (pt, norm) = resolve_connector_anchor(center, half_size, *anchor, other_world);
            ([pt[0] + offset[0], pt[1] + offset[1]], norm)
        },
        ConnectorEndpoint::BoundActor {
            id, point, offset, ..
        } => {
            let (pt, norm) = bound_connector_point(target_resolver, *id, *point)?;
            ([pt[0] + offset[0], pt[1] + offset[1]], norm)
        },
        ConnectorEndpoint::Point(_) => return None,
    };
    let point = local_from_world * kurbo::Point::new(point[0] as f64, point[1] as f64);
    let [a, b, c, d, _, _] = local_from_world.as_coeffs();
    let direction = kurbo::Vec2::new(
        a * normal[0] as f64 + c * normal[1] as f64,
        b * normal[0] as f64 + d * normal[1] as f64,
    );
    let length = direction.hypot();
    let normal = if length > 0.0 {
        direction / length
    } else {
        direction
    };
    let result = ([point.x as f32, point.y as f32], [normal.x as f32, normal.y as f32]);
    if result.0.iter().chain(result.1.iter()).all(|value| value.is_finite()) {
        Some(result)
    } else {
        None
    }
}

/// Compute waypoints for connector routing.
pub fn route_connector(
    from: [f32; 2],
    norm_from: [f32; 2],
    to: [f32; 2],
    norm_to: [f32; 2],
    routing: ConnectorRouting,
    margin: f32,
) -> Vec<[f32; 2]> {
    match routing {
        ConnectorRouting::Straight => vec![from, to],
        ConnectorRouting::LBend => {
            if norm_from[0].abs() > 0.5 {
                vec![from, [to[0], from[1]], to]
            } else if norm_from[1].abs() > 0.5 {
                vec![from, [from[0], to[1]], to]
            } else {
                vec![from, [to[0], from[1]], to]
            }
        },
        ConnectorRouting::Elbow => {
            // Both horizontal (e.g. Right -> Left or Left -> Right)
            if norm_from[0].abs() > 0.5 && norm_to[0].abs() > 0.5 {
                let forward = (norm_from[0] > 0.0 && from[0] + margin <= to[0] - margin)
                    || (norm_from[0] < 0.0 && from[0] - margin >= to[0] + margin);
                if forward {
                    let mid_x = (from[0] + to[0]) * 0.5;
                    vec![from, [mid_x, from[1]], [mid_x, to[1]], to]
                } else {
                    let mid_y = if from[1] <= to[1] {
                        (from[1] + to[1]) * 0.5
                    } else {
                        from[1] - margin * 2.0
                    };
                    let x1 = from[0] + norm_from[0] * margin;
                    let x2 = to[0] + norm_to[0] * margin;
                    vec![
                        from,
                        [x1, from[1]],
                        [x1, mid_y],
                        [x2, mid_y],
                        [x2, to[1]],
                        to,
                    ]
                }
            }
            // Both vertical (e.g. Bottom -> Top or Top -> Bottom)
            else if norm_from[1].abs() > 0.5 && norm_to[1].abs() > 0.5 {
                let forward = (norm_from[1] > 0.0 && from[1] + margin <= to[1] - margin)
                    || (norm_from[1] < 0.0 && from[1] - margin >= to[1] + margin);
                if forward {
                    let mid_y = (from[1] + to[1]) * 0.5;
                    vec![from, [from[0], mid_y], [to[0], mid_y], to]
                } else {
                    let mid_x = (from[0] + to[0]) * 0.5;
                    let y1 = from[1] + norm_from[1] * margin;
                    let y2 = to[1] + norm_to[1] * margin;
                    vec![
                        from,
                        [from[0], y1],
                        [mid_x, y1],
                        [mid_x, y2],
                        [to[0], y2],
                        to,
                    ]
                }
            }
            // Horizontal start, Vertical end
            else if norm_from[0].abs() > 0.5 && norm_to[1].abs() > 0.5 {
                vec![from, [to[0], from[1]], to]
            }
            // Vertical start, Horizontal end
            else if norm_from[1].abs() > 0.5 && norm_to[0].abs() > 0.5 {
                vec![from, [from[0], to[1]], to]
            }
            // Default step elbow
            else {
                let mid_x = (from[0] + to[0]) * 0.5;
                vec![from, [mid_x, from[1]], [mid_x, to[1]], to]
            }
        },
        ConnectorRouting::Curved => {
            let (_, c1, c2) = curved_control_points(from, norm_from, to, norm_to, margin);
            vec![from, c1, c2, to]
        },
    }
}

const CURVED_HANDLE_RATIO: f32 = 0.4;
const CURVED_HANDLE_MARGIN_MULT: f32 = 1.5;
const CURVED_HANDLE_MAX_PX: f32 = 220.0;

fn curved_control_points(
    from: [f32; 2],
    norm_from: [f32; 2],
    to: [f32; 2],
    norm_to: [f32; 2],
    margin: f32,
) -> (f32, [f32; 2], [f32; 2]) {
    let dist = (to[0] - from[0]).hypot(to[1] - from[1]);
    let min_handle = if margin.is_finite() {
        (margin * CURVED_HANDLE_MARGIN_MULT).clamp(0.0, CURVED_HANDLE_MAX_PX)
    } else {
        0.0
    };
    let handle = (dist * CURVED_HANDLE_RATIO).clamp(min_handle, CURVED_HANDLE_MAX_PX);
    let c1 = [
        from[0] + norm_from[0] * handle,
        from[1] + norm_from[1] * handle,
    ];
    let c2 = [to[0] + norm_to[0] * handle, to[1] + norm_to[1] * handle];
    (dist, c1, c2)
}

/// Build a smooth cubic Bézier connector shaft and optional arrowhead from
/// `[from, c1, c2, to]` control points.
pub fn build_curved_connector_path(
    from: [f32; 2],
    norm_from: [f32; 2],
    to: [f32; 2],
    norm_to: [f32; 2],
    margin: f32,
    has_arrow: bool,
    head_size: f32,
) -> (kurbo::BezPath, Option<kurbo::BezPath>) {
    let (dist, c1, c2) = curved_control_points(from, norm_from, to, norm_to, margin);

    let mut tangent_x = to[0] - c2[0];
    let mut tangent_y = to[1] - c2[1];
    let tlen = tangent_x.hypot(tangent_y);
    if tlen < 1e-4 {
        tangent_x = to[0] - from[0];
        tangent_y = to[1] - from[1];
    }
    let dir_len = tangent_x.hypot(tangent_y).max(1e-4);
    let ux = tangent_x / dir_len;
    let uy = tangent_y / dir_len;

    let (shaft_end, arrowhead) = if has_arrow && head_size > 0.0 && dist > 1e-2 {
        let base_x = to[0] - ux * head_size;
        let base_y = to[1] - uy * head_size;
        let half_w = head_size * 0.45;
        let px = -uy;
        let py = ux;
        let mut arrow = kurbo::BezPath::new();
        arrow.move_to(kurbo::Point::new(to[0] as f64, to[1] as f64));
        arrow.line_to(kurbo::Point::new(
            (base_x + px * half_w) as f64,
            (base_y + py * half_w) as f64,
        ));
        arrow.line_to(kurbo::Point::new(
            (base_x - px * half_w) as f64,
            (base_y - py * half_w) as f64,
        ));
        arrow.close_path();
        ([base_x, base_y], Some(arrow))
    } else {
        (to, None)
    };

    let mut shaft = kurbo::BezPath::new();
    shaft.move_to(kurbo::Point::new(from[0] as f64, from[1] as f64));
    shaft.curve_to(
        kurbo::Point::new(c1[0] as f64, c1[1] as f64),
        kurbo::Point::new(c2[0] as f64, c2[1] as f64),
        kurbo::Point::new(shaft_end[0] as f64, shaft_end[1] as f64),
    );
    (shaft, arrowhead)
}

/// Build shaft Bézier path with fillets and an optional arrowhead.
pub fn build_connector_path(
    waypoints: &[[f32; 2]],
    corner_radius: f32,
    has_arrow: bool,
    head_size: f32,
) -> (kurbo::BezPath, Option<kurbo::BezPath>) {
    if waypoints.len() < 2 {
        let mut empty = kurbo::BezPath::new();
        if let Some(p) = waypoints.first() {
            empty.move_to(kurbo::Point::new(p[0] as f64, p[1] as f64));
        }
        return (empty, None);
    }

    // Deduplicate consecutive identical points
    let mut clean_pts: Vec<[f32; 2]> = Vec::with_capacity(waypoints.len());
    for &p in waypoints {
        if let Some(last) = clean_pts.last()
            && (p[0] - last[0]).hypot(p[1] - last[1]) < 0.1
        {
            continue;
        }
        clean_pts.push(p);
    }

    if clean_pts.len() < 2 {
        return (kurbo::BezPath::new(), None);
    }

    let end_pt = clean_pts[clean_pts.len() - 1];
    let prev_to_end = clean_pts[clean_pts.len() - 2];
    let dx = end_pt[0] - prev_to_end[0];
    let dy = end_pt[1] - prev_to_end[1];
    let last_seg_len = (dx * dx + dy * dy).sqrt();

    let (arrow_path, shaft_end_pt) = if has_arrow && last_seg_len > 1e-3 {
        let dir_x = (dx / last_seg_len) as f64;
        let dir_y = (dy / last_seg_len) as f64;
        let perp_x = -dir_y;
        let perp_y = dir_x;

        let head_size = (head_size as f64).max(2.0);
        let tip_len = head_size;
        let half_width = head_size * 0.4;

        let to_x = end_pt[0] as f64;
        let to_y = end_pt[1] as f64;
        let base_x = to_x - dir_x * tip_len;
        let base_y = to_y - dir_y * tip_len;

        let mut arrow = kurbo::BezPath::new();
        arrow.move_to(kurbo::Point::new(to_x, to_y));
        arrow
            .line_to(kurbo::Point::new(base_x + perp_x * half_width, base_y + perp_y * half_width));
        arrow
            .line_to(kurbo::Point::new(base_x - perp_x * half_width, base_y - perp_y * half_width));
        arrow.close_path();

        let adjusted_end = [base_x as f32, base_y as f32];
        (Some(arrow), adjusted_end)
    } else {
        (None, end_pt)
    };

    let n = clean_pts.len();
    let mut shaft = kurbo::BezPath::new();
    shaft.move_to(kurbo::Point::new(clean_pts[0][0] as f64, clean_pts[0][1] as f64));

    for i in 1..n - 1 {
        let prev = clean_pts[i - 1];
        let curr = clean_pts[i];
        let next = if i == n - 2 && has_arrow {
            shaft_end_pt
        } else {
            clean_pts[i + 1]
        };

        let in_dx = (prev[0] - curr[0]) as f64;
        let in_dy = (prev[1] - curr[1]) as f64;
        let in_len = (in_dx * in_dx + in_dy * in_dy).sqrt();

        let out_dx = (next[0] - curr[0]) as f64;
        let out_dy = (next[1] - curr[1]) as f64;
        let out_len = (out_dx * out_dx + out_dy * out_dy).sqrt();

        let r = (corner_radius as f64).min(in_len * 0.5).min(out_len * 0.5);

        if r > 0.5 && in_len > 1e-4 && out_len > 1e-4 {
            let start_x = curr[0] as f64 + (in_dx / in_len) * r;
            let start_y = curr[1] as f64 + (in_dy / in_len) * r;
            let end_x = curr[0] as f64 + (out_dx / out_len) * r;
            let end_y = curr[1] as f64 + (out_dy / out_len) * r;

            shaft.line_to(kurbo::Point::new(start_x, start_y));
            shaft.quad_to(
                kurbo::Point::new(curr[0] as f64, curr[1] as f64),
                kurbo::Point::new(end_x, end_y),
            );
        } else {
            shaft.line_to(kurbo::Point::new(curr[0] as f64, curr[1] as f64));
        }
    }

    shaft.line_to(kurbo::Point::new(shaft_end_pt[0] as f64, shaft_end_pt[1] as f64));
    (shaft, arrow_path)
}

/// The `Connector` primitive.
pub struct ConnectorPrimitive;

/// Singleton instance of `ConnectorPrimitive`.
pub const CONNECTOR: ConnectorPrimitive = ConnectorPrimitive;

impl Primitive for ConnectorPrimitive {
    fn type_name(&self) -> &str {
        "Connector"
    }

    fn handle_assignment(
        &self,
        property: &str,
        value: &Expr,
        ctx: &mut AssignmentCtx,
        env: &Environment,
        _diagnostics: &mut Vec<Diagnostic>,
        _subject: &str,
    ) -> bool {
        let geometry =
            ctx.geometry.as_mut().expect("Connector assignment requires the geometry tier");
        match property {
            "from" => {
                if let Some(endpoint) = parse_connector_endpoint(value, env) {
                    geometry.extras_mut().connector_from.ensure(endpoint.clone()).add_keyframe(
                        ctx.t_start_ms,
                        endpoint,
                        ctx.easing,
                    );
                    return true;
                }
            },
            "to" => {
                if let Some(endpoint) = parse_connector_endpoint(value, env) {
                    geometry.extras_mut().connector_to.ensure(endpoint.clone()).add_keyframe(
                        ctx.t_start_ms,
                        endpoint,
                        ctx.easing,
                    );
                    return true;
                }
            },
            "routing" => {
                let routing_str = match value {
                    Expr::Ident(s) | Expr::Str(s) => s.as_str(),
                    _ => "elbow",
                };
                let routing =
                    routing_str.parse::<ConnectorRouting>().unwrap_or(ConnectorRouting::Elbow);
                geometry.extras_mut().connector_routing.ensure(routing).add_keyframe(
                    ctx.t_start_ms,
                    routing,
                    ctx.easing,
                );
                return true;
            },
            "arrow" => {
                let arrow_val = match value {
                    Expr::Bool(b) => *b,
                    Expr::Ident(s) => s == "true",
                    _ => true,
                };
                geometry.extras_mut().connector_arrow.ensure(arrow_val).add_keyframe(
                    ctx.t_start_ms,
                    arrow_val,
                    ctx.easing,
                );
                return true;
            },
            _ => {},
        }
        false
    }

    fn evaluate(
        &self,
        ctx: &EvaluateCtx,
        text_ctx: Option<&mut crate::primitives::TextCompileCtx>,
    ) -> Result<Option<Vec<RenderCommand>>, RenderError> {
        crate::timeline::behavior::builtin::annotation::evaluate_connector(ctx, text_ctx)
    }

    fn default_props(&self, _scene: &SceneDimensions) -> Vec<Property> {
        vec![
            Property::new("from", Expr::Tuple(vec![Expr::Num(0.0), Expr::Num(0.0)])),
            Property::new("to", Expr::Tuple(vec![Expr::Num(100.0), Expr::Num(100.0)])),
            Property::new("routing", Expr::Str("elbow".into())),
            Property::new("arrow", Expr::Bool(true)),
            Property::new("corner_radius", Expr::Num(8.0)),
        ]
    }

    fn default_color_key(&self, property: &str, _caps: &ActorCaps) -> Option<&'static str> {
        match property {
            "stroke" | "color" => Some("theme.color.ink"),
            _ => None,
        }
    }
}
