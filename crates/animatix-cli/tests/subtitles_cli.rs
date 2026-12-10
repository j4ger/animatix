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
    run(&[
        "narration",
        "subtitles",
        "scene.amx",
        "--track",
        "subs",
        "-o",
        "words.srt",
    ]);
    assert_eq!(
        fs::read_to_string(root.join("words.srt")).unwrap(),
        "1\n00:00:00,300 --> 00:00:02,000\nhello\n\n"
    );
    run(&["narration", "subtitles", "scene.amx", "-o", "words.vtt"]);
    assert_eq!(
        fs::read_to_string(root.join("words.vtt")).unwrap(),
        "WEBVTT\n\n00:00:00.300 --> 00:00:02.000\nhello\n\n"
    );
}

/// A short silent PCM16 mono WAV, enough to exercise audio mixing.
#[cfg(feature = "video")]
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

#[cfg(feature = "video")]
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
            "narration",
            "audio",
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
