//! External command speech aligner fallback (zero bundled Python).
//!
//! Invokes a user-supplied executable with stdin JSON:
//! `{"audio": "/abs/audio.wav", "text": "...", "words": "/abs/words.json"}`
//! where `audio` is a 16 kHz mono 16-bit PCM WAV file and the executable writes
//! word boundaries to `words`.

use std::io::Write;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;
use std::time::Duration;

use serde::Serialize;

use crate::aligner::SpeechAligner;
use crate::error::{NarrationError, Result};
use crate::pcm::{ASR_SAMPLE_RATE, encode_wav_bytes, f32_to_i16, sha256_hex};
use crate::timeline::{Lexicon, TimedWord, parse_sidecar_words};

/// External executable speech aligner.
#[derive(Debug, Clone)]
pub struct CommandAligner {
    executable: String,
    args: Vec<String>,
    lexicon_path: Option<PathBuf>,
    aligner_id: String,
}

impl CommandAligner {
    pub fn new(executable: String, args: Vec<String>) -> Result<Self> {
        let executable = executable.trim().to_owned();
        if executable.is_empty() {
            return Err(NarrationError::InvalidInput(
                "command aligner requires an executable path".into(),
            ));
        }
        let hash = sha256_hex(format!("{executable}:{args:?}").as_bytes());
        Ok(Self {
            executable,
            args,
            lexicon_path: None,
            aligner_id: format!("command-aligner:{}", &hash[..16]),
        })
    }

    pub fn with_lexicon_path(mut self, lexicon_path: Option<PathBuf>) -> Self {
        self.lexicon_path = lexicon_path;
        self
    }
}

#[derive(Serialize)]
struct CommandAlignPayload<'a> {
    audio: String,
    text: &'a str,
    words: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    lexicon: Option<String>,
}

impl SpeechAligner for CommandAligner {
    fn id(&self) -> &str {
        &self.aligner_id
    }

    fn align(
        &self,
        pcm_16k: &[f32],
        script_text: &str,
        lexicon: &Lexicon,
        cancel: &AtomicBool,
    ) -> Result<Vec<TimedWord>> {
        if cancel.load(Ordering::Relaxed) {
            return Err(NarrationError::Cancelled);
        }
        let scratch = tempfile::tempdir()?;
        let audio_path = scratch.path().join("audio.wav");
        let words_path = scratch.path().join("words.json");
        let wav_bytes = encode_wav_bytes(&f32_to_i16(pcm_16k), ASR_SAMPLE_RATE)?;
        std::fs::write(&audio_path, wav_bytes)?;

        let payload = CommandAlignPayload {
            audio: audio_path.to_string_lossy().into_owned(),
            text: script_text,
            words: words_path.to_string_lossy().into_owned(),
            lexicon: self.lexicon_path.as_ref().map(|p| p.to_string_lossy().into_owned()),
        };
        let payload_bytes = serde_json::to_vec(&payload)?;

        let mut cmd = Command::new(&self.executable);
        cmd.args(&self.args)
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::piped());
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            cmd.creation_flags(0x08000000);
        }

        let mut child = cmd.spawn().map_err(|err| {
            NarrationError::Aligner(format!(
                "failed to launch command aligner '{}': {err}",
                self.executable
            ))
        })?;

        let stderr_handle = child.stderr.take().map(|mut err_pipe| {
            thread::spawn(move || {
                use std::io::Read;
                let mut buf = String::new();
                let _ = err_pipe.read_to_string(&mut buf);
                buf
            })
        });

        if let Some(mut stdin) = child.stdin.take()
            && let Err(err) = stdin.write_all(&payload_bytes)
        {
            drop(stdin);
            let _ = child.kill();
            let _ = child.wait();
            if let Some(handle) = stderr_handle {
                let _ = handle.join();
            }
            return Err(NarrationError::Aligner(format!("failed writing stdin to aligner: {err}")));
        }

        let status = loop {
            if cancel.load(Ordering::Relaxed) {
                let _ = child.kill();
                let _ = child.wait();
                if let Some(handle) = stderr_handle {
                    let _ = handle.join();
                }
                return Err(NarrationError::Cancelled);
            }
            match child.try_wait() {
                Ok(Some(status)) => break status,
                Ok(None) => thread::sleep(Duration::from_millis(25)),
                Err(err) => {
                    let _ = child.kill();
                    let _ = child.wait();
                    if let Some(handle) = stderr_handle {
                        let _ = handle.join();
                    }
                    return Err(err.into());
                },
            }
        };

        let stderr = stderr_handle.and_then(|handle| handle.join().ok()).unwrap_or_default();
        if !status.success() {
            let detail = stderr.trim();
            return Err(NarrationError::Aligner(format!(
                "command aligner exited with {status}{}",
                if detail.is_empty() {
                    String::new()
                } else {
                    format!(": {detail}")
                }
            )));
        }

        let raw_text = std::fs::read_to_string(&words_path)?;
        let raw_json: serde_json::Value = serde_json::from_str(&raw_text)?;
        let words = parse_sidecar_words(&raw_json)?;
        let duration = pcm_16k.len() as f64 / f64::from(ASR_SAMPLE_RATE);
        Ok(super::whisper_api::reconcile_words_with_lexicon(
            words,
            script_text,
            duration,
            lexicon,
        ))
    }
}
