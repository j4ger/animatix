use std::path::{Path, PathBuf};

use animatix::composition::BuildTarget;
use animatix_syntax::diagnostics::{Diagnostic, DiagnosticCode, DiagnosticPhase};

use crate::commands::storyboard::compute_auto_storyboard_times;
use crate::diagnostics::{
    backticked_label, diagnostic_to_json, module_error_diagnostics,
    resolve_build_diagnostic_positions, semantic_diagnostic_to_json,
};
use crate::extensions::{is_manifest_path, is_native_library_path, load_cli_extensions};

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
    assert_eq!(semantic["line"], 3);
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
    use animatix::timeline::modifier_runtime::ir::{
        CompiledExpr, ModifierOverrides, compile_expr, lower_modifier_ir,
    };
    use animatix::timeline::{SceneDimensions, Timeline, Value};
    use animatix_syntax::ast::Expr;
    use animatix_syntax::module::ModuleGraph;

    let bytes = [0, 161, 255, 128];
    let rgba = bytes.map(|channel| f64::from(channel) / 255.0);
    assert!(matches!(
        compile_expr(&Expr::Color(bytes)).unwrap(),
        CompiledExpr::Const(Value::Color(actual)) if actual == rgba
    ));

    let source = r#"
let ink = hex_color("fff1d6")
shape: Rect, size: (20, 12), color: ink, opacity: 1
#0s
  always {
    shape.stroke = lerp_color(hex_color("00a1ff80"), rgb(1, t, 0), t)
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
    let program = lower_modifier_ir(&expanded.statements).unwrap();
    for (time_ms, expected) in [(0, rgba), (1000, [1.0, 1.0, 0.0, 1.0])] {
        let mut overrides = ModifierOverrides::default();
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
            matches!(&overrides["shape"]["stroke"], Value::Color(actual) if *actual == expected),
            "{overrides:?}"
        );
    }
}

