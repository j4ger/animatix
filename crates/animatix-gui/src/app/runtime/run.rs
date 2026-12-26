use super::*;

pub fn run_gui(path: Option<PathBuf>, perf_log_path: Option<PathBuf>, script: Option<PathBuf>) {
    // Open the optional JSONL perf sink before the event loop starts; a bad
    // path must not take the GUI down — log and continue without telemetry.
    let perf_log = perf_log_path.and_then(|p| {
        crate::app::perf_log::PerfLogSink::open(&p)
            .map_err(|e| tracing::error!("--perf-log: cannot open {}: {e}", p.display()))
            .ok()
    });
    let demo_script =
        script.and_then(|path| match demo_script::DemoScriptDriver::from_path(&path) {
            Ok(driver) => Some(driver),
            Err(error) => {
                tracing::error!("--demo-script: {error}");
                None
            },
        });
    let initial_source = match path {
        Some(p) => InitialLoadSource::Cli(resolve_cli_path(p)),
        None => match load_app_state() {
            Some(p) => InitialLoadSource::Recent(p),
            None => InitialLoadSource::Welcome,
        },
    };

    // Load persisted window geometry before constructing NativeOptions
    let persistence_path = persistence_path();
    let persistence = load_workspace_persistence(&persistence_path);
    let window_size = persistence.as_ref().and_then(|p| p.window_size);
    let window_maximized = persistence.as_ref().and_then(|p| p.window_maximized).unwrap_or(false);

    let mut viewport = egui::ViewportBuilder::default()
        .with_title("Animatix Studio")
        .with_app_id("io.github.j4ger.animatix")
        .with_inner_size(
            window_size
                .map(|[w, h]| egui::Vec2::new(w, h))
                .unwrap_or(egui::vec2(INITIAL_WINDOW_SIZE.0 as f32, INITIAL_WINDOW_SIZE.1 as f32)),
        )
        .with_maximized(window_maximized);

    // The desktop-file ID and window app ID must match for Linux shell grouping.
    // Embed the image so standalone binaries do not depend on their working directory.
    match eframe::icon_data::from_png_bytes(include_bytes!("../../../assets/icon.png")) {
        Ok(icon) => viewport = viewport.with_icon(icon),
        Err(error) => tracing::warn!("could not decode app icon: {error}"),
    }

    let options = eframe::NativeOptions {
        viewport,
        ..Default::default()
    };

    if let Err(e) = eframe::run_native(
        "Animatix",
        options,
        Box::new(move |cc| {
            let app = AnimatixApp::new(cc, initial_source, perf_log, demo_script)?;
            Ok(Box::new(app))
        }),
    ) {
        tracing::error!("Failed to run Animatix GUI: {e}");
        std::process::exit(1);
    }
}
