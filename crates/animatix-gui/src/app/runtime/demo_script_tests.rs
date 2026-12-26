use std::collections::HashMap;
use std::path::Path;
use std::time::{Duration, Instant};

use eframe::egui;

use super::demo_script::{
    DemoAction, DemoDialog, DemoScriptDriver, DemoStep, parse_demo_script, write_color_image_png,
};
use super::helpers::{install_theme, workbench_setup};
use crate::app::commands::DemoTab;
use crate::app::persistence::pane_visible;
use crate::app::test_support::TestTempDir;
use crate::app::{GuiShell, LayoutPreset, WorkspaceTab};

/// Zero-X11/Wayland software rasterizer for `egui::FullOutput` meshes so panel-level
/// `--demo-script` screenshot regressions run deterministically in `cargo test`.
struct HeadlessPanelHarness {
    ctx: egui::Context,
    textures: HashMap<egui::TextureId, egui::ColorImage>,
    size: [usize; 2],
    clock: Instant,
}

impl HeadlessPanelHarness {
    fn new(width: usize, height: usize) -> Self {
        let ctx = egui::Context::default();
        crate::fonts::install_fonts(&ctx);
        Self {
            ctx,
            textures: HashMap::new(),
            size: [width, height],
            clock: Instant::now(),
        }
    }

    fn apply_shell_theme(&self, shell: &GuiShell) {
        let setup = workbench_setup(
            &shell.ui_store.view,
            Some(true),
            #[cfg(feature = "theme-json")]
            None,
        );
        install_theme(&self.ctx, setup);
    }

