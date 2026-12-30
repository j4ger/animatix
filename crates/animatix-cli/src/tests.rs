use std::path::{Path, PathBuf};

use animatix::composition::BuildTarget;
use animatix_syntax::diagnostics::{Diagnostic, DiagnosticCode, DiagnosticPhase};

use animatix_cli::commands::audit::AuditFormat;
use animatix_cli::commands::storyboard::compute_auto_storyboard_times;
use animatix_cli::diagnostics::{
    backticked_label, diagnostic_to_json, module_error_diagnostics,
    resolve_build_diagnostic_positions, semantic_diagnostic_to_json,
};
use animatix_cli::review;

#[test]
fn check_and_lint_json_share_one_diagnostic_shape() {
    // Consumers parse both commands with one schema, so a diagnostic from
    // either family must carry the same keys (`code`, `severity`, `phase`).
    let build = diagnostic_to_json(&Diagnostic::error(
        DiagnosticCode::ParseError,
        DiagnosticPhase::Parse,
        "boom",
    ));
    for key in [
        "line", "col", "end_line", "end_col", "message", "code", "severity", "phase",
    ] {
        assert!(build.get(key).is_some(), "build diagnostic is missing `{key}`");
    }

    let semantic = semantic_diagnostic_to_json(&animatix_analyzer::Diagnostic {
        severity: animatix_analyzer::DiagnosticSeverity::Warning,
        line: 3,
        col: 4,
        end_line: 3,
        end_col: 9,
        message: "Unused actor: 'x'".to_string(),
        code: Some("unused-label".into()),
        subject: Some("x".into()),
    });
    for key in [
        "line", "col", "end_line", "end_col", "message", "code", "severity", "phase",
    ] {
        assert!(semantic.get(key).is_some(), "semantic diagnostic is missing `{key}`");
    }
    assert_eq!(semantic["severity"], "warning");
    assert_eq!(semantic["phase"], "build");
    assert_eq!(semantic["line"], 4);
    assert_eq!(semantic["col"], 5);
    assert_eq!(semantic["end_line"], 4);
    assert_eq!(semantic["end_col"], 10);
}

#[test]
fn std_fx_backdrop_and_atmosphere_before_first_keyframe_do_not_warn_never_revealed() {
    use animatix::timeline::{BuildOptions, Timeline};
    use animatix_syntax::module::ModuleGraph;

    let source = r#"
import "std/fx"
config { canvas: (1280, 720), theme: "studio", appearance: dark }

_: Backdrop(dot_grid), opacity: 0.2
_: Atmosphere(glow_color: theme.color.accent, glow_strength: 0.14)

#0s
title: Text("Hello"), at: (50%, 50%), color: theme.color.ink
"#;
    let mut graph = ModuleGraph::new();
    let mut program = graph
        .load_program_with_source(Path::new("std-fx-backdrop.amx"), Some(source))
        .unwrap();
    let type_diags = program.typecheck();
    assert!(
        type_diags.iter().all(|d| !d.is_error()),
        "std/fx Backdrop(dot_grid) + Atmosphere must typecheck cleanly, got: {type_diags:?}"
    );
    let expanded = program.expand_components().unwrap();
    let report = Timeline::build_with_options(
        &expanded.statements,
        &program.namespaces,
        BuildOptions::default()
            .with_function_context(&program.function_context)
            .with_expanded(&expanded),
    );
    let never_revealed: Vec<_> = report
        .diagnostics
        .iter()
        .filter(|d| d.code == DiagnosticCode::NeverRevealed)
        .collect();
    assert!(
        never_revealed.is_empty(),
        "Backdrop/Atmosphere floor must not emit never-revealed warnings, got: {never_revealed:?}"
    );
    assert!(
        report
            .diagnostics
            .iter()
            .all(|d| d.code != DiagnosticCode::OccludedByBackdrop && !d.is_error()),
        "Backdrop + Atmosphere at top of scene must not emit errors or occlusion warnings: {:?}",
        report.diagnostics
    );
}

#[test]
fn rgb_out_of_range_is_reported_for_actor_colors() {
    use animatix::timeline::{BuildOptions, Timeline};
    use animatix_syntax::module::ModuleGraph;

    let source = r#"
#0s
  wrong_rgb: Rect, color: rgb(2, 2, 2)
  wrong_alpha: Rect, color: rgba(1, 0, 0, 128)
"#;
    let mut graph = ModuleGraph::new();
    let program = graph
        .load_program_with_source(Path::new("invalid-rgb.amx"), Some(source))
        .unwrap();
    let expanded = program.expand_components().unwrap();
    let report = Timeline::build_with_options(
        &expanded.statements,
        &program.namespaces,
        BuildOptions::default()
            .with_function_context(&program.function_context)
            .with_expanded(&expanded),
    );
    for message in [
        "rgb channel r must be between 0 and 1",
        "rgba channel a must be between 0 and 1",
    ] {
        assert!(report.diagnostics.iter().any(|d| d.is_error() && d.message.contains(message)));
    }
}

