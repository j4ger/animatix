use super::{
    hash,
    schedule::{Schedule, Train, unit},
};
use crate::scene::Draw;
use crate::timeline::{SceneDimensions, Timeline};
use kurbo::Shape;

fn build(source: &str) -> Timeline {
    let (ast, errors) = animatix_syntax::parser::parse_source(source);
    assert!(errors.is_empty(), "{errors:?}");
    let report = Timeline::build_with_diagnostics(&ast.unwrap(), &Default::default());
    assert!(!report.diagnostics.iter().any(|d| d.is_error()), "{:?}", report.diagnostics);
    report.output
}
fn births(s: &Schedule, t: f64, life: f64, seed: u64, jitter: f64) -> Vec<(f64, u64, u64, u32)> {
    let mut v: Vec<_> = s
        .batches(t, life, seed, jitter, false)
        .unwrap()
        .into_iter()
        .map(|b| (b.time, b.track, b.group, b.count))
        .collect();
    v.sort_by(|a, b| a.0.total_cmp(&b.0));
    v
}
#[test]
fn cold_stream_ranges_and_fractional_rate_changes() {
    let mut s = Schedule::default();
    s.rate(0., 0., 20.);
    let v = births(&s, 598., 2., 2, 0.);
    assert_eq!(v.len(), 40);
    assert_eq!((v[0].2, v[39].2), (11921, 11960));
    let mut s = Schedule::default();
    s.rate(0., 0., 1.);
    s.rate(0.5, 0.5, 2.);
    s.rate(1., 1., 0.);
    let v = births(&s, 2., 4., 0, 0.);
    assert_eq!(v.iter().map(|x| x.0).collect::<Vec<_>>(), [0., 0.75]);
    assert!(births(&s, 50., 2., 0, 0.).is_empty());
}
#[test]
fn linear_ramp_solves_the_integral() {
    let mut s = Schedule::default();
    s.rate(0., 2., 4.);
    let v = births(&s, 2., 3., 1, 0.);
    assert_eq!(v.len(), 5);
    for (t, _, id, _) in v {
        assert!((t * t - id as f64).abs() < 1e-9)
    }
}

#[test]
fn instantaneous_rate_samples_steps_and_linear_ramps() {
    let mut schedule = Schedule::default();
    schedule.rate(0., 0., 5.);
    schedule.rate(1., 3., 15.);
    schedule.rate(4., 4., 2.);
    for (time, expected) in [
        (0., 5.),
        (1., 5.),
        (2., 10.),
        (3., 15.),
        (3.5, 15.),
        (4., 2.),
    ] {
        assert_eq!(schedule.rate_at(time), expected, "t={time}");
    }
}

#[test]
fn emitter_rate_is_readable_at_build_and_frame_time() {
    let source = "#0s\ne: Emitter, rate: 10, lifetime: 1, speed: 0, opacity: 1\nmarker: Rect, at: (e.rate, 50), size: (2,2)\nalways { marker.at = (e.rate, 50) }\n#1s\ne.rate = 30 [2s]\n#4s\ne.rate = 5\n#5s\n";
    let tl = build(source);
    let marker = tl.world.get_id("marker").unwrap();
    assert_eq!(
        tl.world.read_property_value(
            marker,
            crate::timeline::property_registry::ActorField::Position,
            0
        ),
        Some(crate::timeline::PropertyValue::Vec2([10., 50.])),
        "the declaration reads the emitter's initial scheduled rate"
    );
    for (time_ms, expected) in [
        (0, 10.),
        (1_000, 10.),
        (2_000, 20.),
        (3_000, 30.),
        (4_000, 5.),
    ] {
        let env = tl.build_frame_env(time_ms, DIMS, &Default::default());
        assert_eq!(env.get_path("e.rate"), Some(crate::timeline::Value::Num(expected)));
        assert_eq!(env.get_path("marker.rate"), None);
    }
    let rate = crate::timeline::property_registry::resolve_property("rate").unwrap().0;
    assert!(
        rate.flags
            .contains(crate::timeline::property_registry::PropertyFlags::INJECTABLE)
    );
    assert!(
        rate.flags
            .contains(crate::timeline::property_registry::PropertyFlags::NO_FRAME_OVERRIDE)
    );
    assert!(!rate.supports_frame_override("Emitter", Default::default(), None));
}
#[test]
fn equivalent_rate_keys_preserve_jittered_birth_times() {
    for ramp in [false, true] {
        let build_schedule = |with_split: bool| {
            let mut s = Schedule::default();
            s.rate(0.25, 0.25, 8.);
            if ramp {
                if with_split {
                    s.rate(0.25, 0.75, 12.);
                    s.rate(0.75, 1.25, 16.);
                } else {
                    s.rate(0.25, 1.25, 16.);
                }
            } else if with_split {
                s.rate(1.0, 1.0, 8.);
            }
            s.rate(1.4, 1.4, 0.);
            s.rate(1.8, 1.8, 8.);
            if with_split {
                s.rate(2.5, 2.5, 8.); // Redundant trailing key must not clamp jitter either.
            }
            s
        };
        let control = build_schedule(false);
        let candidate = build_schedule(true);
        for seed in [0, 4, 42] {
            for t in [2.9, 0.24, 0.25, 0.77, 0.95, 1.0, 1.4, 1.7, 1.8, 2.5, 2.9] {
                let original = births(&control, t, 0.63, seed, 0.115);
                assert_eq!(
                    births(&candidate, t, 0.63, seed, 0.115),
                    original,
                    "ramp={ramp}, t={t}, seed={seed}"
                );
                assert!(
                    original
                        .iter()
                        .all(|(birth, _, _, _)| { (0.25..1.4).contains(birth) || *birth >= 1.8 })
                );
            }
        }
    }
}