    fn render_frame(&mut self, shell: &mut GuiShell) -> egui::ColorImage {
        crate::app::i18n::set_language(&self.ctx, shell.ui_store.view.language);
        self.apply_shell_theme(shell);
        shell.prepare_frame();

        let screen_rect = egui::Rect::from_min_size(
            egui::Pos2::ZERO,
            egui::vec2(self.size[0] as f32, self.size[1] as f32),
        );
        let output = self.ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(screen_rect),
                ..Default::default()
            },
            |ui| {
                shell.ui(ui, None);
            },
        );
        self.apply_textures_delta(output.textures_delta);
        let primitives = self.ctx.tessellate(output.shapes, output.pixels_per_point);
        assert!(
            !primitives.is_empty(),
            "headless GUI frame must produce non-empty tessellated primitives"
        );
        let bg = self.ctx.global_style().visuals.panel_fill;
        self.rasterize(&primitives, bg)
    }

    fn apply_textures_delta(&mut self, mut delta: egui::TexturesDelta) {
        for (&id, deltas) in &delta.set {
            for image_delta in deltas {
                let patch = match &image_delta.image {
                    egui::ImageData::Color(color) => (**color).clone(),
                };
                if let Some([ox, oy]) = image_delta.pos
                    && let Some(dest) = self.textures.get_mut(&id)
                {
                    let [pw, ph] = patch.size;
                    let [dw, dh] = dest.size;
                    for y in 0..ph {
                        if oy + y >= dh {
                            break;
                        }
                        for x in 0..pw {
                            if ox + x >= dw {
                                break;
                            }
                            dest.pixels[(oy + y) * dw + (ox + x)] = patch.pixels[y * pw + x];
                        }
                    }
                } else {
                    self.textures.insert(id, patch);
                }
            }
        }
        for id in &delta.free {
            self.textures.remove(id);
        }
        delta.clear();
    }

    fn rasterize(
        &self,
        primitives: &[egui::ClippedPrimitive],
        clear: egui::Color32,
    ) -> egui::ColorImage {
        let [w, h] = self.size;
        let mut fb = egui::ColorImage {
            size: [w, h],
            source_size: egui::vec2(w as f32, h as f32),
            pixels: vec![clear; w * h],
        };

        for clipped in primitives {
            let egui::epaint::Primitive::Mesh(mesh) = &clipped.primitive else {
                continue;
            };
            for v in &mesh.vertices {
                assert!(
                    v.pos.x.is_finite() && v.pos.y.is_finite(),
                    "non-finite vertex position in tessellated GUI mesh: {:?}",
                    v.pos
                );
                assert!(
                    v.uv.x.is_finite() && v.uv.y.is_finite(),
                    "non-finite vertex UV in tessellated GUI mesh: {:?}",
                    v.uv
                );
            }
            let clip_min_x =
                (clipped.clip_rect.min.x.floor() as isize).clamp(0, w as isize) as usize;
            let clip_min_y =
                (clipped.clip_rect.min.y.floor() as isize).clamp(0, h as isize) as usize;
            let clip_max_x =
                (clipped.clip_rect.max.x.ceil() as isize).clamp(0, w as isize) as usize;
            let clip_max_y =
                (clipped.clip_rect.max.y.ceil() as isize).clamp(0, h as isize) as usize;
            if clip_min_x >= clip_max_x || clip_min_y >= clip_max_y {
                continue;
            }
            let tex = self.textures.get(&mesh.texture_id);
            for tri in mesh.indices.as_chunks::<3>().0 {
                let v0 = &mesh.vertices[tri[0] as usize];
                let v1 = &mesh.vertices[tri[1] as usize];
                let v2 = &mesh.vertices[tri[2] as usize];
                rasterize_triangle(
                    &mut fb,
                    [clip_min_x, clip_min_y, clip_max_x, clip_max_y],
                    [v0, v1, v2],
                    tex,
                );
            }
        }
        fb
    }

    fn run_script(
        &mut self,
        shell: &mut GuiShell,
        driver: &mut DemoScriptDriver,
        max_frames: usize,
    ) {
        for _ in 0..max_frames {
            if driver.is_finished() {
                return;
            }
            self.clock += Duration::from_millis(16);
            let _ = driver.step_pre_ui(shell, self.clock);
            let frame_img = self.render_frame(shell);
            if let Some(barrier) = driver.poll_post_ui_barrier(self.clock) {
                match barrier {
                    DemoAction::Screenshot(path) => {
                        write_color_image_png(&frame_img, &path)
                            .expect("headless demo-script PNG write must succeed");
                    },
                    DemoAction::Quit => return,
                    _ => {},
                }
            }
        }
        panic!("demo script did not finish within {max_frames} headless frames");
    }
}

