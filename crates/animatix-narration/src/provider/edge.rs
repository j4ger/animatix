//! Pure-Rust Microsoft Edge Read Aloud WebSocket TTS provider.
//!
//! Connects directly over TLS WebSocket (`tungstenite` + `rustls`), sends SSML
//! requesting 24 kHz mono MP3 audio with `WordBoundary` metadata, and decodes
//! the resulting MP3 stream to 24 kHz mono 16-bit PCM.

use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use serde::Deserialize;
use sha2::{Digest, Sha256};
use tungstenite::Message;
use tungstenite::client::IntoClientRequest;
use tungstenite::http::HeaderValue;
use uuid::Uuid;

use crate::error::{NarrationError, Result};
use crate::pcm::{format_signed_rate, normalize_audio_bytes};
use crate::provider::{
    ProviderCapabilities, SynthesisRequest, SynthesizedTake, TtsProvider, VoiceInfo,
};
use crate::timeline::TimedWord;

const TRUSTED_CLIENT_TOKEN: &str = "6A5AA1D4EAFF4E9FB37E23D68491D6F4";
const SEC_MS_GEC_VERSION: &str = "1-143.0.3650.75";
const WSS_BASE_URL: &str =
    "wss://speech.platform.bing.com/consumer/speech/synthesize/readaloud/edge/v1";
const VOICE_LIST_URL: &str = "https://speech.platform.bing.com/consumer/speech/voices/list?trustedclienttoken=6A5AA1D4EAFF4E9FB37E23D68491D6F4";
const EDGE_ORIGIN: &str = "chrome-extension://jdiccldimpdaibmpdkjnbmckianbfold";
const EDGE_USER_AGENT: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/143.0.0.0 Safari/537.36 Edg/143.0.0.0";

/// Windows FILETIME epoch offset (seconds between 1601-01-01 and 1970-01-01).
const WIN_EPOCH_SECS: u64 = 11_644_473_600;

/// Built-in Edge-TTS WebSocket provider with native word-boundary timestamps.
#[derive(Debug, Default)]
pub struct EdgeTtsProvider;

impl EdgeTtsProvider {
    pub fn new() -> Self {
        Self
    }
}

impl TtsProvider for EdgeTtsProvider {
    fn id(&self) -> &str {
        "edge-tts"
    }

    fn capabilities(&self) -> ProviderCapabilities {
        ProviderCapabilities {
            native_word_timestamps: true,
            supports_rate: true,
            requires_network: true,
        }
    }

    fn list_voices(&self) -> Result<Vec<VoiceInfo>> {
        let mut response = crate::http_agent()
            .get(VOICE_LIST_URL)
            .header("User-Agent", EDGE_USER_AGENT)
            .header("Accept", "application/json")
            .call()
            .map_err(|err| NarrationError::Http(format!("failed to list Edge voices: {err}")))?;
        let entries: Vec<EdgeVoiceEntry> = response
            .body_mut()
            .read_json()
            .map_err(|err| NarrationError::Http(format!("invalid Edge voice list JSON: {err}")))?;
        Ok(entries
            .into_iter()
            .map(|e| VoiceInfo {
                id: e.short_name,
                name: e.friendly_name.unwrap_or(e.name),
                locale: Some(e.locale),
                gender: e.gender,
            })
            .collect())
    }