#[test]
fn hex_color_lowers_to_a_constant_and_mixes_with_frame_time_rgb() {
    use animatix::timeline::compiler::{CompileContext, HirConst, eval_const_if_pure};
    use animatix::timeline::modifiers::{FrameOverrides, ModifierBlock};
    use animatix::timeline::{SceneDimensions, Timeline, Value};
    use animatix_syntax::ast::Expr;
    use animatix_syntax::module::ModuleGraph;

    let bytes = [0, 161, 255, 128];
    let rgba = bytes.map(|channel| f64::from(channel) / 255.0);
    assert!(matches!(
        eval_const_if_pure(&Expr::Color(bytes), &CompileContext::default()),
        Some(HirConst::Vec4(actual)) if actual == rgba
    ));

    let source = r#"
let ink = hex_color("fff1d6")
shape: Rect, size: (20, 12), color: ink, opacity: 1
#0s
  always {
    shape.stroke = lerp_color_oklab(hex_color("00a1ff80"), rgb(1, t, 0), t)
  }
"#;
    let mut graph = ModuleGraph::new();
    let mut program = graph
        .load_program_with_source(Path::new("hex-color.amx"), Some(source))
        .unwrap();
    let diagnostics = program.typecheck();
    assert!(diagnostics.iter().all(|d| !d.is_error()), "{diagnostics:?}");
    let expanded = program.expand_components().unwrap();
    let report = Timeline::build_with_options(
        &expanded.statements,
        &program.namespaces,
        animatix::timeline::BuildOptions::default()
            .with_function_context(&program.function_context)
            .with_expanded(&expanded),
    );
    assert!(report.diagnostics.iter().all(|d| !d.is_error()), "{:?}", report.diagnostics);
    let timeline = report.output;
    let program = ModifierBlock::from_program(&expanded.statements).unwrap();
    for (time_ms, expected) in [(0, rgba), (1000, [1.0, 1.0, 0.0, 1.0])] {
        let mut overrides = FrameOverrides::default();
        let mut env = timeline.build_frame_env(time_ms, SceneDimensions::default(), &overrides);
        timeline
            .apply_modifier_program(
                &program,
                time_ms,
                SceneDimensions::default(),
                &mut env,
                &mut overrides,
            )
            .unwrap();
        assert!(
            matches!(
                overrides.get_value(&timeline, "shape", "stroke"),
                Some(Value::Color(actual)) if actual.iter().zip(expected).all(|(a, b)| (a - b).abs() < 1e-5)
            ),
            "{overrides:?}"
        );
    }
}

#[test]
fn module_parse_errors_become_structured_diagnostics() {
    let (ast, errors) =
        animatix_syntax::parser::parse_source("title: Text {\n  text: \"x\"\n#0s\n");
    assert!(ast.is_none() || !errors.is_empty(), "source must be malformed");
    let source = "title: Text {\n  text: \"x\"\n#0s\n";
    let err = animatix_syntax::module::ModuleError::ParseErrors(errors);
    let diagnostics = module_error_diagnostics(&err, source);
    assert!(!diagnostics.is_empty(), "parse failure must yield diagnostics");
    assert!(
        diagnostics.iter().all(|d| d.code == DiagnosticCode::ParseError && d.is_error()),
        "every parse diagnostic is a parse-error: {diagnostics:?}"
    );
}

#[test]
fn non_parse_module_errors_become_one_diagnostic() {
    let err = animatix_syntax::module::ModuleError::FileNotFound(PathBuf::from("/nope.amx"));
    let diagnostics = module_error_diagnostics(&err, "");
    assert_eq!(diagnostics.len(), 1);
    assert!(diagnostics[0].is_error());
    assert!(diagnostics[0].message.contains("/nope.amx"));
}

#[test]
fn backticked_label_extracts_actor_names() {
    assert_eq!(
        backticked_label("Actor `title` is declared before any keyframe"),
        Some("title".to_string())
    );
    assert_eq!(backticked_label("see `the docs here` for details"), None);
    assert_eq!(backticked_label("no backticks at all"), None);
    assert_eq!(backticked_label("empty `` label"), None);
}

#[test]
fn unpositioned_build_diagnostics_get_anchored() {
    let source = "title: Text, text: \"hi\"\n#0s\nfade_in(target: title, duration: 1s)\n";
    let analyzer = animatix_analyzer::Analyzer::new(source);
    let mut diagnostics = vec![Diagnostic::warning(
        DiagnosticCode::NeverRevealed,
        DiagnosticPhase::Build,
        "Actor `title` is declared before any keyframe".to_string(),
    )];
    assert!(diagnostics[0].location.line.is_none(), "starts unpositioned");

    resolve_build_diagnostic_positions(&mut diagnostics, &analyzer);

    assert_eq!(diagnostics[0].location.line, Some(1), "anchored to the declaration");
    assert_eq!(diagnostics[0].location.column, Some(1));
}

