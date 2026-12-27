use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use eframe::egui;

use super::AnimatixApp;
use crate::app::GuiShell;
use crate::app::commands::{Command, DemoTab, ShellAction, ViewAction};

/// Named dialogs addressable from `--demo-script`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DemoDialog {
    Settings,
    Export,
    Shortcuts,
    CommandPalette,
    FindReplace,
    Close,
}

/// One parsed `--demo-script` instruction.
#[derive(Debug, Clone, PartialEq)]
pub enum DemoAction {
    Play,
    Pause,
    Scrub(f64),
    Tab(DemoTab),
    Dialog(DemoDialog),
    WaitFrames(u32),
    Screenshot(PathBuf),
    Quit,
}

/// Script step with an optional wall-clock timestamp (legacy `<seconds> <action>`).
#[derive(Debug, Clone, PartialEq)]
pub struct DemoStep {
    pub at_seconds: Option<f64>,
    pub action: DemoAction,
}

/// Parse a `--demo-script` source string into ordered steps.
///
/// Supports both frame-synchronized bare directives (`tab curves`, `dialog export`,
/// `wait_frames 2`, `screenshot out.png`, `scrub 0.5`, `play`, `pause`, `quit`) and
/// legacy elapsed-time lines (`<seconds> <action>`). Unknown or malformed lines log
/// a warning and are skipped so telemetry scripts degrade gracefully.
pub fn parse_demo_script(source: &str) -> Vec<DemoStep> {
    let mut steps = Vec::new();
    for (idx, raw_line) in source.lines().enumerate() {
        let line_no = idx + 1;
        let line = raw_line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let (at_seconds, action_str) = split_optional_timestamp(line);
        match parse_demo_action(action_str) {
            Ok(action) => steps.push(DemoStep { at_seconds, action }),
            Err(reason) => {
                tracing::warn!("demo script line {line_no}: {reason} ('{line}')");
            },
        }
    }
    steps
}

fn split_optional_timestamp(line: &str) -> (Option<f64>, &str) {
    let Some((head, rest)) = line.split_once(char::is_whitespace) else {
        return (None, line);
    };
    if is_known_keyword(head) {
        return (None, line);
    }
    match head.parse::<f64>() {
        Ok(seconds) if seconds.is_finite() && seconds >= 0.0 => (Some(seconds), rest.trim()),
        _ => (None, line),
    }
}

fn is_known_keyword(word: &str) -> bool {
    matches!(
        word,
        "play"
            | "pause"
            | "scrub"
            | "tab"
            | "dialog"
            | "wait_frames"
            | "screenshot"
            | "quit"
            | "exit"
    )
}

fn parse_demo_action(input: &str) -> Result<DemoAction, String> {
    let input = input.trim();
    match input {
        "play" => Ok(DemoAction::Play),
        "pause" => Ok(DemoAction::Pause),
        "quit" | "exit" => Ok(DemoAction::Quit),
        _ => {
            let Some((verb, arg)) = input.split_once(char::is_whitespace) else {
                return Err(format!("unknown action '{input}'"));
            };
            let arg = arg.trim();
            match verb {
                "scrub" => {
                    let t = arg
                        .parse::<f64>()
                        .ok()
                        .filter(|v| v.is_finite())
                        .ok_or_else(|| format!("bad scrub time '{arg}'"))?;
                    Ok(DemoAction::Scrub(t))
                },
                "tab" => parse_tab(arg).map(DemoAction::Tab),
                "dialog" => parse_dialog(arg).map(DemoAction::Dialog),
                "wait_frames" => {
                    let frames =
                        arg.parse::<u32>().map_err(|_| format!("bad wait_frames count '{arg}'"))?;
                    Ok(DemoAction::WaitFrames(frames))
                },
                "screenshot" => {
                    let unquoted = strip_matching_quotes(arg);
                    if unquoted.is_empty() {
                        return Err("screenshot requires an output path".to_string());
                    }
                    Ok(DemoAction::Screenshot(PathBuf::from(unquoted)))
                },
                _ => Err(format!("unknown action '{input}'")),
            }
        },
    }
}

fn parse_tab(name: &str) -> Result<DemoTab, String> {
    match name.to_ascii_lowercase().as_str() {
        "inspector" => Ok(DemoTab::Inspector),
        "code" | "write" | "editor" => Ok(DemoTab::Code),
        "curves" | "curve" => Ok(DemoTab::Curves),
        "storyboard" | "beats" => Ok(DemoTab::Storyboard),
        "timeline" => Ok(DemoTab::Timeline),
        "animate" | "preview" => Ok(DemoTab::Animate),
        _ => Err(format!(
            "unknown tab '{name}' (expected inspector|code|curves|storyboard|timeline|animate)"
        )),
    }
}