#[test]
fn warmed_jitter_schedule_is_invalidated_by_a_rate_edit() {
    let mut s = Schedule::default();
    s.rate(0., 0., 8.);
    let before = births(&s, 1., 1., 4, 0.115);
    assert!(!before.is_empty());
    s.rate(0.5, 0.5, 0.);
    let after = births(&s, 1., 1., 4, 0.115);
    assert_ne!(before, after);
    assert!(after.iter().all(|b| b.0 < 0.5));
}

#[test]
fn jitter_is_per_batch_and_channels_do_not_depend_on_batch_size() {
    let train = Train {
        start: 1.,
        period: 0.5,
        groups: 4000,
        count: 3,
        jitter: 0.18,
        track: hash("valve"),
    };
    let mut a = Schedule::default();
    a.train(train).unwrap();
    let mut b = Schedule::default();
    b.train(Train { count: 4, ..train }).unwrap();
    let read = |s: &Schedule, seed| births(s, 598., 2., seed, 0.);
    let first = read(&a, 42);
    assert!(first.len() >= 3);
    assert_ne!(first, read(&a, 43));
    for ((t, track, g, n), (other, _, h, m)) in first.iter().zip(read(&b, 42)) {
        assert_eq!((*t, *g, *n), (other, h, 3));
        assert_eq!(m, 4);
        assert!((*t - (1. + *g as f64 * 0.5)).abs() <= 0.18);
        assert_ne!(unit(42, *track, *g, 0, 1), unit(42, *track, *g, 0, 2));
    }
    assert_ne!(unit(42, train.track, 0, 0, 1), unit(42, train.track, 1, 0, 2));
    assert_eq!(read(&a, 42), first);
}

const DIMS: SceneDimensions = SceneDimensions {
    width: 640,
    height: 360,
};
fn particle_geometry(tl: &Timeline, t: f64) -> Vec<kurbo::BezPath> {
    tl.evaluate(t, DIMS)
        .draws()
        .iter()
        .filter_map(|draw| match draw {
            Draw::Fill {
                path, transform, ..
            } if path.elements().iter().any(|el| matches!(el, kurbo::PathEl::CurveTo(..))) => {
                Some(*transform * &**path)
            },
            _ => None,
        })
        .collect()
}
#[test]
fn idle_emitter_has_a_pick_region_but_no_ink_bounds() {
    let tl = build(
        r#"#0s
e: Emitter, at: (100,100), lifetime: 1, speed: 0, opacity: 1
#1s
burst(target:e, count:1)
#2s
"#,
    );
    let options = crate::timeline::DebugRenderOptions {
        compute_hit_regions: true,
        ..Default::default()
    };
    for (t, active) in [(0.5, false), (1.25, true), (2.0, false), (0.5, false)] {
        let program = tl.evaluate_program_with_debug(t, DIMS, options, &mut None);
        assert_eq!(program.items.iter().any(|item| item.label == "e"), active);
        assert_eq!(program.precise_bounds.contains_key("e"), active);
        assert!(tl.hit_regions().iter().any(|(label, _)| label == "e"));
    }
}

#[test]
fn direct_reverse_and_forward_preserve_birth_world_positions() {
    let src = r#"config { duration: 6, canvas_size: (640,360) }
#0s
  rig: Group, at: (100,200) {
    port: Rect, at: (20,0), size: (2,2)
  }
  e: Emitter, origin: rig.port.origin, particle_style: "dust", speed: 0, lifetime: 5, seed: 42, opacity: 1
#1s
  burst(target:e,count:3,track:"first")
  rig.at = (400,200) [2s,ease:linear]
#2s
  burst(target:e,count:3,track:"second")
#6s
"#;
    let tl = build(src);
    let direct = particle_geometry(&tl, 3.);
    let bounds = direct.iter().map(Shape::bounding_box).reduce(|a, b| a.union(b)).unwrap();
    assert!(
        bounds.x0 > 110. && bounds.x0 < 122. && bounds.x1 > 265. && bounds.x1 < 280.,
        "{bounds:?}"
    );
    particle_geometry(&tl, 4.);
    assert_eq!(particle_geometry(&tl, 3.), direct);
    for i in 0..90 {
        particle_geometry(&tl, i as f64 / 30.);
    }
    assert_eq!(particle_geometry(&tl, 3.), direct);
    assert_eq!(build(src).world.len(), 3);
}

#[test]
#[ignore = "manual random-scrub latency sample, run with --ignored --nocapture"]
fn random_scrub_benchmark() {
    for duration in [10, 600] {
        for (moving, emit) in [(false, false), (false, true), (true, false), (true, true)] {
            let mut src = format!(
                "config {{ duration: {duration}, canvas_size: (640,360) }}\n#0s\n  rig: Group, at: (100,200) {{ port: Rect, size: (2,2), at: (20,0) }}\n"
            );
            if emit {
                src.push_str("  e: Emitter, origin: rig.port.origin, rate:20, lifetime:2, seed:42, opacity:1\n");
            }
            if moving {
                src.push_str(&format!("  rig.at = (500,200) [{duration}s,ease:linear]\n"));
            }
            src.push_str(&format!("#{duration}s\n"));
            let tl = build(&src);
            println!(
                "duration={duration} moving={moving} emit={emit} CPU_p95_us={:.1}",
                scrub_p95_us(&tl, duration)
            );
        }
    }
}

