//! External executable TTS provider following the documented stdin JSON protocol:
//! `{"text", "voice", "rate", "audio", "words"}`.
//!
//! Zero embedded scripts are bundled; the user supplies any executable.

use std::io::Write;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;
use std::time::Duration;

use serde::Serialize;

use crate::error::{NarrationError, Result};
use crate::pcm::{format_signed_rate, normalize_audio_file, sha256_hex};
use crate::provider::{
    ProviderCapabilities, SynthesisRequest, SynthesizedTake, TtsProvider, VoiceInfo,
};
use crate::timeline::parse_sidecar_words;

/// External command TTS provider.
#[derive(Debug, Clone)]
pub struct CommandTtsProvider {
    executable: String,
    args: Vec<String>,
    revision: String,
    working_dir: Option<PathBuf>,
    provider_id: String,
}

impl CommandTtsProvider {
    pub fn new(
        executable: String,
        args: Vec<String>,
        revision: String,
        working_dir: Option<PathBuf>,
    ) -> Result<Self> {
        let executable = executable.trim().to_owned();
        if executable.is_empty() {
            return Err(NarrationError::InvalidInput(
                "command TTS provider requires an executable path".into(),
            ));
        }
        let identity = serde_json::json!({
            "executable": executable,
            "args": args,
            "working_dir": working_dir.as_ref().map(|p| p.to_string_lossy().into_owned()),
        });
        let hash = sha256_hex(identity.to_string().as_bytes());
        let provider_id = format!("command:{}", &hash[..16]);
        Ok(Self {
            executable,
            args,
            revision,
            working_dir,
            provider_id,
        })
    }
}

#[derive(Serialize)]
struct CommandRequestPayload<'a> {
    text: &'a str,
    voice: &'a str,
    rate: &'a str,
    audio: String,
    words: String,
}

impl TtsProvider for CommandTtsProvider {
    fn id(&self) -> &str {
        &self.provider_id
    }

    fn revision(&self) -> &str {
        &self.revision
    }

    fn capabilities(&self) -> ProviderCapabilities {
        ProviderCapabilities {
            native_word_timestamps: true,
            supports_rate: true,
            requires_network: false,
        }
    }

    fn list_voices(&self) -> Result<Vec<VoiceInfo>> {
        Ok(Vec::new())
    }

    fn synthesize(&self, req: &SynthesisRequest, cancel: &AtomicBool) -> Result<SynthesizedTake> {
        if cancel.load(Ordering::Relaxed) {
            return Err(NarrationError::Cancelled);
        }
        let rate = format_signed_rate(&req.rate)?;
        let scratch = tempfile::tempdir()?;
        let audio_path = scratch.path().join("source.wav");
        let words_path = scratch.path().join("words.json");

        let payload = CommandRequestPayload {
            text: &req.text,
            voice: &req.voice,
            rate: &rate,
            audio: audio_path.to_string_lossy().into_owned(),
            words: words_path.to_string_lossy().into_owned(),
        };
        let payload_bytes = serde_json::to_vec(&payload)?;

        let mut cmd = Command::new(&self.executable);
        cmd.args(&self.args)
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::piped());
        if let Some(dir) = self.working_dir.as_ref().or(req.working_dir.as_ref()) {
            cmd.current_dir(dir);
        }
        configure_child(&mut cmd);

        let mut child = cmd.spawn().map_err(|err| {
            NarrationError::Provider(format!(
                "failed to launch command provider '{}': {err}",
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
            return Err(NarrationError::Provider(format!(
                "failed writing stdin to provider: {err}"
            )));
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
            return Err(NarrationError::Provider(format!(
                "command provider exited with {status}{}",
                if detail.is_empty() {
                    String::new()
                } else {
                    format!(": {detail}")
                }
            )));
        }

        let pcm = normalize_audio_file(&audio_path, req.ffmpeg_bin.as_deref(), None)?;
        let words = if words_path.is_file() {
            let raw_text = std::fs::read_to_string(&words_path)?;
            let raw_json: serde_json::Value = serde_json::from_str(&raw_text)?;
            Some(parse_sidecar_words(&raw_json)?)
        } else {
            None
        };

        Ok(SynthesizedTake { pcm, words })
    }
}

fn configure_child(_cmd: &mut Command) {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        _cmd.creation_flags(0x08000000); // CREATE_NO_WINDOW
    }
}
