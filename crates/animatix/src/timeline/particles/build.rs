use super::{Emitter, FieldMode, Motion, Schedule, Style, hash, schedule::Train};
use crate::ast::{Expr, InlineItem, Modifier, Property};
use crate::diagnostics::{Diagnostic, DiagnosticCode, DiagnosticPhase};
use crate::timeline::actions::BuiltinInvocation;
use crate::timeline::{ActorPoint, EntityId, Environment, Timeline, Value, evaluate_expr};

fn issue(subject: &str, msg: impl Into<String>) -> Diagnostic {
    Diagnostic::error(DiagnosticCode::InvalidPropertyValue, DiagnosticPhase::Build, msg.into())
        .with_subject(subject)
}
fn number(value: Value, lo: f64, hi: f64) -> Result<f64, String> {
    match value {
        Value::Num(n) if n.is_finite() && (lo..=hi).contains(&n) => Ok(n),
        _ => Err(format!("expected a finite number between {lo} and {hi}")),
    }
}
fn range(value: Value, min: f64) -> Result<[f64; 2], String> {
    match value {
        Value::Vec2([lo, hi]) if lo.is_finite() && hi.is_finite() && lo >= min && lo <= hi => {
            Ok([lo, hi])
        },
        _ => Err("expected a finite (minimum, maximum) pair in ascending order".into()),
    }
}
fn seconds(value: Value, lo: f64, hi: f64) -> Result<f64, String> {
    let value = match value {
        Value::Duration(v) => Value::Num(v),
        other => other,
    };
    number(value, lo, hi)
}
fn integer(value: Value, lo: u32, hi: u32) -> Result<u32, String> {
    let n = number(value, lo.into(), hi.into())?;
    if n.fract() != 0.0 {
        return Err("expected a whole number".into());
    }
    Ok(n as u32)
}
fn eval(expr: &Expr, env: &Environment) -> Result<Value, String> {
    evaluate_expr(expr, env).map_err(|e| format!("{e:?}"))
}