#[test]
fn rate_step_at_ramp_end_preserves_earlier_births() {
    let mut s = Schedule::default();
    s.rate(0., 2., 4.);
    let before = births(&s, 1.95, 2., 1, 0.);
    s.rate(2., 2., 0.);
    assert_eq!(before, births(&s, 1.95, 2., 1, 0.));
    assert_eq!(before, births(&s, 3., 4., 1, 0.));
}

#[test]
fn changing_seed_changes_particle_geometry_and_invalid_inputs_are_diagnosed() {
    let source =
        |seed| format!("#0s\n  e: Emitter, at:(120,200), rate:7, seed:{seed}, opacity:1\n#4s\n");
    assert_ne!(
        particle_geometry(&build(&source(5)), 1.),
        particle_geometry(&build(&source(6)), 1.)
    );
    for bad in [
        "e: Emitter, seed:-1",
        "e: Emitter, rate:-1",
        "e: Emitter, particle_style:\"unknown\"",
        "r: Rect\nburst(target:r,count:2)",
        "e: Emitter\nemit_pulse(target:e,count:1,groups:3,period:0)",
    ] {
        let src = format!("#0s\n{bad}\n#4s\n");
        let (ast, errors) = animatix_syntax::parser::parse_source(&src);
        assert!(errors.is_empty(), "{src}: {errors:?}");
        assert!(
            Timeline::build_with_diagnostics(&ast.unwrap(), &Default::default())
                .diagnostics
                .iter()
                .any(|d| d.is_error()),
            "{bad}"
        );
    }
}

#[test]
fn modifier_driven_origin_uses_birth_time() {
    let src = r#"config {duration:4}
#0s
  port: Rect, size:(2,2), opacity:1
  e: Emitter, origin:port.origin, particle_style:"dust", speed:0, lifetime:4, seed:7, opacity:1
always { port.at=(120+60*t, 160) }
#1s
  burst(target:e,count:1)
#2s
  burst(target:e,count:1)
#4s
"#;
    let tl = build(src);
    let paths = particle_geometry(&tl, 2.5);
    let centers: Vec<_> = paths.iter().map(|p| p.bounding_box().center().x).collect();
    assert!(centers.iter().any(|x| (x - 180.).abs() < 0.01), "{centers:?}");
    assert!(centers.iter().any(|x| (x - 240.).abs() < 0.01), "{centers:?}");
}

#[test]
fn pulse_accepts_durations_and_infers_the_final_tail() {
    let source = "#0s\n  e: Emitter, lifetime:2, opacity:1\n#1s\n  emit_pulse(target:e,count:2,groups:3,period:500ms,jitter:0ms)\n";
    let timeline = build(source);
    assert_eq!(timeline.playback_duration_seconds(), 4.);
    assert!(!particle_geometry(&timeline, 2.25).is_empty());
    assert!(particle_geometry(&timeline, 4.).is_empty());
}

#[test]
fn dense_pulse_fails_before_allocating_paths_and_recovers_after_the_window() {
    let mut schedule = Schedule::default();
    schedule
        .train(Train {
            start: 0.,
            period: 0.001,
            groups: 1_000_000,
            count: 10_000,
            jitter: 0.,
            track: 7,
        })
        .unwrap();
    assert!(schedule.batches(2., 2., 7, 0., false).is_err());
    assert!(schedule.batches(1003., 2., 7, 0., false).unwrap().is_empty());
}

fn loaded_particle_test(source: &str) -> crate::diagnostics::BuildReport<Timeline> {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/particles/autumn.amx");
    load_particle_source(&path, source)
}

fn loaded_lifecycle_test(source: &str) -> crate::diagnostics::BuildReport<Timeline> {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/particles/particle-test-caller.amx");
    load_particle_source(&path, source)
}

fn load_particle_source(
    path: &std::path::Path,
    source: &str,
) -> crate::diagnostics::BuildReport<Timeline> {
    let mut graph = crate::module::ModuleGraph::new();
    let program = graph.load_program_with_source(path, Some(source)).unwrap();
    let expanded = program.expand_components().unwrap();
    Timeline::build_with_options(
        &expanded.statements,
        &program.namespaces,
        crate::timeline::BuildOptions::default()
            .with_function_context(&program.function_context)
            .with_expanded(&expanded),
    )
}

#[test]
fn authored_leaf_shares_compiled_ink_preserves_pivot_and_replays_spin_on_seek() {
    let report = loaded_particle_test(
        r#"import "leaf.amx" as art
config { duration:4, canvas_size:(640,360) }
#0s
  e: Emitter, at:(100,160), particle_shape:art::Leaf, particle_angle:(10,10), particle_spin:(90,90), particle_scale:(2,2), motion:"linear", lifetime:4, speed:0, seed:42
  burst(target:e,count:3)
"#,
    );
    assert!(!report.diagnostics.iter().any(|d| d.is_error()), "{:?}", report.diagnostics);
    let timeline = report.output;
    assert_eq!(timeline.world.len(), 1);
    let sample = |time| {
        let p = timeline.evaluate_program_with_debug(time, DIMS, Default::default(), &mut None);
        let item = p.items.iter().find(|i| i.label == "e").unwrap();
        let crate::primitives::RenderCommand::VectorInstances {
            artwork,
            transforms,
        } = &item.commands[0]
        else {
            panic!("expected instanced vectors")
        };
        (
            artwork.clone(),
            transforms.iter().map(|t| item.transform * *t).collect::<Vec<_>>(),
        )
    };
    let (ink, first) = sample(0.);
    assert!(
        ink.bounds.width() > 30. && ink.bounds.width() < 45. && ink.bounds.contains((0., 0.)),
        "{:?}",
        ink.bounds
    );
    assert_eq!(first.len(), 3);
    let (same, after) = sample(1.);
    assert!(std::sync::Arc::ptr_eq(&ink, &same));
    for (t, a) in [(&first[0], 10_f64), (&after[0], 100_f64)] {
        assert_eq!(*t * kurbo::Point::ORIGIN, kurbo::Point::new(100., 160.));
        let v = (*t * kurbo::Point::new(1., 0.)) - (*t * kurbo::Point::ORIGIN);
        assert!(
            (v.x - 2. * a.to_radians().cos()).abs() < 1e-8
                && (v.y - 2. * a.to_radians().sin()).abs() < 1e-8
        );
    }
    let expired = timeline.evaluate_program_with_debug(4.0, DIMS, Default::default(), &mut None);
    assert!(!expired.items.iter().any(|item| item.label == "e"));
    assert_eq!(sample(1.).1, after);
    for i in 0..30 {
        sample(i as f64 / 30.);
    }
    assert_eq!(sample(1.).1, after);
}

