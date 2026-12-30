use super::*;
use animatix_render::frame_sequence::FrameFormat;
use clap::{CommandFactory, Parser};

#[derive(Parser, Debug)]
struct RenderCli {
    #[command(flatten)]
    args: RenderArgs,
}

fn parse_render(args: &[&str]) -> RenderArgs {
    let mut argv = vec!["animatix"];
    argv.extend_from_slice(args);
    RenderCli::try_parse_from(argv).expect("CLI should parse render flags").args
}

#[test]
fn render_args_has_no_flag_collisions() {
    RenderCli::command().debug_assert();
}

#[test]
fn render_args_parses_target_canvas_encode_and_poster_flags() {
    let args = parse_render(&[
        "scene.amx",
        "-o",
        "out.mp4",
        "--format",
        "mp4",
        "--preset",
        "1080p60",
        "--scene",
        "intro",
        "--at",
        "1.5s",
        "--width",
        "1280",
        "--height",
        "720",
        "--scale",
        "2.0",
        "--fps",
        "30",
        "--duration",
        "4000ms",
        "--hold",
        "500ms",
        "--no-audio",
        "--no-subtitles",
        "-j",
        "4",
        "--codec",
        "libx264",
        "--encode-speed",
        "fast",
        "--incremental",
        "--cache-dir",
        "/tmp/amx-cache",
        "--dependency",
        "font.ttf",
        "--debug-bounds",
        "--grayscale",
        "--transparent",
        "--poster",
        "poster.png",
        "--poster-time",
        "2s",
    ]);
    assert_eq!(args.target.input, PathBuf::from("scene.amx"));
    assert_eq!(args.target.output, Some(PathBuf::from("out.mp4")));
    assert_eq!(args.target.format, Some(RenderFormat::Mp4));
    assert_eq!(args.target.preset, Some(CliExportPreset::P1080_60));
    assert_eq!(args.target.scene.as_deref(), Some("intro"));
    assert_eq!(args.target.at, Some(1.5));
    assert_eq!((args.canvas.width, args.canvas.height), (Some(1280), Some(720)));
    assert_eq!(args.canvas.scale, Some(2.0));
    assert_eq!(args.canvas.fps.map(fps_to_u32), Some(30));
    assert_eq!(args.canvas.duration, Some(4.0));
    assert_eq!(args.canvas.hold, HoldSpec::Seconds(0.5));
    assert!(args.encode.no_audio && args.encode.no_subtitles);
    assert!(matches!(args.encode.threads, export::MaxRenderThreads::Fixed(4)));
    assert_eq!(args.encode.codec, export::VideoCodec::Libx264);
    assert_eq!(args.encode.encode_speed, export::H264Preset::Fast);
    assert_eq!(args.encode.incremental, IncrementalMode::Always);
    assert_eq!(args.encode.cache_dir, Some(PathBuf::from("/tmp/amx-cache")));
    assert_eq!(args.encode.dependency, vec![PathBuf::from("font.ttf")]);
    assert!(args.encode.debug_bounds && args.encode.grayscale && args.encode.transparent);
    assert_eq!(args.poster.poster, Some(PathBuf::from("poster.png")));
    assert_eq!(args.poster.poster_time, Some(2.0));
}

#[test]
fn render_args_parses_incremental_never_embed_subtitles_and_frames() {
    let args = parse_render(&[
        "scene.amx",
        "--incremental=never",
        "--src-url",
        "https://example.com/s.amx",
        "--runtime-url",
        "https://example.com/amx-player.js",
        "--title",
        "Demo",
        "--gif",
        "demo.gif",
        "--no-auto-theme",
        "--no-cues",
        "--no-loop",
        "--no-bundle",
        "--track",
        "en",
        "--frame-format",
        "webp",
        "--start",
        "500ms",
        "--end",
        "3s",
        "--include-end",
        "--pattern",
        "shot_%04d.webp",
        "--resume",
        "--manifest",
    ]);
    assert_eq!(args.encode.incremental, IncrementalMode::Never);
    assert_eq!(args.embed.src_url.as_deref(), Some("https://example.com/s.amx"));
    assert_eq!(args.embed.sdk_url, "https://example.com/amx-player.js");
    assert_eq!(args.embed.title.as_deref(), Some("Demo"));
    assert_eq!(args.embed.gif.as_deref(), Some("demo.gif"));
    assert!(args.embed.no_auto_theme && args.embed.no_cues);
    assert!(args.embed.no_loop && args.embed.no_bundle);
    assert_eq!(args.subtitles.track.as_deref(), Some("en"));
    assert_eq!(args.frames.frame_format, FrameFormat::WebP);
    assert_eq!((args.frames.start, args.frames.end), (0.5, Some(3.0)));
    assert!(args.frames.include_end && args.frames.resume && args.frames.manifest);
    assert_eq!(args.frames.pattern, "shot_%04d.webp");
}