fn rasterize_triangle(
    fb: &mut egui::ColorImage,
    clip: [usize; 4],
    verts: [&egui::epaint::Vertex; 3],
    tex: Option<&egui::ColorImage>,
) {
    let [v0, v1, v2] = verts;
    let min_x = v0.pos.x.min(v1.pos.x).min(v2.pos.x).floor().max(clip[0] as f32) as usize;
    let min_y = v0.pos.y.min(v1.pos.y).min(v2.pos.y).floor().max(clip[1] as f32) as usize;
    let max_x = (v0.pos.x.max(v1.pos.x).max(v2.pos.x).ceil() as usize).min(clip[2]);
    let max_y = (v0.pos.y.max(v1.pos.y).max(v2.pos.y).ceil() as usize).min(clip[3]);
    if min_x >= max_x || min_y >= max_y {
        return;
    }

    let area = edge_fn(v0.pos, v1.pos, v2.pos);
    if area.abs() <= 1e-5 {
        return;
    }
    let inv_area = 1.0 / area;
    let fb_w = fb.size[0];

    for y in min_y..max_y {
        let py = y as f32 + 0.5;
        for x in min_x..max_x {
            let p = egui::pos2(x as f32 + 0.5, py);
            let w0 = edge_fn(v1.pos, v2.pos, p) * inv_area;
            let w1 = edge_fn(v2.pos, v0.pos, p) * inv_area;
            let w2 = 1.0 - w0 - w1;
            if w0 < 0.0 || w1 < 0.0 || w2 < 0.0 {
                continue;
            }
            let c0 = v0.color.to_array();
            let c1 = v1.color.to_array();
            let c2 = v2.color.to_array();
            let mut rgba = [0f32; 4];
            for ch in 0..4 {
                rgba[ch] = (c0[ch] as f32 * w0 + c1[ch] as f32 * w1 + c2[ch] as f32 * w2)
                    .clamp(0.0, 255.0);
            }
            if let Some(tex) = tex {
                let u = (v0.uv.x * w0 + v1.uv.x * w1 + v2.uv.x * w2).clamp(0.0, 1.0);
                let v = (v0.uv.y * w0 + v1.uv.y * w1 + v2.uv.y * w2).clamp(0.0, 1.0);
                let [tw, th] = tex.size;
                if tw > 0 && th > 0 {
                    let tx = ((u * tw as f32).floor() as usize).min(tw - 1);
                    let ty = ((v * th as f32).floor() as usize).min(th - 1);
                    let sample = tex.pixels[ty * tw + tx].to_array();
                    for ch in 0..4 {
                        rgba[ch] *= sample[ch] as f32 / 255.0;
                    }
                }
            }
            let src_a = (rgba[3] / 255.0).clamp(0.0, 1.0);
            if src_a <= 1.0 / 512.0 {
                continue;
            }
            let dst = fb.pixels[y * fb_w + x].to_array();
            let inv_a = 1.0 - src_a;
            fb.pixels[y * fb_w + x] = egui::Color32::from_rgba_premultiplied(
                (rgba[0] + dst[0] as f32 * inv_a).round().clamp(0.0, 255.0) as u8,
                (rgba[1] + dst[1] as f32 * inv_a).round().clamp(0.0, 255.0) as u8,
                (rgba[2] + dst[2] as f32 * inv_a).round().clamp(0.0, 255.0) as u8,
                (rgba[3] + dst[3] as f32 * inv_a).round().clamp(0.0, 255.0) as u8,
            );
        }
    }
}

fn edge_fn(a: egui::Pos2, b: egui::Pos2, c: egui::Pos2) -> f32 {
    (c.x - a.x) * (b.y - a.y) - (c.y - a.y) * (b.x - a.x)
}

fn inspect_png_header_and_hash(path: &Path) -> ([u32; 2], u64) {
    let bytes = std::fs::read(path).expect("saved screenshot PNG must exist");
    assert!(
        bytes.starts_with(b"\x89PNG\r\n\x1a\n"),
        "{} missing PNG signature",
        path.display()
    );
    assert_eq!(&bytes[12..16], b"IHDR");
    let width = u32::from_be_bytes(bytes[16..20].try_into().unwrap());
    let height = u32::from_be_bytes(bytes[20..24].try_into().unwrap());
    assert_eq!(bytes[24], 8, "expected 8-bit PNG");
    assert_eq!(bytes[25], 6, "expected RGBA PNG");
    assert_eq!(&bytes[bytes.len() - 8..bytes.len() - 4], b"IEND");

    let mut hash = 0xcbf2_9ce4_8422_2325u64;
    for &b in &bytes {
        hash ^= u64::from(b);
        hash = hash.wrapping_mul(0x0100_0000_01b3);
    }
    ([width, height], hash)
}

