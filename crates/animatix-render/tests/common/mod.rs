//! Fixtures shared by the renderer's unit and integration tests.

use animatix::timeline::Timeline;

/// Parse test source and require that parsing produced no diagnostics.
pub fn parse(source: &str) -> Vec<animatix_syntax::ast::Stmt> {
    let (ast, errors) = animatix_syntax::parser::parse_source(source);
    assert!(errors.is_empty(), "parse errors: {errors:?}");
    ast.expect("AST")
}

/// Build a fixture without asserting on build diagnostics.
pub fn build(source: &str) -> Timeline {
    Timeline::build_with_diagnostics(&parse(source), &std::collections::HashMap::new()).output
}

/// Build a fixture and require that it produced no diagnostics.
pub fn build_checked(source: &str) -> Timeline {
    let report =
        Timeline::build_with_diagnostics(&parse(source), &std::collections::HashMap::new());
    assert!(report.diagnostics.is_empty(), "diagnostics: {:?}", report.diagnostics);
    report.output
}

/// Minimal solid-rect scene parsed from source.
pub fn solid_rect_timeline() -> Timeline {
    let source = r#"
#0s
r: Rect, at: (50, 50), size: (100, 100), color: (1, 1, 1, 1)
"#;
    build_checked(source)
}

/// Whether GPU integration tests should force a software fallback adapter.
#[allow(dead_code)]
pub fn force_fallback_gpu() -> bool {
    std::env::var_os("ANIMATIX_TEST_FORCE_FALLBACK_GPU").is_some()
}

/// Request a headless wgpu device, queue, and adapter info for GPU tests.
///
/// Fallible — callers decide the skip policy via `skip_if_no_gpu`.
#[allow(dead_code)]
pub fn headless_device_with_info(
    label: &str,
    force_fallback_adapter: bool,
) -> Option<(wgpu::Device, wgpu::Queue, wgpu::AdapterInfo)> {
    pollster::block_on(async move {
        let instance = wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle());
        let adapter = instance
            .request_adapter(&wgpu::RequestAdapterOptions {
                power_preference: wgpu::PowerPreference::default(),
                compatible_surface: None,
                force_fallback_adapter,
                apply_limit_buckets: false,
            })
            .await
            .ok()?;
        let info = adapter.get_info();
        let limits = wgpu::Limits::default().using_resolution(adapter.limits());
        let (device, queue) = adapter
            .request_device(&wgpu::DeviceDescriptor {
                label: Some(label),
                required_features: wgpu::Features::empty(),
                required_limits: limits,
                memory_hints: Default::default(),
                ..Default::default()
            })
            .await
            .ok()?;
        Some((device, queue, info))
    })
}

/// Request a headless wgpu device and queue for GPU tests.
///
/// Fallible — callers decide the skip policy via `skip_if_no_gpu`.
#[allow(dead_code)]
pub fn headless_device(
    label: &str,
    force_fallback_adapter: bool,
) -> Option<(wgpu::Device, wgpu::Queue)> {
    headless_device_with_info(label, force_fallback_adapter)
        .map(|(device, queue, _)| (device, queue))
}
