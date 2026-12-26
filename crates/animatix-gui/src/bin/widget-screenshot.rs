//! Headless zero-X11/Wayland widget screenshot binary.
//!
//! Renders isolated theme-aware `eparts` surfaces through [`SoftwareRasterizer`]
//! and writes one PNG directly on CPU without opening a window or requiring
//! `DISPLAY`, `WAYLAND_DISPLAY`, or `xvfb-run`:
//!
//! ```bash
//! cargo run --features dev-screenshots --bin widget-screenshot -- \
//!   --widget overview --output /tmp/gui.png --theme light
//! ```

use std::path::PathBuf;

use animatix_gui::dev::SoftwareRasterizer;
use animatix_gui::dev::png::save_screenshot;
use animatix_gui::dev::screenshot_harness::{WIDGET_REGISTRY, install_theme, render_widget};
use eframe::egui;
use eparts::Theme;

struct Args {
    widget: String,
    output: PathBuf,
    width: u32,
    height: u32,
    list: bool,
    dark: bool,
}

fn parse_args() -> Args {
    let mut args = std::env::args().skip(1);
    let mut widget = String::new();
    let mut output = PathBuf::from("/tmp/animatix_screenshots/widget.png");
    let mut width = 520u32;
    let mut height = 320u32;
    let mut list = false;
    let mut dark = true;

    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--widget" | "-w" => widget = args.next().unwrap_or_default(),
            "--output" | "-o" => output = PathBuf::from(args.next().unwrap_or_default()),
            "--width" => width = args.next().and_then(|s| s.parse().ok()).unwrap_or(520),
            "--height" => height = args.next().and_then(|s| s.parse().ok()).unwrap_or(320),
            "--theme" => {
                let value = args.next().unwrap_or_default();
                dark = !matches!(value.as_str(), "light");
            },
            "--list" | "-l" => list = true,
            _ => {},
        }
    }

    Args {
        widget,
        output,
        width: width.max(1),
        height: height.max(1),
        list,
        dark,
    }
}

fn render_headless_widget(args: &Args) -> Result<(), String> {
    let ctx = egui::Context::default();
    animatix_gui::fonts::install_fonts(&ctx);
    let base_theme = if args.dark {
        Theme::dark()
    } else {
        Theme::light()
    };
    install_theme(&ctx, base_theme, args.dark);

    let screen_rect = egui::Rect::from_min_size(
        egui::Pos2::ZERO,
        egui::vec2(args.width as f32, args.height as f32),
    );
    let mut rasterizer = SoftwareRasterizer::new();

    // Run two UI passes so multi-pass egui layout/measurement settles identically to frame 2.
    let mut last_shapes = Vec::new();
    let mut last_ppp = 1.0_f32;
    for _ in 0..2 {
        let output = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(screen_rect),
                ..Default::default()
            },
            |ui| {
                let theme = eparts::theme(ui);
                egui::CentralPanel::default()
                    .frame(egui::Frame::new().fill(theme.palette.surface.base))
                    .show(ui, |ui| {
                        let content_rect = ui.available_rect_before_wrap().shrink(20.0);
                        ui.scope_builder(egui::UiBuilder::new().max_rect(content_rect), |ui| {
                            render_widget(ui, &args.widget, theme);
                        });
                    });
            },
        );
        rasterizer.apply_textures_delta(output.textures_delta);
        last_shapes = output.shapes;
        last_ppp = output.pixels_per_point;
    }

    let primitives = ctx.tessellate(last_shapes, last_ppp);
    let clear = ctx.global_style().visuals.panel_fill;
    let image =
        rasterizer.rasterize([args.width as usize, args.height as usize], &primitives, clear);
    save_screenshot(&image, last_ppp, &args.output)
}

fn main() {
    let args = parse_args();

    if args.list {
        println!("Available widgets:");
        for (id, desc) in WIDGET_REGISTRY {
            println!("  {:24} — {desc}", id);
        }
        return;
    }

    if args.widget.is_empty() {
        eprintln!(
            "Usage: widget-screenshot --widget <name> [--output <path>] [--width <px>] [--height <px>] [--theme dark|light]"
        );
        eprintln!("       widget-screenshot --list");
        std::process::exit(1);
    }

    match render_headless_widget(&args) {
        Ok(()) => println!("Screenshot saved to {}", args.output.display()),
        Err(err) => {
            eprintln!("Failed to save screenshot: {err}");
            std::process::exit(1);
        },
    }
}