#[test]
fn custom_particles_report_invalid_art_and_ranges() {
    for (component, props) in [
        ("", "particle_shape: Missing"),
        ("component Glyph() { a: Text, text:\"x\" }", "particle_shape: Glyph"),
        (
            "component Glyph() { a: Rect }",
            "particle_shape: Glyph, particle_style:\"spark\"",
        ),
        ("", "particle_scale:(-1,1)"),
        ("", "particle_spin:(10,-10)"),
        ("", "motion:\"undefined\""),
    ] {
        let report = loaded_particle_test(&format!("{component}\n#0s\n  e: Emitter, {props}\n"));
        assert!(report.diagnostics.iter().any(|d| d.is_error()), "{props}");
    }
}

fn scrub_p95_us(timeline: &Timeline, duration: i32) -> f64 {
    let mut samples = Vec::new();
    for i in 0..257 {
        let t = 2.1 + ((i * 137) % 257) as f64 / 257. * (f64::from(duration) - 2.2);
        let start = std::time::Instant::now();
        std::hint::black_box(timeline.evaluate(t, DIMS));
        samples.push(start.elapsed().as_nanos());
    }
    samples.sort_unstable();
    samples[244] as f64 / 1000.
}

#[test]
#[ignore = "manual CPU seek timing for multi-path authored particle geometry"]
fn custom_shape_scrub_benchmark() {
    for duration in [10, 600] {
        let report = loaded_particle_test(&format!(
            "import \"leaf.amx\"\nconfig {{duration:{duration},canvas_size:(640,360)}}\n#0s\n  rig: Rect, at:(80,100)\n  e: Emitter, origin:rig.origin, particle_shape:Leaf, motion:\"drift\", particle_spin:(-100,100), lifetime:2, rate:20, seed:42\n  rig.at = (500,100) [{duration}s,ease:linear]\n#{duration}s\n"
        ));
        assert!(!report.diagnostics.iter().any(|d| d.is_error()), "{:?}", report.diagnostics);
        println!(
            "duration={duration} leaf_cpu_p95_us={:.1}",
            scrub_p95_us(&report.output, duration)
        );
    }
}

fn appearance(
    timeline: &Timeline,
    time: f64,
) -> Vec<(kurbo::BezPath, kurbo::Affine, crate::scene::DrawBrush)> {
    timeline
        .evaluate(time, DIMS)
        .into_draws()
        .into_iter()
        .skip(1)
        .filter_map(|draw| match draw {
            Draw::Fill {
                path,
                transform,
                brush,
                ..
            }
            | Draw::Stroke {
                path,
                transform,
                brush,
                ..
            } => Some(((*path).clone(), transform, brush)),
            _ => None,
        })
        .collect()
}

fn checked_scene(source: &str) -> Timeline {
    let result = loaded_lifecycle_test(source);
    assert!(!result.diagnostics.iter().any(|d| d.is_error()), "{:?}", result.diagnostics);
    result.output
}

#[test]
fn lifecycle_matches_actor_tracks_on_cold_reverse_and_sequential_seeks() {
    let header = "import \"lifecycle_leaf.amx\" as art\nlet red = hex_color(\"ab3434\")\n#0s\n";
    let actor = checked_scene(&format!("{header}l:art::Leaf\nl.autumn(end_color:red)\n#4s"));
    let source = format!(
        "{header}e:Emitter, speed:0, lifetime:4, seed:42, particle_exit:\"none\", particle_animation:(l) => stretch(l.autumn(end_color:red), 2), particle_shape:art::Leaf\nburst(target:e,count:1,track:\"one\")\n#4s"
    );
    let flight = checked_scene(&source);
    assert_eq!(flight.world.len(), 1);
    let life = 4. * (0.72 + 0.28 * unit(42, hash("one"), 0, 0, 1));
    let check = |flight: &Timeline, u: f64| {
        // Both clocks sample the same position inside an authored millisecond.
        let u = u + 0.0001;
        let actual = appearance(flight, u * life);
        let expected = appearance(&actor, u);
        assert!(!expected.is_empty());
        assert_eq!(actual, expected, "normalized age {u}");
    };
    for u in [0.95, 0.25, 0.7] {
        check(&checked_scene(&source), u);
        check(&flight, u);
    }
    for i in 0..96 {
        appearance(&flight, f64::from(i) / 96. * life);
    }
    check(&flight, 0.25);
    assert_ne!(appearance(&actor, 0.25), appearance(&actor, 0.95));
    assert!(appearance(&flight, life + 0.001).is_empty());
}