#[test]
fn positioned_diagnostics_are_left_alone() {
    let source = "title: Text, text: \"hi\"\n";
    let analyzer = animatix_analyzer::Analyzer::new(source);
    let mut diagnostics = vec![
        Diagnostic::warning(
            DiagnosticCode::NeverRevealed,
            DiagnosticPhase::Build,
            "Actor `title` is declared before any keyframe".to_string(),
        )
        .with_location(9, 9, 0..1),
    ];

    resolve_build_diagnostic_positions(&mut diagnostics, &analyzer);

    assert_eq!(diagnostics[0].location.line, Some(9), "existing position is respected");
}

#[test]
fn storyboard_cut_review_accepts_a_delivery_fps_and_rejects_ambiguous_sampling() {
    use clap::Parser;
    let parse = |options: &[&str]| {
        crate::Args::try_parse_from(
            ["animatix", "storyboard", "film.amx"]
                .into_iter()
                .chain(options.iter().copied()),
        )
    };
    assert!(parse(&["--mode", "interactive", "--fps", "20"]).is_ok());
    assert!(parse(&["--mode", "cuts"]).is_ok());
    assert!(parse(&["--mode", "cuts", "--fps", "24", "--hold", "0"]).is_ok());
    assert!(parse(&["--at", "0,1.5s,400ms"]).is_ok());
    assert!(parse(&["--scene", "Intro"]).is_ok());
    for options in [
        &["--interactive"][..],
        &["--cuts"][..],
        &["--mode", "interactive", "--at", "1"][..],
        &["--mode", "interactive", "--hold", "0"][..],
        &["--fps", "24"][..],
        &["--mode", "cuts", "--fps", "0"][..],
        &["--hold", "0"][..],
        &["--mode", "cuts", "--hold", "-1"][..],
        &["--mode", "cuts", "--hold", "NaN"][..],
        &["--mode", "cuts", "--at", "1.5"][..],
        &["--mode", "cuts", "--transition-from", "Intro"][..],
        &["--mode", "cuts", "--compare", "before.amx"][..],
        &["--mode", "cuts", "--cols", "1"][..],
        &["--mode", "cuts", "--max-frames", "2"][..],
    ] {
        assert!(parse(options).is_err(), "{options:?}");
    }
}

#[test]
fn auto_storyboard_times_sample_start_cues_and_rest() {
    let source = r#"
#0s
box: Rect, at: (0, 0), size: (10, 10)
#1s
fade_in(target: box, duration: 500ms)
#3s
fade_out(target: box, duration: 500ms)
"#;
    let (ast, errors) = animatix_syntax::parser::parse_source(source);
    assert!(errors.is_empty());
    let report = animatix::timeline::Timeline::build_with_diagnostics(
        &ast.unwrap(),
        &std::collections::HashMap::new(),
    );
    let target = BuildTarget::SingleScene(report.output);
    let times = compute_auto_storyboard_times(&target, 8);
    assert!(!times.is_empty());
    assert_eq!(times[0], 0.0, "must include start");
    assert!(times.contains(&1.0), "must include intermediate keyframe");
    assert!(times.last().copied().unwrap() >= 3.0, "must include end/rest frame");
}

#[test]
fn set_overrides_evaluate_against_the_extension_context() {
    let source = "#0s\nbadge: Ellipse, at: (50, 50), size: (30, 30)\n#1s\nfade_in(target: badge)\n";
    let (ast, errors) = animatix_syntax::parser::parse_source(source);
    assert!(errors.is_empty(), "parse errors: {errors:?}");
    let ast = ast.expect("parsed AST");

    let mut ctx = animatix::extension_context::ExtensionContext::new();
    ctx.register_callable(
        animatix::extension_context::CallableDescriptor {
            namespace: "test".into(),
            name: "twice".into(),
            params: vec![animatix::extension_context::CallableParam::required(
                "value",
                animatix::extension_context::CallableType::Num,
            )],
            return_type: animatix::extension_context::CallableType::Num,
            phase: animatix::extension_context::CallablePhase::BuildAndFrame,
            help: String::new(),
            category: "Test".into(),
        },
        |args, _env| {
            let Some(animatix::timeline::Value::Num(n)) = args.first() else {
                return Err(animatix::timeline::EvalError::TypeMismatch(
                    "twice expects one number".to_string(),
                ));
            };
            Ok(animatix::timeline::Value::Num(*n * 2.0))
        },
    )
    .expect("register function");

    let defines = vec![("answer".to_string(), "test::twice(21)".to_string())];
    let report = BuildTarget::from_ast_with_context_and_defines(
        &ast,
        &std::collections::HashMap::new(),
        None,
        std::sync::Arc::new(ctx),
        &defines,
    );

    let BuildTarget::SingleScene(timeline) = report.output else {
        panic!("expected a single-scene build target");
    };
    assert_eq!(timeline.env().get("answer"), Some(animatix::timeline::Value::Num(42.0)));
    assert!(
        !report
            .diagnostics
            .iter()
            .any(|d| d.code == DiagnosticCode::InvalidPropertyValue),
        "the override must evaluate with the extension context: {:?}",
        report.diagnostics
    );
}