#[test]
fn module_parse_errors_become_structured_diagnostics() {
    // A module that fails to parse must produce one diagnostic per parse
    // error, tagged with the stable parse-error code — not a bare tracing
    // line, which `--format json` could not surface.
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
fn plugin_paths_are_classified() {
    assert!(is_manifest_path(Path::new("demo.amx-plugin.toml")));
    assert!(!is_manifest_path(Path::new("demo.toml")));
    assert!(is_native_library_path(Path::new("libdemo.so")));
    assert!(is_native_library_path(Path::new("libdemo.dylib")));
    assert!(is_native_library_path(Path::new("demo.dll")));
    assert!(!is_native_library_path(Path::new("demo.txt")));
}

#[test]
fn relative_path_uses_common_ancestor() {
    let dir = std::env::temp_dir().join(format!(
        "animatix-cli-relative-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0)
    ));
    let from = dir.join("nested");
    let target = dir.join("libs").join("libdemo.so");
    std::fs::create_dir_all(&from).expect("create from dir");
    std::fs::create_dir_all(target.parent().expect("target parent")).expect("create target dir");
    std::fs::write(&target, b"demo").expect("write target");

    assert_eq!(
        animatix_plugin_tooling::relative_path(&from, &target),
        Some(PathBuf::from("../libs/libdemo.so"))
    );

    std::fs::remove_dir_all(dir).ok();
}

#[test]
fn load_cli_extensions_reads_manifest_without_native_library() {
    let dir = std::env::temp_dir().join(format!(
        "animatix-cli-plugin-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0)
    ));
    std::fs::create_dir_all(&dir).expect("create temp dir");
    let manifest_path = dir.join("demo.amx-plugin.toml");
    std::fs::write(
        &manifest_path,
        "[[primitives]]\ntype_name = \"Gauge\"\n\n[[properties]]\nactor_type = \"Gauge\"\nname = \"level\"\ntype = \"Num\"\n",
    )
    .expect("write manifest");

    let extensions =
        load_cli_extensions(std::slice::from_ref(&manifest_path)).expect("load manifest");
    assert_eq!(extensions.manifests.len(), 1);
    assert_eq!(extensions.manifests[0].primitives[0].type_name, "Gauge");
    assert_eq!(
        extensions.merged_manifest().properties[0].name,
        "level",
        "manifest should be usable by the analyzer"
    );

    std::fs::remove_dir_all(dir).ok();
}

#[test]
fn backticked_label_extracts_actor_names() {
    assert_eq!(
        backticked_label("Actor `title` is declared before any keyframe"),
        Some("title".to_string())
    );
    // A label is a single token; a backticked phrase is not a label.
    assert_eq!(backticked_label("see `the docs here` for details"), None);
    assert_eq!(backticked_label("no backticks at all"), None);
    assert_eq!(backticked_label("empty `` label"), None);
}

#[test]
fn unpositioned_build_diagnostics_get_anchored() {
    // A `never-revealed` warning reaches the CLI with no location; the
    // analyzer resolves the quoted label to its declaration.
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
    assert!(parse(&["--interactive", "--fps", "20"]).is_ok());
    assert!(parse(&["--cuts"]).is_ok());
    assert!(parse(&["--cuts", "--fps", "24", "--hold", "0"]).is_ok());
    for options in [
        &["--interactive", "--cuts"][..],
        &["--interactive", "--times", "1"],
        &["--interactive", "--hold", "0"],
        &["--fps", "24"],
        &["--cuts", "--fps", "0"],
        &["--hold", "0"],
        &["--cuts", "--hold", "-1"],
        &["--cuts", "--hold", "NaN"],
        &["--cuts", "--times", "1.5"],
        &["--cuts", "--transition-from", "Intro"],
        &["--cuts", "--compare", "before.amx"],
        &["--cuts", "--cols", "1"],
        &["--cuts", "--max-frames", "2"],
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

/// `--set NAME=VALUE` values are evaluated in the build environment, so they
/// may call functions an extension registered. The pre-collapse defines-only
/// entry point dropped the extension context and reported
/// `InvalidPropertyValue` instead; the CLI always has a context, so its
/// overrides must see it.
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
fn ast_force_prints_partial_ast_when_parse_errors_occur() {
    let unique = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let dir = std::env::temp_dir().join(format!(
        "animatix-cli-ast-force-{}-{}",
        std::process::id(),
        unique
    ));
    std::fs::create_dir_all(&dir).expect("create temp dir");
    let path = dir.join("broken.amx");
    std::fs::write(&path, "#0s\nbox: Rect\n#1s\nbox.color = \n#2s\ncircle: Ellipse\n")
        .expect("write malformed source");

    assert!(
        crate::commands::ast::load_ast(&path, false).is_err(),
        "without --force a parse failure must stay an error"
    );
    let ast =
        crate::commands::ast::load_ast(&path, true).expect("--force must recover a partial AST");
    let rendered = crate::commands::ast::format_ast(&ast, false);
    assert!(
        rendered.contains("box") && rendered.contains("Ellipse"),
        "partial AST should retain statements on both sides of the error: {rendered}"
    );

    std::fs::remove_dir_all(dir).ok();
}

#[test]
fn audit_cli_parses_every_documented_flag() {
    use clap::Parser;

    let args = crate::Args::try_parse_from([
        "animatix",
        "audit",
        "demo.amx",
        "--format",
        "json",
        "--policy",
        "site",
        "--samples",
        "keyframes",
        "--max-frames",
        "12",
        "--render",
        "never",
        "--detail",
        "full",
        "--storyboard",
        "board.png",
        "--frames-dir",
        "frames",
        "--fail-on",
        "warning",
        "--brief",
        "--evidence",
        "evidence",
        "--set",
        "answer=42",
    ])
    .expect("audit arguments must parse");
    match args.command {
        crate::Commands::Audit { args } => {
            assert_eq!(args.input, PathBuf::from("demo.amx"));
            assert_eq!(args.format, crate::OutputFormat::Json);
            assert_eq!(args.policy, crate::review::Policy::Site);
            assert_eq!(args.samples, crate::review::SampleSpec::Keyframes);
            assert_eq!(args.max_frames, 12);
            assert_eq!(args.render, crate::review::RenderMode::Never);
            assert_eq!(args.detail, crate::review::Detail::Full);
            assert_eq!(args.storyboard, Some(PathBuf::from("board.png")));
            assert_eq!(args.frames_dir, Some(PathBuf::from("frames")));
            assert_eq!(args.fail_on, crate::review::FailOn::Warning);
            assert!(args.brief);
            assert_eq!(args.evidence, Some(PathBuf::from("evidence")));
            assert_eq!(args.set, vec![("answer".to_string(), "42".to_string())]);
        },
        other => panic!("expected audit command, got {other:?}"),
    }
}

#[test]
fn audit_cli_rejects_unknown_sample_mode() {
    use clap::Parser;

    assert!(
        crate::Args::try_parse_from(["animatix", "audit", "demo.amx", "--samples", "nope"])
            .is_err()
    );
}

#[test]
fn resource_origins_follow_component_definitions_and_literal_arguments() {
    let root =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../animatix/tests/fixtures/resource-origin");
    let root = root.canonicalize().unwrap();
    let (target, diagnostics) = crate::build::try_load_and_build(
        &root.join("main.amx"),
        &crate::extensions::CliExtensions::default(),
        &[],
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