fn parse_dialog(name: &str) -> Result<DemoDialog, String> {
    match name.to_ascii_lowercase().as_str() {
        "settings" => Ok(DemoDialog::Settings),
        "export" => Ok(DemoDialog::Export),
        "shortcuts" => Ok(DemoDialog::Shortcuts),
        "command_palette" | "palette" => Ok(DemoDialog::CommandPalette),
        "find_replace" | "find" => Ok(DemoDialog::FindReplace),
        "close" | "none" => Ok(DemoDialog::Close),
        _ => Err(format!(
            "unknown dialog '{name}' (expected settings|export|shortcuts|command_palette|find_replace|close)"
        )),
    }
}

fn strip_matching_quotes(s: &str) -> &str {
    if s.len() >= 2
        && ((s.starts_with('"') && s.ends_with('"')) || (s.starts_with('\'') && s.ends_with('\'')))
    {
        &s[1..s.len() - 1]
    } else {
        s
    }
}

impl DemoAction {
    pub fn to_shell_action(&self) -> Option<ShellAction> {
        match self {
            Self::Play => Some(Command::SetPlaying(true).into()),
            Self::Pause => Some(Command::SetPlaying(false).into()),
            Self::Scrub(t) => Some(Command::ScrubTo(*t).into()),
            Self::Tab(tab) => Some(ViewAction::FocusTab(*tab).into()),
            Self::Dialog(DemoDialog::Settings) => Some(ViewAction::OpenSettings.into()),
            Self::Dialog(DemoDialog::Export) => Some(ViewAction::OpenExportDialog.into()),
            Self::Dialog(DemoDialog::Shortcuts) => Some(ViewAction::OpenShortcuts.into()),
            Self::Dialog(DemoDialog::CommandPalette) => Some(ViewAction::OpenCommandPalette.into()),
            Self::Dialog(DemoDialog::FindReplace) => Some(ViewAction::OpenFindReplace.into()),
            Self::Dialog(DemoDialog::Close) => Some(ViewAction::CloseDialogs.into()),
            Self::WaitFrames(_) | Self::Screenshot(_) | Self::Quit => None,
        }
    }
}

/// Deterministic per-frame driver for `--demo-script`, shared by live `AnimatixApp`
/// and headless `egui::Context::run_ui` tests.
pub(crate) struct DemoScriptDriver {
    steps: VecDeque<DemoStep>,
    started_at: Option<Instant>,
    wait_frames_remaining: u32,
    screenshot_in_flight: Option<Arc<AtomicBool>>,
    last_error: Arc<std::sync::Mutex<Option<String>>>,
}

impl DemoScriptDriver {
    pub fn from_source(source: &str) -> Self {
        Self {
            steps: VecDeque::from(parse_demo_script(source)),
            started_at: None,
            wait_frames_remaining: 0,
            screenshot_in_flight: None,
            last_error: Arc::new(std::sync::Mutex::new(None)),
        }
    }

    #[cfg(test)]
    pub fn last_error(&self) -> Option<String> {
        self.last_error.lock().ok().and_then(|g| g.clone())
    }

    pub fn from_path(path: &Path) -> Result<Self, String> {
        let source = std::fs::read_to_string(path)
            .map_err(|e| format!("cannot read {}: {e}", path.display()))?;
        Ok(Self::from_source(&source))
    }

    pub fn is_finished(&self) -> bool {
        self.steps.is_empty()
            && self.wait_frames_remaining == 0
            && self
                .screenshot_in_flight
                .as_ref()
                .is_none_or(|done| done.load(Ordering::Acquire))
    }

    fn poll_in_flight_screenshot(&mut self) -> bool {
        if let Some(done) = &self.screenshot_in_flight {
            if !done.load(Ordering::Acquire) {
                return true;
            }
            self.screenshot_in_flight = None;
        }
        false
    }