#[test]
fn audit_cli_parses_every_documented_flag() {
    use clap::Parser;

    for (samples, max_frames, expected) in [
        ("keyframes", 12, review::SampleSpec::Keyframes),
        ("8", 8, review::SampleSpec::Count(8)),
    ] {
        let args = crate::Args::try_parse_from([
            "animatix",
            "audit",
            "demo.amx",
            "--format",
            "json",
            "--policy",
            "site",
            "--samples",
            samples,
            "--max-frames",
            &max_frames.to_string(),
            "--no-gpu",
            "--full",
            "--storyboard",
            "board.png",
            "--at",
            "0.5s,2s",
            "--fail-on",
            "warning",
            "--evidence",
            "evidence",
            "--set",
            "answer=42",
        ])
        .expect("audit arguments must parse");
        match args.command {
            crate::Commands::Audit(args) => {
                assert_eq!(args.input, PathBuf::from("demo.amx"));
                assert_eq!(args.format, AuditFormat::Json);
                assert_eq!(args.policy, review::Policy::Site);
                assert_eq!(args.samples, expected);
                assert_eq!(args.max_frames, max_frames);
                assert!(args.no_gpu);
                assert!(!args.deep);
                assert!(args.full);
                assert_eq!(args.storyboard, Some(PathBuf::from("board.png")));
                assert_eq!(args.at, Some(vec![0.5, 2.0]));
                assert_eq!(args.fail_on, review::FailOn::Warning);
                assert_eq!(args.evidence, Some(PathBuf::from("evidence")));
                assert_eq!(
                    args.set.overrides(),
                    animatix_cli::build::BuildOverrides::from_defines(vec![(
                        "answer".to_string(),
                        "42".to_string(),
                    )]),
                );
            },
            other => panic!("expected audit command, got {other:?}"),
        }
    }

    for removed in [
        &["--frames-dir", "frames"][..],
        &["--tier", "fast"][..],
        &["--anchors", "5"][..],
        &["--min-text-height", "6"][..],
        &["--brief"][..],
        &["--no-run-dir"][..],
        &["--detail", "full"][..],
    ] {
        assert!(
            crate::Args::try_parse_from(
                ["animatix", "audit", "demo.amx"].into_iter().chain(removed.iter().copied())
            )
            .is_err(),
            "removed flag should be rejected: {removed:?}"
        );
    }
}

#[test]
fn audit_cli_rejects_unknown_sample_mode() {
    use clap::Parser;

    for invalid in ["nope", "bogus"] {
        assert!(
            crate::Args::try_parse_from(["animatix", "audit", "demo.amx", "--samples", invalid])
                .is_err()
        );
    }
}

#[test]
fn flattened_render_and_init_from_parse_cleanly() {
    use clap::{CommandFactory, Parser};

    crate::Args::command().debug_assert();

    let default_render =
        crate::Args::try_parse_from(["animatix", "render", "demo.amx"]).expect("default render");
    assert!(matches!(default_render.command, crate::Commands::Render(_)));

    let still = crate::Args::try_parse_from(["animatix", "render", "demo.amx", "--at", "1.5s"])
        .expect("render --at");
    if let crate::Commands::Render(args) = still.command {
        assert_eq!(args.target.at, Some(1.5));
    } else {
        panic!("expected render command");
    }

    let gif =
        crate::Args::try_parse_from(["animatix", "render", "demo.amx", "--preset", "article-gif"])
            .expect("render --preset article-gif");
    assert!(matches!(gif.command, crate::Commands::Render(_)));

    let embed = crate::Args::try_parse_from(["animatix", "render", "demo.amx", "-o", "out.html"])
        .expect("render -o out.html");
    if let crate::Commands::Render(args) = embed.command {
        assert_eq!(args.target.output, Some(PathBuf::from("out.html")));
    } else {
        panic!("expected render command");
    }

    let frames = crate::Args::try_parse_from(["animatix", "render", "demo.amx", "-o", "frames/"])
        .expect("render -o frames/");
    if let crate::Commands::Render(args) = frames.command {
        assert_eq!(args.target.output, Some(PathBuf::from("frames/")));
    } else {
        panic!("expected render command");
    }

    let init_from = crate::Args::try_parse_from([
        "animatix",
        "init",
        "proj",
        "--from",
        "script.md",
        "--theme",
        "chalk",
    ])
    .expect("init --from");
    assert!(matches!(init_from.command, crate::Commands::Init { .. }));

    // --from conflicts with --template
    assert!(
        crate::Args::try_parse_from([
            "animatix",
            "init",
            "proj",
            "--from",
            "script.md",
            "--template",
            "minimal",
        ])
        .is_err()
    );
}