    fn synthesize(&self, req: &SynthesisRequest, cancel: &AtomicBool) -> Result<SynthesizedTake> {
        if cancel.load(Ordering::Relaxed) {
            return Err(NarrationError::Cancelled);
        }
        let rate = format_signed_rate(&req.rate)?;
        let connection_id = Uuid::new_v4().simple().to_string();
        let request_id = Uuid::new_v4().simple().to_string();
        let sec_ms_gec = generate_sec_ms_gec();
        let url = format!(
            "{WSS_BASE_URL}?TrustedClientToken={TRUSTED_CLIENT_TOKEN}&Sec-MS-GEC={sec_ms_gec}&Sec-MS-GEC-Version={SEC_MS_GEC_VERSION}&ConnectionId={connection_id}"
        );

        let mut ws_req = url.into_client_request().map_err(|err| {
            NarrationError::WebSocket(format!("invalid Edge TTS request URL: {err}"))
        })?;
        let headers = ws_req.headers_mut();
        headers.insert("Origin", HeaderValue::from_static(EDGE_ORIGIN));
        headers.insert("User-Agent", HeaderValue::from_static(EDGE_USER_AGENT));
        headers.insert("Pragma", HeaderValue::from_static("no-cache"));
        headers.insert("Cache-Control", HeaderValue::from_static("no-cache"));
        headers.insert("Accept-Encoding", HeaderValue::from_static("gzip, deflate, br"));
        headers.insert("Accept-Language", HeaderValue::from_static("en-US,en;q=0.9"));

        let (mut socket, _) = tungstenite::connect(ws_req).map_err(|err| {
            NarrationError::WebSocket(format!("failed to connect to Edge TTS: {err}"))
        })?;
        match socket.get_ref() {
            tungstenite::stream::MaybeTlsStream::Plain(tcp) => {
                let _ = tcp.set_read_timeout(Some(Duration::from_secs(2)));
                let _ = tcp.set_write_timeout(Some(Duration::from_secs(15)));
            },
            tungstenite::stream::MaybeTlsStream::Rustls(tls) => {
                let _ = tls.get_ref().set_read_timeout(Some(Duration::from_secs(2)));
                let _ = tls.get_ref().set_write_timeout(Some(Duration::from_secs(15)));
            },
            _ => {},
        }

        let timestamp = rfc2822_utc_now();
        let config_msg = build_speech_config_message(&timestamp);
        socket
            .send(Message::Text(config_msg.into()))
            .map_err(|err| NarrationError::WebSocket(format!("failed sending config: {err}")))?;

        let ssml_msg = build_ssml_message(&request_id, &timestamp, &req.voice, &rate, &req.text);
        socket
            .send(Message::Text(ssml_msg.into()))
            .map_err(|err| NarrationError::WebSocket(format!("failed sending SSML: {err}")))?;

        const MAX_EDGE_AUDIO_BYTES: usize = 64 * 1024 * 1024;
        const EDGE_STREAM_TIMEOUT: Duration = Duration::from_secs(120);
        let deadline = Instant::now() + EDGE_STREAM_TIMEOUT;
        let mut audio_mp3 = Vec::new();
        let mut words = Vec::new();

        loop {
            if cancel.load(Ordering::Relaxed) {
                let _ = socket.close(None);
                return Err(NarrationError::Cancelled);
            }
            if Instant::now() >= deadline {
                let _ = socket.close(None);
                return Err(NarrationError::WebSocket("Edge TTS stream timed out".into()));
            }
            let message = match socket.read() {
                Ok(message) => message,
                Err(tungstenite::Error::Io(io_err))
                    if matches!(
                        io_err.kind(),
                        std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut
                    ) =>
                {
                    continue;
                },
                Err(err) => {
                    return Err(NarrationError::WebSocket(format!("Edge TTS stream error: {err}")));
                },
            };
            match message {
                Message::Binary(data) => {
                    if let Some(payload) = extract_audio_payload(&data) {
                        if audio_mp3.len().saturating_add(payload.len()) > MAX_EDGE_AUDIO_BYTES {
                            let _ = socket.close(None);
                            return Err(NarrationError::Provider(
                                "Edge TTS audio stream exceeded 64 MiB limit".into(),
                            ));
                        }
                        audio_mp3.extend_from_slice(payload);
                    }
                },
                Message::Text(text) => {
                    let s = text.as_str();
                    if let Some(turn_done) = parse_text_frame(s, &mut words)?
                        && turn_done
                    {
                        break;
                    }
                },
                Message::Close(_) => break,
                Message::Ping(payload) => {
                    let _ = socket.send(Message::Pong(payload));
                },
                Message::Pong(_) | Message::Frame(_) => {},
            }
        }

        let _ = socket.close(None);

        if audio_mp3.is_empty() {
            return Err(NarrationError::Provider("Edge TTS did not return audio".into()));
        }

        let pcm = normalize_audio_bytes(&audio_mp3, "mp3", req.ffmpeg_bin.as_deref(), None)?;
        Ok(SynthesizedTake {
            pcm,
            words: (!words.is_empty()).then_some(words),
        })
    }
}