#[test]
fn demo_script_parser_supports_frame_synced_and_timestamped_grammars() {
    let script = r#"
        # Legacy timestamped telemetry directives
        0.0 scrub 0.25
        0.2 play
        0.5 pause

        # Frame-synchronized panel & dialog directives
        tab curves
        wait_frames 2
        screenshot "/tmp/panel curves.png"
        dialog export
        1.25 dialog close
        unknown_directive
        quit
    "#;
    let steps = parse_demo_script(script);
    assert_eq!(
        steps,
        vec![
            DemoStep {
                at_seconds: Some(0.0),
                action: DemoAction::Scrub(0.25),
            },
            DemoStep {
                at_seconds: Some(0.2),
                action: DemoAction::Play,
            },
            DemoStep {
                at_seconds: Some(0.5),
                action: DemoAction::Pause,
            },
            DemoStep {
                at_seconds: None,
                action: DemoAction::Tab(DemoTab::Curves),
            },
            DemoStep {
                at_seconds: None,
                action: DemoAction::WaitFrames(2),
            },
            DemoStep {
                at_seconds: None,
                action: DemoAction::Screenshot("/tmp/panel curves.png".into()),
            },
            DemoStep {
                at_seconds: None,
                action: DemoAction::Dialog(DemoDialog::Export),
            },
            DemoStep {
                at_seconds: Some(1.25),
                action: DemoAction::Dialog(DemoDialog::Close),
            },
            DemoStep {
                at_seconds: None,
                action: DemoAction::Quit,
            },
        ]
    );
}

#[test]
fn headless_demo_script_switches_panels_opens_dialogs_and_captures_distinct_screenshots() {
    let dir = TestTempDir::new("headless-demo-script-panels");
    let scene_path = dir.path().join("demo.amx");
    std::fs::write(
        &scene_path,
        r#"
#0s
hero: Circle, radius: 64, pos: (320, 240), color: #38bdf8

#1s
hero.pos = (720, 240) [1s, ease: quad_in_out]
hero.radius = 96 [1s, ease: quad_in_out]
"#,
    )
    .expect("write demo scene");

    let mut shell = GuiShell::load(scene_path, false);
    let reset_effects = shell.handle_action(crate::app::commands::ViewAction::ResetLayout.into());
    shell.apply_effects(reset_effects);
    // Verify idempotent play/pause and tab switching before running full screenshot script.
    let mut harness = HeadlessPanelHarness::new(1280, 800);
    let _ = harness.render_frame(&mut shell);

    let timeline_png = dir.path().join("01-timeline.png");
    let curves_png = dir.path().join("02-curves.png");
    let inspector_png = dir.path().join("03-inspector.png");
    let code_png = dir.path().join("04-code.png");
    let export_png = dir.path().join("05-export.png");
    let settings_png = dir.path().join("06-settings.png");
    let closed_png = dir.path().join("07-closed.png");

    let script = format!(
        r#"
play
play
pause
pause
scrub 0.5
tab timeline
screenshot "{timeline}"
tab curves
tab curves
screenshot "{curves}"
tab inspector
tab inspector
screenshot "{inspector}"
tab code
screenshot "{code}"
dialog export
screenshot "{export}"
dialog settings
screenshot "{settings}"
dialog close
tab animate
screenshot "{closed}"
quit
"#,
        timeline = timeline_png.display(),
        curves = curves_png.display(),
        inspector = inspector_png.display(),
        code = code_png.display(),
        export = export_png.display(),
        settings = settings_png.display(),
        closed = closed_png.display(),
    );

    let mut driver = DemoScriptDriver::from_source(&script);
    harness.run_script(&mut shell, &mut driver, 120);
    assert_eq!(driver.last_error(), None, "demo script screenshots must succeed cleanly");

    assert!(!shell.is_playing(), "idempotent pause must leave playback stopped");
    assert!(
        (shell.preview_store.preview.playback.current_time_s() - 0.5).abs() < 1e-6,
        "scrub 0.5 must position playhead at 0.5s"
    );
    assert!(!shell.modal_open(), "dialog close must dismiss all modals and settings");
    assert_eq!(shell.ui_store.view.layout_preset, LayoutPreset::Animate);
    assert!(pane_visible(&shell.ui_store.view.tree, WorkspaceTab::Timeline));

    let shots = [
        ("timeline", &timeline_png),
        ("curves", &curves_png),
        ("inspector", &inspector_png),
        ("code", &code_png),
        ("export", &export_png),
        ("settings", &settings_png),
        ("closed", &closed_png),
    ];
    let mut hashes = Vec::new();
    for (label, path) in shots {
        let (dims, hash) = inspect_png_header_and_hash(path);
        assert_eq!(dims, [1280, 800], "{label} PNG dimensions mismatch");
        verify_png_crc_deflate_and_adler32(path, 1280, 800);
        hashes.push((label, hash));
    }

    // Every distinct panel/dialog stage (timeline, curves, inspector, code, export, settings)
    // must render visibly different UI pixels.
    let distinct_stages = &hashes[..6];
    for i in 0..distinct_stages.len() {
        for j in (i + 1)..distinct_stages.len() {
            assert_ne!(
                distinct_stages[i].1, distinct_stages[j].1,
                "panel screenshots '{}' and '{}' produced identical pixels — tab/dialog switch did not take effect",
                distinct_stages[i].0, distinct_stages[j].0
            );
        }
    }
}