#[test]
fn resource_origins_follow_component_definitions_and_literal_arguments() {
    let root =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../animatix/tests/fixtures/resource-origin");
    let root = root.canonicalize().unwrap();
    let (target, diagnostics) = animatix_cli::build::try_load_and_build(
        &root.join("main.amx"),
        &animatix_cli::build::BuildOverrides::default(),
    )
    .unwrap();
    assert!(diagnostics.iter().all(|d| !d.is_error()), "{diagnostics:?}");
    let BuildTarget::SingleScene(timeline) = target else {
        panic!("expected a single scene");
    };
    let usage: std::collections::HashMap<_, _> = timeline.asset_usage().collect();
    let labels = |path: &str| {
        let path = root.join(path).to_string_lossy().into_owned();
        usage[&path]
            .iter()
            .map(|label| label.split('.').next().unwrap())
            .collect::<Vec<_>>()
    };
    assert_eq!(labels("icon.png"), ["direct", "first", "forwarded", "second"]);
    assert_eq!(labels("parts/icon.png"), ["defaulted", "internal"]);
}

#[test]
fn vars_file_parses_supported_json_types() {
    let json = r#"{
        "title": "Q1 Report",
        "quoted": "say \"hi\"",
        "gain": 1.5,
        "count": 3,
        "flag": true,
        "items": [1, 2, 3]
    }"#;
    let parsed = animatix_cli::build::parse_vars_json(json, Path::new("vars.json")).unwrap();
    let map: std::collections::HashMap<_, _> = parsed.into_iter().collect();
    assert_eq!(map.get("title").map(String::as_str), Some("\"Q1 Report\""));
    assert_eq!(map.get("quoted").map(String::as_str), Some("'say \"hi\"'"));
    assert_eq!(map.get("gain").map(String::as_str), Some("1.5"));
    assert_eq!(map.get("count").map(String::as_str), Some("3"));
    assert_eq!(map.get("flag").map(String::as_str), Some("true"));
    assert_eq!(map.get("items").map(String::as_str), Some("{1, 2, 3}"));
}