    /// Execute state-mutating steps before `GuiShell::ui` renders the frame.
    ///
    /// After mutating UI/playback state, waits two rendered frames by default before
    /// advancing to a `screenshot` or `quit` barrier so egui two-pass panel layouts
    /// converge before pixels are captured.
    pub fn step_pre_ui(&mut self, shell: &mut GuiShell, now: Instant) -> Option<Duration> {
        if self.poll_in_flight_screenshot() {
            return Some(Duration::ZERO);
        }
        // Let initial document loading and pending rebuilds finish before driving tabs/dialogs.
        if shell.pending_open.is_some() || shell.has_pending_rebuild() {
            return Some(Duration::from_millis(16));
        }
        let start = *self.started_at.get_or_insert(now);
        if self.wait_frames_remaining > 0 {
            return Some(Duration::ZERO);
        }

        let mut mutated_ui = false;
        while let Some(front) = self.steps.front() {
            if let Some(at_s) = front.at_seconds {
                let elapsed = now.saturating_duration_since(start).as_secs_f64();
                if elapsed + 1e-6 < at_s {
                    return Some(Duration::from_secs_f64((at_s - elapsed).max(0.0)));
                }
            }

            if matches!(front.action, DemoAction::Screenshot(_) | DemoAction::Quit) {
                if mutated_ui {
                    // `external_commands` drains during `GuiShell::ui` on this frame, then
                    // two subsequent frames let egui two-pass panel layouts settle completely.
                    self.wait_frames_remaining = 2;
                }
                return Some(Duration::ZERO);
            }

            let step = self.steps.pop_front().expect("checked front");
            match step.action {
                DemoAction::WaitFrames(frames) => {
                    if frames > 0 {
                        self.wait_frames_remaining = frames;
                        return Some(Duration::ZERO);
                    }
                },
                other => {
                    if let Some(shell_action) = other.to_shell_action() {
                        let sender = shell.external_command_sender();
                        let send_res = match shell_action {
                            ShellAction::Command(cmd) => sender.send_command(cmd),
                            other_action => sender.send_action(other_action),
                        };
                        if let Err(err) = send_res {
                            tracing::warn!("demo script enqueue failed: {err}");
                        }
                        mutated_ui = true;
                    }
                },
            }
        }
        None
    }

    /// Decrement frame barriers after `GuiShell::ui` has rendered, and pop the
    /// next ready post-UI barrier (`Screenshot` or `Quit`) if due on this frame.
    pub fn poll_post_ui_barrier(&mut self, now: Instant) -> Option<DemoAction> {
        if self.poll_in_flight_screenshot() {
            return None;
        }
        if self.wait_frames_remaining > 0 {
            self.wait_frames_remaining -= 1;
            return None;
        }
        let start = self.started_at?;
        let front = self.steps.front()?;
        if let Some(at_s) = front.at_seconds {
            let elapsed = now.saturating_duration_since(start).as_secs_f64();
            if elapsed + 1e-6 < at_s {
                return None;
            }
        }
        match front.action {
            DemoAction::Screenshot(_) | DemoAction::Quit => {
                self.steps.pop_front().map(|s| s.action)
            },
            _ => None,
        }
    }
}

impl AnimatixApp {
    pub(super) fn drive_demo_script_pre_ui(&mut self, ctx: &egui::Context) {
        let Some(driver) = self.demo_script.as_mut() else {
            return;
        };
        if let Some(delay) = driver.step_pre_ui(&mut self.shell, Instant::now()) {
            if delay.is_zero() {
                ctx.request_repaint();
            } else {
                ctx.request_repaint_after(delay);
            }
        }
    }

    pub(super) fn drive_demo_script_post_ui(&mut self, ctx: &egui::Context) {
        let Some(driver) = self.demo_script.as_mut() else {
            return;
        };
        if let Some(barrier) = driver.poll_post_ui_barrier(Instant::now()) {
            match barrier {
                DemoAction::Screenshot(path) => {
                    let done = Arc::new(AtomicBool::new(false));
                    driver.screenshot_in_flight = Some(Arc::clone(&done));
                    let err_slot = Arc::clone(&driver.last_error);
                    let callback_ctx = ctx.clone();
                    let pixels_per_point = ctx.pixels_per_point();
                    ctx.request_screenshot(move |image| {
                        let scaled = downscale_to_logical(&image, pixels_per_point);
                        match write_color_image_png(&scaled, &path) {
                            Ok(()) => {
                                tracing::info!("demo script screenshot saved to {}", path.display())
                            },
                            Err(err) => {
                                let msg = format!(
                                    "demo script screenshot {} failed: {err}",
                                    path.display()
                                );
                                tracing::error!("{msg}");
                                if let Ok(mut guard) = err_slot.lock() {
                                    *guard = Some(msg);
                                }
                            },
                        }
                        done.store(true, Ordering::Release);
                        callback_ctx.request_repaint();
                    });
                },
                DemoAction::Quit => {
                    ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                },
                _ => {},
            }
        }
        if !driver.is_finished() {
            ctx.request_repaint();
        }
    }
}