pub(crate) fn build(
    timeline: &mut Timeline,
    label: &str,
    ty: &'static str,
    props: &[Property],
    modifiers: &[Modifier],
    children: &[InlineItem],
    time_ms: f64,
    parent: Option<&str>,
    diagnostics: &mut Vec<Diagnostic>,
) -> Result<(), Vec<Diagnostic>> {
    if !children.is_empty() || !modifiers.is_empty() || timeline.world.get_id(label).is_some() {
        return Err(vec![issue(
            label,
            "Declare an Emitter once as a leaf; schedule changes on its timeline",
        )]);
    }
    let env = timeline.build_eval_env(time_ms as u64);
    let mut e = Emitter {
        schedule: Schedule::default(),
        origin: None,
        // Plan mounts prefix private names with a process-local mount id.
        // Derive the default seed from the authored name across rebuilds.
        seed: hash(if label.starts_with("@animatix:plan:") {
            label.rsplit(':').next().unwrap_or(label)
        } else {
            label
        }),
        life: 2.0,
        speed: 75.0,
        radius: 4.0,
        spread: 24.0,
        heading: -90.0,
        jitter: 0.0,
        style: Style::Bubble,
        template: None,
        shrink: true,
        clock_scale: timeline.plan_clock_rate,
        motion: None,
        scale: None,
        angle: [0.; 2],
        spin: [0.; 2],
        acceleration: None,
        drag: 0.0,
        align_to_velocity: false,
        spread_box: [0.0, 0.0],
        prewarm: false,
        field: None,
        field_mode: FieldMode::Velocity,
        field_strength: 1.0,
    };
    if props.iter().any(|p| p.name == "particle_shape")
        && props
            .iter()
            .any(|p| matches!(p.name.as_str(), "particle_style" | "particle_size"))
    {
        return Err(vec![issue(
            label,
            "A particle_shape uses its component colors and dimensions; choose particle_scale for size variations and omit particle_style and particle_size",
        )]);
    }
    let animation = props.iter().find(|p| p.name == "particle_animation");
    if animation.is_some() && !props.iter().any(|p| p.name == "particle_shape") {
        return Err(vec![issue(label, "particle_animation requires particle_shape")]);
    }
    let mut visual = Vec::new();
    for p in props {
        let parse = || eval(&p.value, &env);
        let mut apply = || -> Result<(), String> {
            match p.name.as_str() {
                "origin" => {
                    if let Some((name, point)) =
                        crate::timeline::lookup::actor_point_reference(&p.value, &env)
                    {
                        e.origin = Some((
                            timeline
                                .world
                                .resolve_path(&name.split('.').collect::<Vec<_>>())
                                .and_then(|path| timeline.world.get_id(&path))
                                .ok_or_else(|| {
                                    format!("declare origin actor {name} before {label}")
                                })?,
                            point,
                        ));
                    } else if let Ok(Value::ActorRef(a)) = parse() {
                        let origin_id = timeline
                            .world
                            .get_id(a.label())
                            .or_else(|| {
                                timeline
                                    .world
                                    .resolve_path(&a.label().split('.').collect::<Vec<_>>())
                                    .and_then(|path| timeline.world.get_id(&path))
                            })
                            .ok_or("unknown emitter origin")?;
                        let point = if timeline.world.spatial_role(origin_id)
                            == animatix_core::spatial::SpatialRole::Anchor
                        {
                            ActorPoint::Bounds(crate::timeline::SceneAnchor::Center)
                        } else {
                            ActorPoint::Origin
                        };
                        e.origin = Some((origin_id, point));
                    } else if let Ok(Value::Vec2(_)) = parse() {
                        visual.push(Property::new("at", p.value.clone()));
                    } else {
                        return Err("origin expects a point, a declared actor, or (x,y)".into());
                    }
                },
                "seed" => e.seed = integer(parse()?, 0, u32::MAX)?.into(),
                "rate" => e.schedule.rate(
                    time_ms / 1000.,
                    time_ms / 1000.,
                    number(parse()?, 0., 10000.)? / e.clock_scale,
                ),
                "lifetime" => e.life = seconds(parse()?, 0.001, 600.)?,
                "speed" => e.speed = number(parse()?, 0., 1e6)?,
                "spread" => e.spread = number(parse()?, 0., 360.)?,
                "heading" => e.heading = number(parse()?, -360., 360.)?,
                "particle_size" => e.radius = number(parse()?, 0.01, 10000.)?,
                "jitter" => e.jitter = number(parse()?, 0., 60.)?,
                "particle_shape" => {
                    e.template = Some(super::template::compile(
                        &p.value,
                        animation.map(|p| &p.value),
                        timeline,
                        &env,
                    )?);
                },
                "particle_animation" => {}, // compiled with the shape regardless of declaration order
                "particle_exit" => {
                    match parse_enum_str("particle_exit", &p.value, &env, &parse)?.as_str() {
                        "none" => e.shrink = false,
                        "shrink" => e.shrink = true,
                        _ => return Err("particle_exit expects shrink or none".into()),
                    }
                },
                "particle_angle" => e.angle = range(parse()?, f64::NEG_INFINITY)?,
                "particle_spin" => e.spin = range(parse()?, f64::NEG_INFINITY)?,
                "acceleration" => match parse()? {
                    Value::Vec2([ax, ay]) if ax.is_finite() && ay.is_finite() => {
                        e.acceleration = Some([ax, ay]);
                    },
                    _ => return Err("acceleration expects a finite (ax, ay) vector".into()),
                },
                "drag" => e.drag = number(parse()?, 0.0, 100.0)?,
                "align_to_velocity" => match parse()? {
                    Value::Bool(b) => e.align_to_velocity = b,
                    _ => return Err("align_to_velocity expects a boolean".into()),
                },
                "spread_box" => match parse()? {
                    Value::Vec2([w, h])
                        if w.is_finite() && h.is_finite() && w >= 0.0 && h >= 0.0 =>
                    {
                        e.spread_box = [w, h];
                    },
                    _ => {
                        return Err(
                            "spread_box expects a non-negative finite (width, height) pair".into(),
                        );
                    },
                },
                "prewarm" => match parse()? {
                    Value::Bool(b) => e.prewarm = b,
                    _ => return Err("prewarm expects a boolean".into()),
                },
                "field" => match parse()? {
                    Value::ActorRef(a) => {
                        let field_id = timeline
                            .world
                            .get_id(a.label())
                            .or_else(|| {
                                timeline
                                    .world
                                    .resolve_path(&a.label().split('.').collect::<Vec<_>>())
                                    .and_then(|path| timeline.world.get_id(&path))
                            })
                            .ok_or_else(|| {
                                format!("declare VectorField {} before {label}", a.label())
                            })?;
                        let is_vf = timeline.world.procedural_plot(field_id).is_some_and(|p| {
                            p.plot_type == crate::timeline::plot::ProceduralPlotKind::VectorField
                        });
                        if !is_vf {
                            return Err(format!(
                                "Emitter.field expects a declared VectorField actor with a func (got {})",
                                timeline.world.actor_type(field_id)
                            ));
                        }
                        e.field = Some(field_id);
                    },
                    _ => return Err("field expects a declared VectorField actor".into()),
                },
                "field_mode" => {
                    e.field_mode =
                        match parse_enum_str("field_mode", &p.value, &env, &parse)?.as_str() {
                            "velocity" => FieldMode::Velocity,
                            "force" => FieldMode::Force,
                            _ => return Err("field_mode expects velocity or force".into()),
                        };
                },
                "field_strength" => e.field_strength = number(parse()?, -1e6, 1e6)?,
                "particle_scale" => e.scale = Some(range(parse()?, 0.)?),
                "motion" => {
                    e.motion =
                        Some(match parse_enum_str("motion", &p.value, &env, &parse)?.as_str() {
                            "linear" => Motion::Linear,
                            "drift" => Motion::Drift,
                            "ballistic" => Motion::Ballistic,
                            _ => return Err("motion expects linear, drift or ballistic".into()),
                        });
                },
                "particle_style" => {
                    e.style =
                        match parse_enum_str("particle_style", &p.value, &env, &parse)?.as_str() {
                            "bubble" => Style::Bubble,
                            "dust" => Style::Dust,
                            "spark" => Style::Spark,
                            _ => return Err("expected bubble, dust, or spark".into()),
                        };
                },
                _ => visual.push(p.clone()),
            }
            Ok(())
        };
        apply().map_err(|m| vec![issue(&format!("{label}.{}", p.name), m)])?;
    }
    timeline.process_media_actor_decl(ty, label, &visual, &[], time_ms, parent, diagnostics);
    let id = timeline
        .world
        .get_id(label)
        .ok_or_else(|| vec![issue(label, "could not create emitter")])?;
    std::sync::Arc::make_mut(&mut timeline.world).emitters.insert(id, e);
    Ok(())
}