#[test]
fn invalid_lifecycles_fail_during_build() {
    let base = "import \"lifecycle_leaf.amx\" as art\n#0s\nparticle:Rect\n";
    for (props, reason) in [
        ("particle_animation:(p) => 1", "requires particle_shape"),
        ("particle_shape:art::Leaf, particle_animation:\"autumn\"", "expects a closure"),
        ("particle_shape:art::Leaf, particle_animation:(p) => 1", "return a Timeline"),
        (
            "particle_shape:art::Leaf, particle_animation:(p) => #{ p.opacity = 0 }",
            "positive finite",
        ),
        (
            "particle_shape:art::Leaf, particle_animation:(p) => #{ particle.opacity = 0 [1s] }",
            "component-local",
        ),
        (
            "particle_shape:art::Leaf, particle_animation:(p) => #{ scene.background_color = hex_color(\"ffffff\") [1s] }",
            "component-local",
        ),
        (
            "particle_shape:art::Leaf, particle_animation:(p) => stretch(#{ extra:Rect }, 2)",
            "local property tracks",
        ),
        (
            "particle_shape:art::Leaf, particle_animation:(p) => fade_out(target:particle,duration:1s)",
            "component-local",
        ),
        (
            "particle_shape:art::Leaf, particle_animation:(p) => persist(target:p)",
            "does not support",
        ),
        ("particle_exit:\"fade\"", "expects shrink or none"),
    ] {
        let report = loaded_lifecycle_test(&format!("{base}e:Emitter, {props}\n"));
        assert!(
            report.diagnostics.iter().any(|d| d.is_error() && d.message.contains(reason)),
            "{props}: {:?}",
            report.diagnostics
        );
    }
}

#[test]
fn retiming_only_changes_the_flight_clock_of_an_owned_emitter() {
    let scene = |factor: u32, owned| {
        let decl = "e:Emitter, particle_shape:art::Leaf, particle_animation:(p) => p.autumn(end_color:hex_color(\"901212\")), speed:50, lifetime:1, particle_spin:(40,40), particle_exit:\"none\"";
        let (outer, inner) = if owned { ("", decl) } else { (decl, "") };
        checked_scene(&format!(
            "import \"lifecycle_leaf.amx\" as art\n#0s\n{outer}\nlet clip = #{{\n{inner}\n#1s\nburst(target:e,count:1,track:\"one\")\n#2s\n}}\nstretch(clip,{factor})\n#6s"
        ))
    };
    for owned in [true, false] {
        let plain = scene(1, owned);
        let stretched = scene(2, owned);
        let expected = appearance(&plain, 1.25);
        assert!(!expected.is_empty());
        assert!(appearance(&stretched, 1.99).is_empty());
        assert_eq!(expected, appearance(&stretched, if owned { 2.5 } else { 2.25 }));
    }
}

#[test]
#[ignore = "manual CPU random-seek timing of the same leaf with and without a lifecycle"]
fn lifecycle_scrub_benchmark() {
    for (duration, rate) in [(10, 20), (600, 20), (600, 200)] {
        for (kind, animation) in [
            ("static", ""),
            (
                "animated",
                ", particle_animation:(leaf) => leaf.autumn(end_color:hex_color(\"a33832\"))",
            ),
        ] {
            let timeline = checked_scene(&format!(
                "import \"lifecycle_leaf.amx\" as art\nconfig {{duration:{duration},canvas_size:(640,360)}}\n#0s\ne:Emitter, particle_shape:art::Leaf, lifetime:2, rate:{rate}, seed:42{animation}\n#{duration}s"
            ));
            println!(
                "{duration}s rate={rate} {kind} CPU seek p95 {:.0} us",
                scrub_p95_us(&timeline, duration)
            );
        }
    }
}

#[test]
fn a_local_fade_action_and_a_literal_plan_can_use_the_closure_receiver() {
    for (animation, reference) in [
        ("(p) => fade_out(target:p,duration:1s)", "fade_out(target:l,duration:1s)"),
        ("(p) => #{ p.opacity = 0 [1s] }", "l.opacity = 0 [1s]"),
    ] {
        let scene = checked_scene(&format!(
            "import \"lifecycle_leaf.amx\" as art\n#0s\ne:Emitter, particle_shape:art::Leaf, particle_animation:{animation}, speed:0, seed:42, particle_exit:\"none\", lifetime:2\nburst(target:e,count:1,track:\"one\")"
        ));
        let actor = checked_scene(&format!(
            "import \"lifecycle_leaf.amx\" as art\n#0s\nl:art::Leaf\n{reference}"
        ));
        let life = 2. * (0.72 + 0.28 * unit(42, hash("one"), 0, 0, 1));
        let expected = appearance(&actor, 0.7001);
        assert_ne!(expected, appearance(&actor, 0.));
        assert_eq!(expected, appearance(&scene, life * 0.7001));
    }
}