/// Compute the `Sec-MS-GEC` anti-abuse hash required by Edge Read Aloud v1.
pub(crate) fn generate_sec_ms_gec() -> String {
    let unix_secs = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_secs();
    generate_sec_ms_gec_at(unix_secs)
}

pub(crate) fn generate_sec_ms_gec_at(unix_secs: u64) -> String {
    // Round down to nearest 5-minute (300 s) window in Windows FILETIME 100ns ticks.
    let win_secs = unix_secs + WIN_EPOCH_SECS;
    let rounded = win_secs - (win_secs % 300);
    let ticks = rounded * 10_000_000;
    let payload = format!("{ticks}{TRUSTED_CLIENT_TOKEN}");
    let digest = Sha256::digest(payload.as_bytes());
    format!("{digest:X}")
}

fn rfc2822_utc_now() -> String {
    let secs = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_secs();
    format_rfc2822_utc(secs)
}

/// Format a Unix UTC timestamp in the JavaScript `Date.toString()` UTC format expected by Edge TTS.
pub(crate) fn format_rfc2822_utc(unix_secs: u64) -> String {
    const WEEKDAYS: [&str; 7] = ["Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat"];
    const MONTHS: [&str; 12] = [
        "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
    ];
    let days = (unix_secs / 86_400) as i64;
    let rem = unix_secs % 86_400;
    let hour = rem / 3600;
    let min = (rem % 3600) / 60;
    let sec = rem % 60;

    // 1970-01-01 was a Thursday (index 4).
    let weekday = WEEKDAYS[((days + 4).rem_euclid(7)) as usize];

    // Howard Hinnant's civil-from-days algorithm (Gregorian calendar).
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = (z - era * 146_097) as u64;
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let mut year = (yoe as i64) + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    if month <= 2 {
        year += 1;
    }

    let month_name = MONTHS[(month - 1) as usize];
    format!(
        "{weekday} {month_name} {day:02} {year:04} {hour:02}:{min:02}:{sec:02} GMT+0000 (Coordinated Universal Time)"
    )
}

/// Derive a BCP-47 `xml:lang` attribute from an Edge voice name (e.g. `zh-CN-XiaoxiaoNeural` -> `zh-CN`).
pub(crate) fn ssml_lang_from_voice(voice: &str) -> String {
    let parts: Vec<&str> = voice.trim().split('-').collect();
    if parts.len() >= 2
        && (2..=3).contains(&parts[0].len())
        && parts[0].bytes().all(|b| b.is_ascii_alphabetic())
        && (2..=4).contains(&parts[1].len())
        && parts[1].bytes().all(|b| b.is_ascii_alphanumeric())
    {
        // Support language-Script-Region tags such as `sr-Latn-RS-NicholasNeural`.
        if parts.len() >= 4
            && parts[1].len() == 4
            && parts[2].len() == 2
            && parts[2].bytes().all(|b| b.is_ascii_alphabetic())
        {
            return format!("{}-{}-{}", parts[0], parts[1], parts[2]);
        }
        return format!("{}-{}", parts[0], parts[1]);
    }
    "en-US".into()
}

fn build_speech_config_message(timestamp: &str) -> String {
    format!(
        "X-Timestamp:{timestamp}\r\n\
         Content-Type:application/json; charset=utf-8\r\n\
         Path:speech.config\r\n\r\n\
         {{\"context\":{{\"synthesis\":{{\"audio\":{{\"metadataoptions\":{{\"sentenceBoundaryEnabled\":\"false\",\"wordBoundaryEnabled\":\"true\"}},\"outputFormat\":\"audio-24khz-48kbitrate-mono-mp3\"}}}}}}}}\r\n"
    )
}