pub(crate) fn set_rate(
    timeline: &mut Timeline,
    id: EntityId,
    property: &str,
    value: &Expr,
    env: &Environment,
    start: u64,
    end: u64,
    easing: crate::easing::Easing,
    diagnostics: &mut Vec<Diagnostic>,
) -> bool {
    if !matches!(
        property,
        "rate"
            | "particle_animation"
            | "particle_exit"
            | "particle_shape"
            | "motion"
            | "particle_angle"
            | "particle_spin"
            | "particle_scale"
            | "origin"
            | "seed"
            | "lifetime"
            | "speed"
            | "spread"
            | "heading"
            | "particle_size"
            | "particle_style"
            | "jitter"
            | "acceleration"
            | "drag"
            | "align_to_velocity"
            | "spread_box"
            | "prewarm"
            | "field"
            | "field_mode"
            | "field_strength"
    ) {
        return false;
    }
    let result = if property != "rate" {
        Err(format!("Emitter.{property} is set on the declaration"))
    } else if start != end && easing != crate::easing::Easing::Linear {
        Err("Emitter rate ramps support linear easing".into())
    } else {
        eval(value, env).and_then(|v| number(v, 0., 10000.)).and_then(|r| {
            let e = std::sync::Arc::make_mut(&mut timeline.world)
                .emitters
                .get_mut(id)
                .ok_or("missing emitter")?;
            e.schedule.rate(start as f64 / 1000., end as f64 / 1000., r / e.clock_scale);
            Ok(())
        })
    };
    if let Err(msg) = result {
        diagnostics.push(issue(property, msg))
    }
    true
}

pub(crate) fn emit(
    action: &BuiltinInvocation,
    ms: f64,
    timeline: &mut Timeline,
    diagnostics: &mut Vec<Diagnostic>,
) {
    let env = timeline.build_eval_env(ms as u64);
    let arg = |name: &str| {
        action
            .modifiers
            .iter()
            .find(|m| m.name.as_deref() == Some(name))
            .map(|m| eval(&m.value, &env))
            .transpose()
    };
    let train = (|| -> Result<Train, String> {
        let count = integer(arg("count")?.ok_or("expected count")?, 1, 10000)?;
        let groups = integer(arg("groups")?.unwrap_or(Value::Num(1.)), 1, 1_000_000)?;
        let period = seconds(arg("period")?.unwrap_or(Value::Num(1.)), 0.001, 1e9)?;
        let jitter = seconds(arg("jitter")?.unwrap_or(Value::Num(0.)), 0., period / 2.)?;
        let name = match arg("track")? {
            Some(Value::Str(s)) => s,
            None => format!("{}@{}", action.verb, ms),
            _ => return Err("track expects a name".into()),
        };
        Ok(Train {
            start: ms / 1000.,
            period,
            groups,
            count,
            jitter,
            track: hash(&name),
        })
    })();
    match train {
        Err(m) => diagnostics.push(issue(&action.verb, m)),
        Ok(train) => {
            for label in &action.targets {
                let result = timeline
                    .world
                    .get_id(label)
                    .and_then(|id| {
                        std::sync::Arc::make_mut(&mut timeline.world).emitters.get_mut(id)
                    })
                    .ok_or("particle actions require an Emitter target")
                    .and_then(|e| e.schedule.train(train));
                if let Err(m) = result {
                    diagnostics.push(issue(label, m))
                }
            }
        },
    }
}

fn parse_enum_str(
    prop: &str,
    expr: &Expr,
    env: &Environment,
    parse: &impl Fn() -> Result<Value, String>,
) -> Result<String, String> {
    if let Some(s) = crate::timeline::lookup::extract_enum_ident_or_str(prop, expr, env) {
        return Ok(s);
    }
    match parse()? {
        Value::Str(s) => Ok(s),
        _ => Err(format!("{prop} expects an enum literal")),
    }
}