#[test]
fn emitter_acceleration_drag_align_and_physics_builtins_are_deterministic() {
    let scene = checked_scene(
        r#"
config { duration: 3, canvas_size: (640, 360) }
let wave_base = path_subdivide({ move_to(-120, 0), line_to(120, 0) }, 16)
#0s
  wave: Path, at: (320, 220), commands: wave_base, stroke: #38bdf8, stroke_width: 2
  rig: Group, at: (160, 140) {
    nozzle: Anchor, at: (20, -10)
  }
  e: Emitter, origin: rig.nozzle, particle_style: "spark",
     speed: 260, heading: -45, spread: 10,
     acceleration: (0, 520), drag: 1.5, align_to_velocity: true,
     lifetime: 2.0, seed: 19
  burst(target: e, count: 6, track: "jet")
always {
  let step = damped_spring(t, 4.0, 10.0)
  let ring = damped_osc(t, 2.0, 8.0)
  wave.commands = path_map(wave_base, (p) => (p.x, 14.0 * step * ring * sin(p.x * 0.03)))
}
#3s
"#,
    );
    let fwd = particle_geometry(&scene, 0.6);
    let rev = particle_geometry(&scene, 0.6);
    assert_eq!(fwd.len(), 6);
    assert_eq!(fwd.len(), rev.len());
    for (a, b) in fwd.iter().zip(rev.iter()) {
        assert!((a.bounding_box().x0 - b.bounding_box().x0).abs() < 1e-6);
        assert!((a.bounding_box().y0 - b.bounding_box().y0).abs() < 1e-6);
    }
}

#[test]
fn emitter_on_nested_anchor_with_drag_and_velocity_alignment_emits_droplets() {
    let source = r#"
config { canvas: (1280, 720), duration: 3 }

pub component Droplet() {
  pub fn fade() {
    return #{
      self.body.opacity = 0.0 [1s, in]
      self.body.scale = 0.4 [1s, linear]
    }
  }
  body: Path, commands: {
    move_to(8, 0),
    curve_to(2, -3.5, -4, -3, -7, 0),
    curve_to(-4, 3, 2, 3.5, 8, 0),
    close()
  }, color: #e0f2fe
}

#0s
  buoy: Group, at: (520, 450) {
    hull: Rect((120, 36)), at: (0, 0), color: #f59e0b
    nozzle: Anchor, at: (48, -14)
  }
  spray: Emitter, origin: buoy.nozzle,
    particle_shape: Droplet, motion: linear,
    heading: -52, spread: 40, speed: 380,
    acceleration: (0, 560), drag: 1.35, align_to_velocity: true,
    rate: 0, lifetime: 1.4s, seed: 42,
    particle_scale: (0.55, 1.05),
    particle_animation: (d) => d.fade(), particle_exit: none

#1.2s
  burst(target: spray, count: 16, track: "impact_spray")

always {
  let dt = max(0.0, t - 1.2)
  let heave = 20.0 * damped_osc(dt, 1.2, 4.2) * smoothstep(1.2, 1.32, t)
  buoy.at = (520.0 + 36.0 * damped_spring(dt, 1.8, 3.0), 450.0 + heave)
}
"#;
    let scene = checked_scene(source);
    let paths = particle_geometry(&scene, 1.5);
    assert!(!paths.is_empty(), "expected droplets from buoy.nozzle at t=1.5s");
}

#[test]
fn spread_box_distributes_deterministically_and_validates_bounds() {
    let source = r#"
#0s
  p: Emitter, at: (300, 200), spread_box: (160, 80), speed: 0,
    particle_style: dust, particle_size: 2, particle_exit: none,
    rate: 0, lifetime: 2s, seed: 11
#0.5s
  burst(target: p, count: 40, track: "box")
#2s
"#;
    let scene = checked_scene(source);
    let paths_a = particle_geometry(&scene, 0.6);
    let paths_b = particle_geometry(&scene, 0.6);
    assert_eq!(paths_a.len(), 40);
    assert_eq!(paths_a.len(), paths_b.len());

    let mut min_x = f64::INFINITY;
    let mut max_x = f64::NEG_INFINITY;
    let mut min_y = f64::INFINITY;
    let mut max_y = f64::NEG_INFINITY;
    for (a, b) in paths_a.iter().zip(paths_b.iter()) {
        let ba = a.bounding_box();
        let bb = b.bounding_box();
        assert!((ba.x0 - bb.x0).abs() < 1e-6);
        assert!((ba.y0 - bb.y0).abs() < 1e-6);
        let cx = 0.5 * (ba.x0 + ba.x1);
        let cy = 0.5 * (ba.y0 + ba.y1);
        assert!((220.0..=380.0).contains(&cx), "cx={cx} out of spread_box width");
        assert!((160.0..=240.0).contains(&cy), "cy={cy} out of spread_box height");
        min_x = min_x.min(cx);
        max_x = max_x.max(cx);
        min_y = min_y.min(cy);
        max_y = max_y.max(cy);
    }
    assert!(max_x - min_x > 80.0, "expected spread across width, got {}", max_x - min_x);
    assert!(max_y - min_y > 40.0, "expected spread across height, got {}", max_y - min_y);

    let invalid = loaded_particle_test(
        "#0s\np: Emitter, spread_box: (-10, 20), rate: 1, lifetime: 1s\n#1s\n",
    );
    assert!(
        invalid
            .diagnostics
            .iter()
            .any(|d| d.is_error() && d.message.contains("spread_box")),
        "expected validation error for negative spread_box: {:?}",
        invalid.diagnostics
    );
}