fn verify_png_crc_deflate_and_adler32(
    path: &std::path::Path,
    expected_w: usize,
    expected_h: usize,
) {
    let bytes = std::fs::read(path).expect("read PNG");
    assert_eq!(&bytes[..8], b"\x89PNG\r\n\x1a\n");
    let mut pos = 8usize;
    let mut idat = Vec::new();
    let mut saw_iend = false;
    while pos < bytes.len() {
        let len = u32::from_be_bytes(bytes[pos..pos + 4].try_into().unwrap()) as usize;
        let kind = &bytes[pos + 4..pos + 8];
        let payload = &bytes[pos + 8..pos + 8 + len];
        let stored_crc =
            u32::from_be_bytes(bytes[pos + 8 + len..pos + 12 + len].try_into().unwrap());
        let mut crc = 0xffff_ffff_u32;
        for &b in &bytes[pos + 4..pos + 8 + len] {
            crc ^= u32::from(b);
            for _ in 0..8 {
                crc = if (crc & 1) != 0 {
                    (crc >> 1) ^ 0xedb8_8320
                } else {
                    crc >> 1
                };
            }
        }
        assert_eq!(!crc, stored_crc, "PNG chunk {:?} CRC32 mismatch", std::str::from_utf8(kind));
        if kind == b"IDAT" {
            idat.extend_from_slice(payload);
        } else if kind == b"IEND" {
            saw_iend = true;
        }
        pos += 12 + len;
    }
    assert!(saw_iend && pos == bytes.len());
    assert!(idat.len() >= 6);
    assert_eq!(u16::from_be_bytes([idat[0], idat[1]]) % 31, 0, "zlib header FCHECK invalid");
    let mut zpos = 2usize;
    let mut inflated = Vec::new();
    loop {
        let hdr = idat[zpos];
        assert_eq!(hdr & 0b110, 0, "expected stored DEFLATE block");
        let blen = u16::from_le_bytes([idat[zpos + 1], idat[zpos + 2]]);
        let nlen = u16::from_le_bytes([idat[zpos + 3], idat[zpos + 4]]);
        assert_eq!(blen ^ nlen, 0xffff, "DEFLATE LEN/NLEN complement mismatch");
        zpos += 5;
        inflated.extend_from_slice(&idat[zpos..zpos + usize::from(blen)]);
        zpos += usize::from(blen);
        if (hdr & 1) != 0 {
            break;
        }
    }
    let stored_adler = u32::from_be_bytes(idat[zpos..zpos + 4].try_into().unwrap());
    assert_eq!(zpos + 4, idat.len());
    let (mut a, mut b) = (1u32, 0u32);
    for &byte in &inflated {
        a = (a + u32::from(byte)) % 65_521;
        b = (b + a) % 65_521;
    }
    assert_eq!((b << 16) | a, stored_adler, "zlib Adler-32 mismatch");
    assert_eq!(inflated.len(), expected_h * (1 + expected_w * 4));
}