#[test]
fn vars_file_rejects_invalid_json_and_non_object_roots() {
    let path = Path::new("bad.json");
    assert!(animatix_cli::build::parse_vars_json("{not json", path).is_err());
    let non_obj = animatix_cli::build::parse_vars_json("[1, 2, 3]", path).unwrap_err();
    assert!(non_obj.contains("JSON object"), "{non_obj}");
    let null_err = animatix_cli::build::parse_vars_json(r#"{"x": null}"#, path).unwrap_err();
    assert!(null_err.contains("null"), "{null_err}");
    let obj_err = animatix_cli::build::parse_vars_json(r#"{"x": {"a": 1}}"#, path).unwrap_err();
    assert!(obj_err.contains("nested JSON objects"), "{obj_err}");
}

#[test]
fn set_overrides_take_precedence_over_vars_file() {
    use clap::Parser;

    let unique = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let vars_path = std::env::temp_dir().join(format!("amx-vars-{unique}.json"));
    std::fs::write(&vars_path, r#"{"title": "FromFile", "gain": 1.25}"#).unwrap();
    let parsed = crate::Args::try_parse_from([
        "animatix",
        "check",
        "demo.amx",
        "--vars-file",
        vars_path.to_str().unwrap(),
        "--set",
        "title=\"FromCli\"",
    ])
    .unwrap();
    let crate::Commands::Check(args) = parsed.command else {
        let _ = std::fs::remove_file(&vars_path);
        panic!("expected check command");
    };
    let overrides = args.set.try_overrides().unwrap();
    let _ = std::fs::remove_file(&vars_path);
    let title_vals: Vec<&str> = overrides
        .defines
        .iter()
        .filter(|(k, _)| k == "title")
        .map(|(_, v)| v.as_str())
        .collect();
    assert_eq!(title_vals, vec!["\"FromFile\"", "\"FromCli\""]);
    assert!(overrides.defines.iter().any(|(k, v)| k == "gain" && v == "1.25"));
}

#[test]
fn typed_build_overrides_keep_canvas_and_structured_inputs_out_of_defines() {
    use clap::Parser;

    let unique = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let inputs_path = std::env::temp_dir().join(format!("amx-inputs-{unique}.json"));
    std::fs::write(
        &inputs_path,
        r#"{"title": "FromInputs", "meta": {"region": "APAC"}, "count": 4}"#,
    )
    .unwrap();
    let parsed = crate::Args::try_parse_from([
        "animatix",
        "check",
        "demo.amx",
        "--inputs",
        inputs_path.to_str().unwrap(),
        "--set",
        r#"title="FromSet""#,
        "--canvas",
        "1080x1920",
    ])
    .unwrap();
    let crate::Commands::Check(args) = parsed.command else {
        let _ = std::fs::remove_file(&inputs_path);
        panic!("expected check command");
    };
    let overrides = args.set.try_overrides().unwrap();
    let _ = std::fs::remove_file(&inputs_path);

    assert_eq!(overrides.canvas, Some((1080, 1920)));
    assert!(
        overrides.defines.iter().all(|(k, _)| !k.starts_with("__")),
        "no sentinel keys may leak into defines: {:?}",
        overrides.defines
    );
    assert_eq!(overrides.defines, vec![("title".to_string(), "\"FromSet\"".to_string())]);
    assert!(!overrides.input_values.contains_key("title"), "--set must shadow --inputs");
    assert_eq!(overrides.input_values.get("count"), Some(&animatix::timeline::Value::Num(4.0)));
    assert!(matches!(
        overrides.input_values.get("meta"),
        Some(animatix::timeline::Value::Object(_, _))
    ));
}

#[cfg(target_os = "linux")]
#[test]
fn linux_xdg_runtime_fallback_pins_mcp_bridge_dir_and_respects_existing_dirs() {
    use std::ffi::OsStr;

    let existing_dir = tempfile::tempdir().unwrap();
    assert_eq!(
        crate::linux_xdg_runtime_fallback(
            Some(existing_dir.path().as_os_str()),
            None,
            || PathBuf::from("/tmp/amx-1000"),
            || PathBuf::from("/tmp"),
        ),
        None,
        "valid existing absolute XDG_RUNTIME_DIR must not be modified"
    );

    assert_eq!(
        crate::linux_xdg_runtime_fallback(
            None,
            None,
            || PathBuf::from("/tmp/amx-1000"),
            || PathBuf::from("/tmp"),
        ),
        Some((Some(PathBuf::from("/tmp/amx-1000")), PathBuf::from("/tmp"))),
        "unset XDG_RUNTIME_DIR must pin ANIMATIX_MCP_BRIDGE_DIR before falling back"
    );

    assert_eq!(
        crate::linux_xdg_runtime_fallback(
            None,
            Some(OsStr::new("/custom/bridge")),
            || PathBuf::from("/tmp/amx-1000"),
            || PathBuf::from("/tmp"),
        ),
        Some((None, PathBuf::from("/tmp"))),
        "explicit ANIMATIX_MCP_BRIDGE_DIR must be preserved"
    );

    let missing_dir = existing_dir.path().join("nonexistent-xdg");
    assert_eq!(
        crate::linux_xdg_runtime_fallback(
            Some(missing_dir.as_os_str()),
            Some(OsStr::new("")),
            || PathBuf::from("/tmp/amx-1000"),
            || PathBuf::from("/tmp"),
        ),
        Some((Some(PathBuf::from("/tmp/amx-1000")), PathBuf::from("/tmp"))),
        "missing XDG_RUNTIME_DIR must trigger fallback and pin bridge dir when override is empty"
    );

    assert_eq!(
        crate::linux_xdg_runtime_fallback(
            Some(OsStr::new("relative/xdg")),
            None,
            || PathBuf::from("/tmp/amx-1000"),
            || PathBuf::from("/tmp"),
        ),
        Some((Some(PathBuf::from("/tmp/amx-1000")), PathBuf::from("/tmp"))),
        "relative XDG_RUNTIME_DIR must trigger fallback"
    );
}

#[test]
fn syntax_card_fenced_examples_typecheck_and_build_cleanly() {
    use animatix::timeline::BuildOptions;
    use animatix_syntax::module::ModuleGraph;

    let syntax_card = animatix_mcp::spec::find_topic("syntax-card")
        .expect("embedded syntax-card")
        .content;

    let mut blocks = Vec::new();
    let mut in_amx = false;
    let mut current = String::new();
    for line in syntax_card.lines() {
        let trimmed = line.trim_start();
        if !in_amx && trimmed.starts_with("```animatix") {
            in_amx = true;
            current.clear();
            continue;
        }
        if in_amx && trimmed.starts_with("```") {
            in_amx = false;
            blocks.push(std::mem::take(&mut current));
            continue;
        }
        if in_amx {
            current.push_str(line);
            current.push('\n');
        }
    }

    assert!(
        blocks.len() >= 2,
        "expected at least 2 ```animatix fenced examples in syntax-card.md, found {}",
        blocks.len()
    );

    for (idx, block) in blocks.iter().enumerate() {
        let vpath = PathBuf::from(format!("syntax-card-example-{idx}.amx"));
        let mut graph = ModuleGraph::new();
        let mut program = graph.load_program_with_source(&vpath, Some(block)).unwrap_or_else(|e| {
            panic!(
                "syntax-card block #{idx} failed to parse/load: {e:?}
{block}"
            )
        });
        let type_diags = program.typecheck();
        assert!(
            type_diags.iter().all(|d| !d.is_error()),
            "syntax-card block #{idx} failed typecheck: {type_diags:?}
{block}"
        );
        let expanded = program
            .expand_components()
            .unwrap_or_else(|e| panic!("syntax-card block #{idx} failed expansion: {e:?}"));
        let report = BuildTarget::build_with_options(
            &expanded.statements,
            &program.namespaces,
            Some(vpath.as_path()),
            BuildOptions::default()
                .with_function_context(&program.function_context)
                .with_expanded(&expanded),
        );
        assert!(
            report.diagnostics.is_empty(),
            "syntax-card block #{idx} emitted build diagnostics: {:?}
{block}",
            report.diagnostics
        );
    }
}

#[test]
fn std_fx_backdrop_after_pre_keyframe_actor_emits_occluded_by_backdrop() {
    use animatix::timeline::{BuildOptions, Timeline};
    use animatix_syntax::module::ModuleGraph;

    let source = r#"
import "std/fx"
config { canvas: (1280, 720), theme: "studio", appearance: dark }

card: Rect((360, 120)), at: (50%, 50%), color: theme.color.surface

#0s
bg: Backdrop(dot_grid), opacity: 0.2
title: Text("Title"), at: (50%, 25%), color: theme.color.ink

#0.8s
fade_in(card) [0.4s]
"#;
    let mut graph = ModuleGraph::new();
    let mut program = graph
        .load_program_with_source(Path::new("backdrop-occludes-pre0s.amx"), Some(source))
        .unwrap();
    assert!(program.typecheck().iter().all(|d| !d.is_error()));
    let expanded = program.expand_components().unwrap();
    let report = Timeline::build_with_options(
        &expanded.statements,
        &program.namespaces,
        BuildOptions::default()
            .with_function_context(&program.function_context)
            .with_expanded(&expanded),
    );
    assert!(
        report
            .diagnostics
            .iter()
            .any(|d| d.code == DiagnosticCode::OccludedByBackdrop && d.message.contains("`card`")),
        "expected OccludedByBackdrop warning when Backdrop(dot_grid) is declared after pre-#0s `card`, got: {:?}",
        report.diagnostics
    );
}

#[test]
fn quoted_enum_on_component_param_emits_actionable_enum_hint() {
    use animatix_syntax::module::ModuleGraph;

    let source = r#"
import "std/fx"
#0s
_: Backdrop("dot_grid")
"#;
    let mut graph = ModuleGraph::new();
    let mut program = graph
        .load_program_with_source(Path::new("quoted-backdrop.amx"), Some(source))
        .unwrap();
    let diags = program.typecheck();
    let msg = diags.iter().map(|d| d.message.as_str()).collect::<Vec<_>>().join(" | ");
    assert!(
        msg.contains("expects an enum literal")
            && msg.contains("write `dot_grid` instead of `\"dot_grid\"`"),
        "expected actionable enum hint on component param, got: {msg}"
    );
}

#[test]
fn backdrop_defaults_to_negative_z_index_behind_foreground_actors() {
    use animatix::timeline::{BuildOptions, Timeline};
    use animatix_syntax::module::ModuleGraph;

    let source = r#"
import "std/fx"
config { canvas: (1280, 720), duration: 2s }
#0s
_: Backdrop(solid)
title: Text("Front"), at: (50%, 50%), color: theme.color.ink
"#;
    let mut graph = ModuleGraph::new();
    let program = graph
        .load_program_with_source(Path::new("backdrop-z.amx"), Some(source))
        .unwrap();
    let expanded = program.expand_components().unwrap();
    let report = Timeline::build_with_options(
        &expanded.statements,
        &program.namespaces,
        BuildOptions::default()
            .with_function_context(&program.function_context)
            .with_expanded(&expanded),
    );
    assert!(report.diagnostics.is_empty(), "{:?}", report.diagnostics);
    let floor_id = report
        .output
        .tracks()
        .iter()
        .find(|(k, _)| k.ends_with(".floor"))
        .map(|(_, id)| id)
        .expect("backdrop floor entity");
    let floor_z = report
        .output
        .world()
        .style(floor_id)
        .extras()
        .and_then(|ex| ex.z_index.as_deref())
        .map(|tr| tr.evaluate(500))
        .expect("backdrop floor z_index track");
    let title_id = report.output.get_entity_id("title").expect("title entity");
    let title_z = report
        .output
        .world()
        .style(title_id)
        .extras()
        .and_then(|ex| ex.z_index.as_deref())
        .map(|tr| tr.evaluate(500))
        .unwrap_or(0.0);
    assert!(
        floor_z < title_z,
        "expected Backdrop z_index ({floor_z}) < title z_index ({title_z})"
    );
}

#[test]
fn work_inputs_accept_capitalized_types_and_preserve_enum_variants() {
    use animatix_syntax::typing::Type;
    use animatix_syntax::work_inputs::{WorkInputType, parse_work_input_decls};

    assert_eq!(WorkInputType::from_name("Num"), Some(WorkInputType::Num));
    assert_eq!(WorkInputType::from_name("Enum"), Some(WorkInputType::Enum));
    assert_eq!(WorkInputType::from_name("Str"), Some(WorkInputType::Str));

    let source = r#"
config {
  inputs: {
    mode(type: Enum, default: "fast", options: {"fast", "slow"}),
    count(type: Num, default: 3)
  }
}
#0s
t: Text(format("{}", mode)), at: (50%, 50%)
"#;
    let (stmts, errs) = animatix_syntax::parser::parse_source(source);
    assert!(errs.is_empty(), "{errs:?}");
    let stmts = stmts.unwrap();
    let mut diags = Vec::new();
    if let animatix_syntax::ast::Stmt::Config { settings, .. } = &stmts[0] {
        let decls = parse_work_input_decls(&settings[0].value, true, "inputs", &mut diags);
        assert!(diags.is_empty(), "{:?}", diags);
        assert_eq!(decls[0].static_type(), Type::Enum(vec!["fast".into(), "slow".into()]));
        assert_eq!(decls[1].static_type(), Type::Num);
    } else {
        panic!("expected Config stmt");
    }
}

#[test]
fn unknown_stdlib_component_emits_import_hint() {
    use animatix::timeline::{BuildOptions, Timeline};
    use animatix_syntax::module::ModuleGraph;

    let source = r#"
config { canvas: (1280, 720), duration: 2s }
#0s
bg: Backdrop(dot_grid)
"#;
    let mut graph = ModuleGraph::new();
    let program = graph
        .load_program_with_source(Path::new("missing-stdlib-import.amx"), Some(source))
        .unwrap();
    let expanded = program.expand_components().unwrap();
    let report = Timeline::build_with_options(
        &expanded.statements,
        &program.namespaces,
        BuildOptions::default()
            .with_function_context(&program.function_context)
            .with_expanded(&expanded),
    );
    assert!(
        report.diagnostics.iter().any(|d| {
            d.code == DiagnosticCode::UnknownActorType && d.message.contains("import \"std/fx\"")
        }),
        "expected std/fx import hint, got: {:?}",
        report.diagnostics
    );
}

#[test]
fn conflicting_at_and_anchor_emits_offset_hint() {
    use animatix::timeline::{BuildOptions, Timeline};
    use animatix_syntax::module::ModuleGraph;

    let source = r#"
config { canvas: (1280, 720), duration: 2s }
#0s
box: Rect((120, 80)), at: (50%, 50%), anchor: center
"#;
    let mut graph = ModuleGraph::new();
    let program = graph
        .load_program_with_source(Path::new("conflict-pos.amx"), Some(source))
        .unwrap();
    let expanded = program.expand_components().unwrap();
    let report = Timeline::build_with_options(
        &expanded.statements,
        &program.namespaces,
        BuildOptions::default()
            .with_function_context(&program.function_context)
            .with_expanded(&expanded),
    );
    assert!(
        report.diagnostics.iter().any(|d| {
            d.code == DiagnosticCode::ConflictingPositionBinding
                && d.message.contains("offset: (dx, dy)")
        }),
        "expected offset hint on ConflictingPositionBinding, got: {:?}",
        report.diagnostics
    );
}

#[test]
fn container_padding_typechecks_num_vec2_and_vec4() {
    use animatix_syntax::module::ModuleGraph;

    let source = r#"
config { canvas: (1280, 720), duration: 2s }
#0s
r1: Row(padding: 12) { Text("A") }
r2: Row(padding: (16, 8)) { Text("B") }
r3: Col(padding: (8, 12, 8, 12)) { Text("C") }
"#;
    let mut graph = ModuleGraph::new();
    let mut program = graph
        .load_program_with_source(Path::new("padding-types.amx"), Some(source))
        .unwrap();
    let diags = program.typecheck();
    assert!(
        diags.iter().all(|d| !d.is_error()),
        "expected Num/Vec2/Vec4 padding to typecheck cleanly, got: {diags:?}"
    );
}

#[test]
fn spec_broken_pipe_returns_ok() {
    struct BrokenPipeWriter;
    impl std::io::Write for BrokenPipeWriter {
        fn write(&mut self, _buf: &[u8]) -> std::io::Result<usize> {
            Err(std::io::Error::new(std::io::ErrorKind::BrokenPipe, "pipe closed"))
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }
    let args = animatix_cli::commands::spec::SpecArgs {
        query: vec![],
        filter: None,
        list: false,
        full: false,
    };
    let res = animatix_cli::commands::spec::write_spec(&args, &mut BrokenPipeWriter);
    assert!(res.is_ok(), "BrokenPipe should exit cleanly, got: {res:?}");
}