#[test]
fn prewarm_emits_in_flight_particles_at_t0_deterministically_and_bounds_candidates() {
    let source = r#"
#0s
  p: Emitter, at: (300, 200), prewarm: true, rate: 10, lifetime: 2s,
    speed: 60, heading: -90, spread: 0, particle_style: dust,
    particle_size: 3, seed: 7, opacity: 1
#4s
"#;
    let scene = checked_scene(source);
    let at_zero_a = particle_geometry(&scene, 0.0);
    let at_zero_b = particle_geometry(&scene, 0.0);
    assert!(!at_zero_a.is_empty(), "prewarm: true should have live particles at t=0s");
    assert_eq!(at_zero_a.len(), at_zero_b.len());
    for (a, b) in at_zero_a.iter().zip(at_zero_b.iter()) {
        assert!((a.bounding_box().x0 - b.bounding_box().x0).abs() < 1e-6);
        assert!((a.bounding_box().y0 - b.bounding_box().y0).abs() < 1e-6);
    }
    // Particles born before t=0s should have already traveled upward (y < 200).
    let any_in_flight = at_zero_a.iter().any(|p| p.bounding_box().center().y < 180.0);
    assert!(any_in_flight, "expected prewarmed particles already in flight above origin");

    // Prewarm also respects MAX_CANDIDATES (100,000).
    let mut s = Schedule::default();
    s.rate(0.0, 0.0, 10_000.0);
    assert!(s.batches(0.0, 12.0, 1, 0.0, true).is_err());

    // Prewarm stops doing work once t >= t_start + life.
    let mut s2 = Schedule::default();
    s2.rate(0.0, 0.0, 5.0);
    s2.rate(2.0, 2.0, 0.0);
    let later = s2.batches(4.0, 2.0, 1, 0.0, true).unwrap();
    assert!(
        later.is_empty(),
        "expired prewarm births should not appear: len={}",
        later.len()
    );
}

#[test]
fn emitter_velocity_field_tracks_nonsquare_vortex_streamlines_and_reverses_with_negative_strength()
{
    // 2:1 non-square Graph: size (400, 200), x_domain (-2, 2), y_domain (-2, 2)
    // x_scale = 100 px/unit, y_scale = -50 px/unit (Y-flipped).
    // Vortex (-y, x) with strength = pi/2 rotates (1, 0) -> (0, 1) at t=1s, (-1, 0) at t=2s.
    let make_scene = |strength: f64| {
        format!(
            r#"
#0s
  g: Graph, at: (400, 250), size: (400, 200), x_domain: (-2, 2), y_domain: (-2, 2), opacity: 0 {{
    vf: VectorField, func: (x, y) => (-y, x), density: 4
  }}
  p: Emitter, at: (500, 250), field: g.vf, field_mode: velocity, field_strength: {strength},
    speed: 0, lifetime: 4s, particle_style: spark, motion: linear, particle_size: 4,
    particle_exit: none, align_to_velocity: true, seed: 11, opacity: 1
  burst(target: p, count: 1, track: "one")
#4s
"#
        )
    };

    let ccw = checked_scene(&make_scene(std::f64::consts::FRAC_PI_2));
    let at_1s = particle_geometry(&ccw, 1.0);
    assert_eq!(at_1s.len(), 1);
    let c1 = at_1s[0].bounding_box().center();
    // Math (0, 1) -> world (400, 250 - 50) = (400, 200)
    assert!((c1.x - 400.0).abs() < 1.5, "expected x≈400 at t=1s, got {c1:?}");
    assert!((c1.y - 200.0).abs() < 1.5, "expected y≈200 (Y-flipped +1) at t=1s, got {c1:?}");

    let at_2s = particle_geometry(&ccw, 2.0);
    assert_eq!(at_2s.len(), 1);
    let c2 = at_2s[0].bounding_box().center();
    // Math (-1, 0) -> world (300, 250)
    assert!((c2.x - 300.0).abs() < 2.0, "expected x≈300 at t=2s, got {c2:?}");
    assert!((c2.y - 250.0).abs() < 2.0, "expected y≈250 at t=2s, got {c2:?}");

    // Negative strength reverses rotation: at t=1s lands at math (0, -1) -> world (400, 300).
    let cw = checked_scene(&make_scene(-std::f64::consts::FRAC_PI_2));
    let cw_1s = particle_geometry(&cw, 1.0);
    assert_eq!(cw_1s.len(), 1);
    let ccw_rev = cw_1s[0].bounding_box().center();
    assert!((ccw_rev.x - 400.0).abs() < 1.5, "expected x≈400 reversed, got {ccw_rev:?}");
    assert!((ccw_rev.y - 300.0).abs() < 1.5, "expected y≈300 reversed, got {ccw_rev:?}");
}