/// Build the Edge SSML message with XML-escaped text.
pub(crate) fn build_ssml_message(
    request_id: &str,
    timestamp: &str,
    voice: &str,
    rate: &str,
    text: &str,
) -> String {
    let escaped_text = xml_escape(text);
    let escaped_voice = xml_escape(voice);
    let escaped_rate = xml_escape(rate);
    let lang = ssml_lang_from_voice(voice);
    let escaped_lang = xml_escape(&lang);
    let ssml = format!(
        "<speak version='1.0' xmlns='http://www.w3.org/2001/10/synthesis' xml:lang='{escaped_lang}'>\
         <voice name='{escaped_voice}'>\
         <prosody pitch='+0Hz' rate='{escaped_rate}' volume='+0%'>{escaped_text}</prosody>\
         </voice></speak>"
    );
    format!(
        "X-RequestId:{request_id}\r\n\
         Content-Type:application/ssml+xml\r\n\
         X-Timestamp:{timestamp}Z\r\n\
         Path:ssml\r\n\r\n\
         {ssml}"
    )
}

fn xml_escape(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for ch in input.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&apos;"),
            c if c.is_control() && !matches!(c, '\t' | '\n' | '\r') => {},
            c => out.push(c),
        }
    }
    out
}

/// Extract audio bytes from a binary Edge TTS WebSocket frame.
pub(crate) fn extract_audio_payload(data: &[u8]) -> Option<&[u8]> {
    if data.len() < 2 {
        return None;
    }
    let header_len = u16::from_be_bytes([data[0], data[1]]) as usize;
    let payload_start = 2 + header_len;
    if payload_start > data.len() {
        return None;
    }
    let header = std::str::from_utf8(&data[2..payload_start]).ok()?;
    if header.contains("Path:audio") {
        Some(&data[payload_start..])
    } else {
        None
    }
}

/// Parse an Edge TTS text frame (`Path:audio.metadata` or `Path:turn.end`).
/// Returns `Ok(Some(true))` when `Path:turn.end` is received.
pub(crate) fn parse_text_frame(frame: &str, words: &mut Vec<TimedWord>) -> Result<Option<bool>> {
    let Some((header, body)) = frame.split_once("\r\n\r\n") else {
        return Ok(None);
    };
    let path = header.lines().find_map(|line| line.strip_prefix("Path:")).map(str::trim);
    match path {
        Some("turn.end") => Ok(Some(true)),
        Some("audio.metadata") => {
            let meta: EdgeMetadataEnvelope = serde_json::from_str(body)?;
            for item in meta.metadata {
                if item.kind == "WordBoundary" {
                    let start = item.data.offset as f64 / 10_000_000.0;
                    let end =
                        item.data.offset.saturating_add(item.data.duration) as f64 / 10_000_000.0;
                    words.push(TimedWord {
                        word: item.data.text.text,
                        start,
                        end,
                        confidence: Some(1.0),
                    });
                }
            }
            Ok(Some(false))
        },
        _ => Ok(Some(false)),
    }
}

#[derive(Deserialize)]
struct EdgeMetadataEnvelope {
    #[serde(rename = "Metadata", default)]
    metadata: Vec<EdgeMetadataItem>,
}

#[derive(Deserialize)]
struct EdgeMetadataItem {
    #[serde(rename = "Type")]
    kind: String,
    #[serde(rename = "Data")]
    data: EdgeWordBoundaryData,
}

#[derive(Deserialize)]
struct EdgeWordBoundaryData {
    #[serde(rename = "Offset")]
    offset: u64,
    #[serde(rename = "Duration")]
    duration: u64,
    text: EdgeWordText,
}

#[derive(Deserialize)]
struct EdgeWordText {
    #[serde(rename = "Text")]
    text: String,
}

#[derive(Deserialize)]
struct EdgeVoiceEntry {
    #[serde(rename = "Name")]
    name: String,
    #[serde(rename = "ShortName")]
    short_name: String,
    #[serde(rename = "Locale")]
    locale: String,
    #[serde(rename = "Gender")]
    gender: Option<String>,
    #[serde(rename = "FriendlyName")]
    friendly_name: Option<String>,
}
