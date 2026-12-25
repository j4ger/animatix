use std::{fs, process::Command};

#[test]
fn export_and_correct_subtitles_without_a_renderer() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    fs::write(root.join("raw.json"), r#"{"segments":[{"id":7,"start":0.3,"end":2.75,"text":"helo","words":[{"word":"helo","start":0.3,"end":2.75}]}]}"#).unwrap();
    fs::write(
        root.join("edits.json"),
        r#"[{"id":7,"text":"hello","words":[{"index":0,"word":"hello","start_s":0.4}]}]"#,
    )
    .unwrap();
    let run = |args: &[&str]| {
        let output = Command::new(env!("CARGO_BIN_EXE_animatix"))
            .current_dir(root)
            .args(args)
            .output()
            .unwrap();
        assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
    };
    run(&[
        "narration",
        "normalize",
        "raw.json",
        "--edits",
        "edits.json",
        "-o",
        "words.speech.json",
    ]);
    let corrected: serde_json::Value =
        serde_json::from_str(&fs::read_to_string(root.join("words.speech.json")).unwrap()).unwrap();
    assert_eq!(corrected["segments"][0]["words"][0]["word"], "hello");
    assert_eq!(corrected["segments"][0]["words"][0]["start_s"], 0.4);

    fs::write(
        root.join("scene.amx"),
        r#"
config { duration: 2 }
#0s
subs: Captions, transcript: "words.speech.json"
"#,
    )
    .unwrap();
    run(&["render", "scene.amx", "--track", "subs", "-o", "words.srt"]);
    assert_eq!(
        fs::read_to_string(root.join("words.srt")).unwrap(),
        "1\n00:00:00,300 --> 00:00:02,000\nhello\n\n"
    );
    run(&["render", "scene.amx", "-o", "words.vtt"]);
    assert_eq!(
        fs::read_to_string(root.join("words.vtt")).unwrap(),
        "WEBVTT\n\n00:00:00.300 --> 00:00:02.000\nhello\n\n"
    );
}

/// A short silent PCM16 mono WAV, enough to exercise audio mixing.
fn write_silence_wav(path: &std::path::Path, seconds: f64) {
    let sample_rate = 8_000u32;
    let samples = (seconds * f64::from(sample_rate)) as u32;
    let data_len = samples * 2;
    let mut bytes = Vec::with_capacity(44 + data_len as usize);
    bytes.extend_from_slice(b"RIFF");
    bytes.extend_from_slice(&(36 + data_len).to_le_bytes());
    bytes.extend_from_slice(b"WAVEfmt ");
    bytes.extend_from_slice(&16u32.to_le_bytes());
    bytes.extend_from_slice(&1u16.to_le_bytes());
    bytes.extend_from_slice(&1u16.to_le_bytes());
    bytes.extend_from_slice(&sample_rate.to_le_bytes());
    bytes.extend_from_slice(&(sample_rate * 2).to_le_bytes());
    bytes.extend_from_slice(&2u16.to_le_bytes());
    bytes.extend_from_slice(&16u16.to_le_bytes());
    bytes.extend_from_slice(b"data");
    bytes.extend_from_slice(&data_len.to_le_bytes());
    bytes.resize(44 + data_len as usize, 0);
    std::fs::write(path, bytes).unwrap();
}

#[test]
fn narration_audio_mixes_only_the_audio_track() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    write_silence_wav(&root.join("voice.wav"), 0.5);
    fs::write(
        root.join("scene.amx"),
        r#"
config { duration: 1 }
voice: Audio, source: "voice.wav"
"#,
    )
    .unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_animatix"))
        .current_dir(root)
        .args([
            "--no-color",
            "render",
            "scene.amx",
            "--duration",
            "0.5",
            "-o",
        ])
        .arg(root.join("voice.m4a"))
        .output()
        .unwrap();
    assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
    let bytes = fs::read(root.join("voice.m4a")).unwrap();
    assert!(bytes.len() > 16, "the m4a should have an encoded payload");
    assert_eq!(&bytes[4..8], b"ftyp", "the output should be an MP4 container");
}

fn probe_streams(path: &std::path::Path) -> Option<serde_json::Value> {
    let probe = Command::new("ffprobe")
        .args([
            "-v",
            "error",
            "-show_streams",
            "-show_chapters",
            "-print_format",
            "json",
        ])
        .arg(path)
        .output()
        .ok()?;
    if !probe.status.success() {
        return None;
    }
    serde_json::from_slice(&probe.stdout).ok()
}