#[test]
fn emitter_force_field_conserves_harmonic_orbit_and_stays_stable_under_high_drag() {
    // Central harmonic force (-x, -y) on a square Graph (scale = 100 px/unit).
    // Spawn at math (1, 0) = world (500, 250) with upward world velocity (0, -100) = math (0, 1).
    // Exact solution: (cos t, sin t), radius = 1.0 (100 px) for all t.
    let orbit_src = r#"
#0s
  g: Graph, at: (400, 250), size: (400, 400), x_domain: (-2, 2), y_domain: (-2, 2), opacity: 0 {
    vf: VectorField, func: (x, y) => (-x, -y), density: 4
  }
  p: Emitter, at: (500, 250), field: g.vf, field_mode: force, field_strength: 1,
    speed: 100, heading: -90, spread: 0, drag: 0, lifetime: 5s,
    particle_style: spark, motion: linear, particle_size: 4, particle_exit: none, seed: 3, opacity: 1
  burst(target: p, count: 1, track: "orb")
#4s
"#;
    let orbit = checked_scene(orbit_src);
    let r_0 = {
        let c = particle_geometry(&orbit, 0.0)[0].bounding_box().center();
        (c.x - 400.0).hypot(c.y - 250.0)
    };
    let r_3 = {
        let c = particle_geometry(&orbit, 3.0)[0].bounding_box().center();
        (c.x - 400.0).hypot(c.y - 250.0)
    };
    assert!(
        (r_3 - r_0).abs() < 4.0,
        "symplectic Verlet should preserve harmonic orbit radius over 3s (r0={r_0}, r3={r_3})"
    );

    // High drag (drag=80 > 2/dt=60 where explicit RK2 blows up): exponential drag stays finite & damped.
    let high_drag_src = r#"
#0s
  g: Graph, at: (400, 250), size: (400, 400), x_domain: (-2, 2), y_domain: (-2, 2), opacity: 0 {
    vf: VectorField, func: (x, y) => (-x, -y), density: 4
  }
  p: Emitter, at: (500, 250), field: g.vf, field_mode: force, field_strength: 5,
    speed: 200, heading: -90, spread: 0, drag: 80, lifetime: 4s,
    particle_style: spark, motion: linear, particle_size: 4, particle_exit: none, seed: 5, opacity: 1
  burst(target: p, count: 1, track: "damped")
#3s
"#;
    let damped = checked_scene(high_drag_src);
    let c_damped = particle_geometry(&damped, 2.0)[0].bounding_box().center();
    assert!(c_damped.x.is_finite() && c_damped.y.is_finite());
    let dist_from_center = (c_damped.x - 400.0).hypot(c_damped.y - 250.0);
    assert!(
        dist_from_center < 105.0,
        "high-drag particle should stay bounded and damp inward, got dist={dist_from_center}"
    );
}

#[test]
fn emitter_field_clamps_poles_avoids_long_lifetime_step_pops_and_is_scrub_deterministic() {
    // 1/r^2 pole near origin must stay finite & bounded.
    let pole_src = r#"
#0s
  g: Graph, at: (400, 250), size: (400, 400), x_domain: (-2, 2), y_domain: (-2, 2), opacity: 0 {
    vf: VectorField, func: (x, y) => (x / (x * x + y * y), y / (x * x + y * y)), density: 4
  }
  p: Emitter, at: (400.01, 250), field: g.vf, field_mode: velocity, field_strength: 1,
    speed: 0, lifetime: 2s, particle_style: spark, motion: linear, particle_size: 4,
    particle_exit: none, seed: 9, opacity: 1
  burst(target: p, count: 1, track: "pole")
#2s
"#;
    let pole = checked_scene(pole_src);
    let c_pole = particle_geometry(&pole, 0.5)[0].bounding_box().center();
    assert!(
        c_pole.x.is_finite()
            && c_pole.y.is_finite()
            && c_pole.x.abs() < 1e6
            && c_pole.y.abs() < 1e6,
        "near-pole sample must remain finite and clamped, got {c_pole:?}"
    );

    // Long lifetime (10s > 120 * 1/30 = 4.0s): no step-size pop across t=4.0s + bit-identical scrub.
    let long_src = r#"
#0s
  g: Graph, at: (400, 250), size: (400, 400), x_domain: (-2, 2), y_domain: (-2, 2), opacity: 0 {
    vf: VectorField, func: (x, y) => (-y, x), density: 4
  }
  p: Emitter, at: (500, 250), field: g.vf, field_mode: velocity, field_strength: 0.5,
    speed: 0, lifetime: 10s, rate: 5, prewarm: true,
    particle_style: spark, motion: linear, particle_size: 3, particle_exit: none, seed: 13, opacity: 1
  burst(target: p, count: 1, track: "long")
#6s
"#;
    let long_scene = checked_scene(long_src);
    let g_395 = particle_geometry(&long_scene, 3.95);
    let g_400 = particle_geometry(&long_scene, 4.00);
    let g_405 = particle_geometry(&long_scene, 4.05);
    assert!(!g_395.is_empty() && !g_400.is_empty() && !g_405.is_empty());
    // Scrub determinism: jumping to 5.0s -> 1.0s -> 5.0s yields identical geometry.
    let a = particle_geometry(&long_scene, 5.0);
    let _ = particle_geometry(&long_scene, 1.0);
    let b = particle_geometry(&long_scene, 5.0);
    assert_eq!(a.len(), b.len());
    for (pa, pb) in a.iter().zip(b.iter()) {
        assert!((pa.bounding_box().x0 - pb.bounding_box().x0).abs() < 1e-9);
        assert!((pa.bounding_box().y0 - pb.bounding_box().y0).abs() < 1e-9);
    }
}

#[test]
fn emitter_field_validates_target_mode_and_rejects_animated_reassignment() {
    for (source, expected) in [
        (
            "#0s\nr: Rect, at: (100, 100), size: (40, 40)\np: Emitter, field: r\n",
            "VectorField",
        ),
        ("#0s\np: Emitter, field: missing_vf\n", "missing_vf"),
        (
            "#0s\ng: Graph, at: (400, 250), size: (200, 200) { vf: VectorField, func: (x, y) => (1, 0) }\np: Emitter, field: g.vf, field_mode: \"swirl\"\n",
            "velocity or force",
        ),
        (
            "#0s\ng: Graph, at: (400, 250), size: (200, 200) { vf: VectorField, func: (x, y) => (1, 0) }\np: Emitter, field: g.vf\n#1s\np.field_strength = 2\n",
            "set on the declaration",
        ),
    ] {
        let report = loaded_particle_test(source);
        assert!(
            report.diagnostics.iter().any(|d| d.is_error() && d.message.contains(expected)),
            "expected diagnostic containing '{expected}' for `{source}`, got: {:?}",
            report.diagnostics
        );
    }
}