fn downscale_to_logical(image: &egui::ColorImage, pixels_per_point: f32) -> egui::ColorImage {
    let ppp = pixels_per_point.max(1.0);
    if (ppp - 1.0).abs() <= 1e-3 {
        return image.clone();
    }
    let [src_w, src_h] = image.size;
    let dst_w = ((src_w as f32 / ppp).round() as usize).max(1);
    let dst_h = ((src_h as f32 / ppp).round() as usize).max(1);
    let mut pixels = Vec::with_capacity(dst_w * dst_h);
    for y in 0..dst_h {
        let sy = ((y as f32 + 0.5) * ppp).floor() as usize;
        let sy = sy.min(src_h.saturating_sub(1));
        for x in 0..dst_w {
            let sx = ((x as f32 + 0.5) * ppp).floor() as usize;
            let sx = sx.min(src_w.saturating_sub(1));
            pixels.push(image.pixels[sy * src_w + sx]);
        }
    }
    egui::ColorImage {
        size: [dst_w, dst_h],
        source_size: egui::vec2(dst_w as f32, dst_h as f32),
        pixels,
    }
}

/// Write an `egui::ColorImage` as a lossless 8-bit RGBA PNG without requiring
/// optional screenshot crate features.
pub(crate) fn write_color_image_png(image: &egui::ColorImage, path: &Path) -> Result<(), String> {
    if let Some(parent) = path.parent()
        && !parent.as_os_str().is_empty()
    {
        std::fs::create_dir_all(parent).map_err(|e| format!("create dir: {e}"))?;
    }
    let [w, h] = image.size;
    let width = u32::try_from(w).map_err(|_| "image width overflow")?;
    let height = u32::try_from(h).map_err(|_| "image height overflow")?;
    if width == 0 || height == 0 {
        return Err("cannot write zero-sized PNG".to_string());
    }

    let mut raw_scanlines = Vec::with_capacity(h * (1 + w * 4));
    for row in 0..h {
        raw_scanlines.push(0u8); // Filter type 0 (None)
        for col in 0..w {
            raw_scanlines.extend_from_slice(&image.pixels[row * w + col].to_srgba_unmultiplied());
        }
    }

    let zlib_stream = encode_zlib_stored(&raw_scanlines);
    let mut png = Vec::with_capacity(64 + zlib_stream.len());
    png.extend_from_slice(b"\x89PNG\r\n\x1a\n");

    let mut ihdr = [0u8; 13];
    ihdr[0..4].copy_from_slice(&width.to_be_bytes());
    ihdr[4..8].copy_from_slice(&height.to_be_bytes());
    ihdr[8] = 8; // 8-bit channels
    ihdr[9] = 6; // RGBA truecolor + alpha
    write_png_chunk(&mut png, *b"IHDR", &ihdr);
    write_png_chunk(&mut png, *b"IDAT", &zlib_stream);
    write_png_chunk(&mut png, *b"IEND", &[]);

    std::fs::write(path, png).map_err(|e| format!("write png: {e}"))
}

fn encode_zlib_stored(data: &[u8]) -> Vec<u8> {
    let block_count = data.len().div_ceil(65_535).max(1);
    let mut out = Vec::with_capacity(2 + data.len() + block_count * 5 + 4);
    out.extend_from_slice(&[0x78, 0x01]); // CMF=deflate 32K window, FLG check bits
    let chunks: Vec<&[u8]> = if data.is_empty() {
        vec![&[]]
    } else {
        data.chunks(65_535).collect()
    };
    for (idx, chunk) in chunks.iter().enumerate() {
        let is_final = idx + 1 == chunks.len();
        out.push(u8::from(is_final));
        let len = chunk.len() as u16;
        out.extend_from_slice(&len.to_le_bytes());
        out.extend_from_slice(&(!len).to_le_bytes());
        out.extend_from_slice(chunk);
    }
    out.extend_from_slice(&adler32(data).to_be_bytes());
    out
}

fn write_png_chunk(out: &mut Vec<u8>, chunk_type: [u8; 4], data: &[u8]) {
    out.extend_from_slice(&(data.len() as u32).to_be_bytes());
    out.extend_from_slice(&chunk_type);
    out.extend_from_slice(data);
    let mut crc = 0xffff_ffffu32;
    for &byte in chunk_type.iter().chain(data.iter()) {
        crc ^= u32::from(byte);
        for _ in 0..8 {
            crc = if crc & 1 != 0 {
                (crc >> 1) ^ 0xedb8_8320
            } else {
                crc >> 1
            };
        }
    }
    out.extend_from_slice(&(!crc).to_be_bytes());
}

fn adler32(data: &[u8]) -> u32 {
    const MOD_ADLER: u32 = 65_521;
    let mut a = 1u32;
    let mut b = 0u32;
    for &byte in data {
        a = (a + u32::from(byte)) % MOD_ADLER;
        b = (b + a) % MOD_ADLER;
    }
    (b << 16) | a
}