#[test]
fn selectable_audio_and_subtitle_tracks_across_m4a_html_mp4_webm_and_mov() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    write_silence_wav(&root.join("bgm.wav"), 1.0);
    write_silence_wav(&root.join("en.wav"), 0.5);
    write_silence_wav(&root.join("zh.wav"), 0.5);

    fs::write(
        root.join("multi.amx"),
        r#"
# PartA
config { canvas_size: (64, 36), duration: 0.4 }
bgm: Audio, source: "bgm.wav", volume: 0.2
en_a: Audio, source: "en.wav", language: "en"
zh_a: Audio, source: "zh.wav", language: "zh-CN"
#0s
box: Rect, size: (16, 16), color: red
subs_en: Captions, language: "en", opacity: 0 {
  c_en_1: Cue, start: 0s, end: 0.35s, text: "Hello Part A"
}
subs_zh: Captions, language: "zh-CN", opacity: 0 {
  c_zh_1: Cue, start: 0s, end: 0.35s, text: "你好 A"
}

# PartB
config { canvas_size: (64, 36), duration: 0.4 }
en_b: Audio, source: "en.wav", language: "en"
zh_b: Audio, source: "zh.wav", language: "zh-CN"
#0s
dot: Circle(10), color: blue
subs_en_2: Captions, language: "en", opacity: 0 {
  c_en_2: Cue, start: 0.05s, end: 0.35s, text: "Hello Part B"
}
subs_zh_2: Captions, language: "zh-CN", opacity: 0 {
  c_zh_2: Cue, start: 0.05s, end: 0.35s, text: "你好 B"
}
"#,
    )
    .unwrap();

    let run = |args: &[&str]| {
        let out = Command::new(env!("CARGO_BIN_EXE_animatix"))
            .current_dir(root)
            .arg("--no-color")
            .args(args)
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "args={args:?}\nstderr={}",
            String::from_utf8_lossy(&out.stderr)
        );
    };

    // 1. Sidecar VTT selection by language tag (`--track zh-CN`).
    run(&["render", "multi.amx", "--track", "zh-CN", "-o", "zh.vtt"]);
    let vtt = fs::read_to_string(root.join("zh.vtt")).unwrap();
    assert!(
        vtt.contains("你好 A") && vtt.contains("你好 B") && !vtt.contains("Hello"),
        "{vtt}"
    );

    // 2. HTML embed emits selectable subtitle picker unless `--no-subtitles` is passed.
    run(&["render", "multi.amx", "-o", "embed.html"]);
    let html = fs::read_to_string(root.join("embed.html")).unwrap();
    assert!(
        html.contains("id=\"amx-subtitle-select\""),
        "expected subtitle picker in HTML embed"
    );
    assert!(html.contains("Hello Part A") && html.contains("你好 B"));

    run(&[
        "render",
        "multi.amx",
        "--no-subtitles",
        "-o",
        "embed_nosubs.html",
    ]);
    let html_nosubs = fs::read_to_string(root.join("embed_nosubs.html")).unwrap();
    assert!(
        !html_nosubs.contains("id=\"amx-subtitle-select\""),
        "--no-subtitles should omit HTML subtitle picker"
    );

    // 3. Multi-language `.m4a` mixes separate `eng` and `zho` AAC streams with shared BGM.
    run(&["render", "multi.amx", "-o", "tracks.m4a"]);
    if let Some(probed_m4a) = probe_streams(&root.join("tracks.m4a")) {
        let streams = probed_m4a["streams"].as_array().unwrap();
        let audio: Vec<_> = streams.iter().filter(|s| s["codec_type"] == "audio").collect();
        assert_eq!(audio.len(), 2, "{probed_m4a}");
        assert_eq!(audio[0]["tags"]["language"], "eng");
        assert_eq!(audio[0]["disposition"]["default"], 1);
        assert_eq!(audio[1]["tags"]["language"], "zho");
        assert_eq!(audio[1]["disposition"]["default"], 0);
    }

    // 4. Full video container muxing (single-pass MP4, `--no-subtitles`, incremental MP4, WebM, transparent MOV).
    if animatix_render::offscreen::OffscreenRenderer::new().is_err() {
        eprintln!("skipping GPU video container track mux assertions: no GPU adapter");
        return;
    }

    run(&[
        "render",
        "multi.amx",
        "--incremental=never",
        "--width",
        "64",
        "--height",
        "36",
        "--fps",
        "10",
        "-o",
        "single.mp4",
    ]);
    if let Some(probed) = probe_streams(&root.join("single.mp4")) {
        let streams = probed["streams"].as_array().unwrap();
        let audio: Vec<_> = streams.iter().filter(|s| s["codec_type"] == "audio").collect();
        let subs: Vec<_> = streams.iter().filter(|s| s["codec_type"] == "subtitle").collect();
        assert_eq!(audio.len(), 2, "single.mp4 audio: {probed}");
        assert_eq!(subs.len(), 2, "single.mp4 subs: {probed}");
        assert_eq!(subs[0]["codec_name"], "mov_text");
        assert_eq!(subs[0]["tags"]["language"], "eng");
        assert_eq!(subs[1]["tags"]["language"], "zho");
    }

    run(&[
        "render",
        "multi.amx",
        "--incremental=never",
        "--no-subtitles",
        "--width",
        "64",
        "--height",
        "36",
        "--fps",
        "10",
        "-o",
        "nosubs.mp4",
    ]);
    if let Some(probed) = probe_streams(&root.join("nosubs.mp4")) {
        let streams = probed["streams"].as_array().unwrap();
        let subs_count = streams.iter().filter(|s| s["codec_type"] == "subtitle").count();
        let audio_count = streams.iter().filter(|s| s["codec_type"] == "audio").count();
        assert_eq!(subs_count, 0, "--no-subtitles must omit soft subtitle streams");
        assert_eq!(audio_count, 2, "--no-subtitles must preserve multi-audio streams");
    }

    run(&[
        "render",
        "multi.amx",
        "--incremental=always",
        "--width",
        "64",
        "--height",
        "36",
        "--fps",
        "10",
        "-o",
        "inc.mp4",
    ]);
    if let Some(probed) = probe_streams(&root.join("inc.mp4")) {
        let streams = probed["streams"].as_array().unwrap();
        let audio: Vec<_> = streams.iter().filter(|s| s["codec_type"] == "audio").collect();
        let subs: Vec<_> = streams.iter().filter(|s| s["codec_type"] == "subtitle").collect();
        let chapters = probed["chapters"].as_array().unwrap();
        assert_eq!(audio.len(), 2, "inc.mp4 audio: {probed}");
        assert_eq!(subs.len(), 2, "inc.mp4 subs: {probed}");
        assert_eq!(chapters.len(), 2, "inc.mp4 chapters: {probed}");
    }

    run(&[
        "render",
        "multi.amx",
        "--width",
        "64",
        "--height",
        "36",
        "--fps",
        "10",
        "-o",
        "multi.webm",
    ]);
    if let Some(probed) = probe_streams(&root.join("multi.webm")) {
        let streams = probed["streams"].as_array().unwrap();
        let audio: Vec<_> = streams.iter().filter(|s| s["codec_type"] == "audio").collect();
        let subs: Vec<_> = streams.iter().filter(|s| s["codec_type"] == "subtitle").collect();
        assert_eq!(audio.len(), 2, "multi.webm audio: {probed}");
        assert_eq!(subs.len(), 2, "multi.webm subs: {probed}");
        assert_eq!(subs[0]["codec_name"], "webvtt");
    }

    run(&[
        "render",
        "multi.amx",
        "--transparent",
        "--width",
        "64",
        "--height",
        "36",
        "--fps",
        "10",
        "-o",
        "alpha.mov",
    ]);
    if let Some(probed) = probe_streams(&root.join("alpha.mov")) {
        let streams = probed["streams"].as_array().unwrap();
        let video = streams.iter().find(|s| s["codec_type"] == "video").unwrap();
        let audio: Vec<_> = streams.iter().filter(|s| s["codec_type"] == "audio").collect();
        let subs: Vec<_> = streams.iter().filter(|s| s["codec_type"] == "subtitle").collect();
        assert_eq!(video["codec_name"], "prores");
        assert_eq!(audio.len(), 2, "alpha.mov audio: {probed}");
        assert_eq!(subs.len(), 2, "alpha.mov subs: {probed}");
        assert_eq!(subs[0]["codec_name"], "mov_text");
    }
}
