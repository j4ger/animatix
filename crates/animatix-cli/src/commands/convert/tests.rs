use std::path::PathBuf;

use serde_json::Value;

use super::amx::sanitize_ident;
use super::step::{BackendChoice, missing_backend_message};
use super::{ConvertArgs, convert_file};

/// Build a synthetic binary STL for a unit cube `[0, 1]^3` (12 triangles).
fn synthetic_unit_cube_binary_stl() -> Vec<u8> {
    let p = [
        [0.0_f32, 0.0, 0.0],
        [1.0, 0.0, 0.0],
        [1.0, 1.0, 0.0],
        [0.0, 1.0, 0.0],
        [0.0, 0.0, 1.0],
        [1.0, 0.0, 1.0],
        [1.0, 1.0, 1.0],
        [0.0, 1.0, 1.0],
    ];
    let tris: &[(usize, usize, usize)] = &[
        (0, 2, 1),
        (0, 3, 2), // bottom
        (4, 5, 6),
        (4, 6, 7), // top
        (0, 1, 5),
        (0, 5, 4), // front
        (2, 3, 7),
        (2, 7, 6), // back
        (0, 4, 7),
        (0, 7, 3), // left
        (1, 2, 6),
        (1, 6, 5), // right
    ];
    let mut out = vec![0u8; 80]; // header
    out.extend_from_slice(&(tris.len() as u32).to_le_bytes());
    for &(a, b, c) in tris {
        // Deliberately write zero normal to exercise normal recomputation.
        for _ in 0..3 {
            out.extend_from_slice(&0.0_f32.to_le_bytes());
        }
        for idx in [a, b, c] {
            for coord in p[idx] {
                out.extend_from_slice(&coord.to_le_bytes());
            }
        }
        out.extend_from_slice(&0u16.to_le_bytes());
    }
    out
}

fn synthetic_ascii_stl_triangle() -> Vec<u8> {
    b"solid tri_part
  facet normal 0 0 1
    outer loop
      vertex 0 0 0
      vertex 10 0 0
      vertex 0 10 0
    endloop
  endfacet
endsolid tri_part
"
    .to_vec()
}

fn assert_valid_glb_structure(bytes: &[u8]) -> Value {
    assert!(bytes.len() >= 20, "GLB too short");
    assert_eq!(&bytes[0..4], b"glTF", "GLB magic mismatch");
    let version = u32::from_le_bytes([bytes[4], bytes[5], bytes[6], bytes[7]]);
    assert_eq!(version, 2, "GLB version must be 2");
    let total_len = u32::from_le_bytes([bytes[8], bytes[9], bytes[10], bytes[11]]) as usize;
    assert_eq!(total_len, bytes.len(), "GLB total length mismatch");
    assert_eq!(total_len % 4, 0, "GLB total length must be 4-byte aligned");

    let json_len = u32::from_le_bytes([bytes[12], bytes[13], bytes[14], bytes[15]]) as usize;
    let json_type = u32::from_le_bytes([bytes[16], bytes[17], bytes[18], bytes[19]]);
    assert_eq!(json_type, 0x4E4F_534A, "first chunk must be JSON");
    assert_eq!(json_len % 4, 0, "JSON chunk must be 4-byte aligned");
    let json_end = 20 + json_len;
    let doc: Value = serde_json::from_slice(&bytes[20..json_end]).expect("valid GLB JSON chunk");
    assert_eq!(doc["asset"]["version"], "2.0");
    assert!(doc["accessors"][0]["min"].is_array(), "POSITION accessor must have min");
    assert!(doc["accessors"][0]["max"].is_array(), "POSITION accessor must have max");

    let bin_len = u32::from_le_bytes([
        bytes[json_end],
        bytes[json_end + 1],
        bytes[json_end + 2],
        bytes[json_end + 3],
    ]) as usize;
    let bin_type = u32::from_le_bytes([
        bytes[json_end + 4],
        bytes[json_end + 5],
        bytes[json_end + 6],
        bytes[json_end + 7],
    ]);
    assert_eq!(bin_type, 0x004E_4942, "second chunk must be BIN");
    assert_eq!(bin_len % 4, 0, "BIN chunk must be 4-byte aligned");
    assert_eq!(json_end + 8 + bin_len, bytes.len(), "exact BIN chunk length");
    doc
}

#[test]
fn convert_binary_stl_to_glb_and_emit_valid_amx() {
    let dir = tempfile::tempdir().unwrap();
    let stl_path = dir.path().join("unit_cube.stl");
    std::fs::write(&stl_path, synthetic_unit_cube_binary_stl()).unwrap();

    let args = ConvertArgs {
        input: stl_path,
        output: Some(dir.path().join("unit_cube.glb")),
        tolerance: 0.1,
        unit_scale: 120.0,
        emit_amx: Some(PathBuf::new()),
        backend: BackendChoice::Auto,
        json: false,
    };
    let report = convert_file(&args).expect("conversion should succeed");
    assert_eq!(report.part_count, 1);
    assert_eq!(report.triangle_count, 12);
    assert_eq!(report.backend, "native-stl");

    let glb_path = dir.path().join("unit_cube.glb");
    let glb_bytes = std::fs::read(&glb_path).unwrap();
    let _doc = assert_valid_glb_structure(&glb_bytes);

    let amx_path = dir.path().join("unit_cube.amx");
    let amx_src = std::fs::read_to_string(&amx_path).unwrap();
    assert!(amx_src.contains("Mesh3D"), "scaffold must declare Mesh3D");
    assert!(amx_src.contains("Space3D"), "scaffold must declare Space3D");
    assert!(amx_src.contains("Anchor"), "scaffold must declare Anchor ports");

    // Verify both GLB loading through animatix's Mesh3D loader and AMX compilation.
    let (parsed, parse_errors) = animatix_syntax::parser::parse_source(&amx_src);
    assert!(
        parse_errors.is_empty(),
        "parse errors in emitted AMX: {parse_errors:?}\n{amx_src}"
    );
    let parsed = parsed.expect("emitted AMX should parse");
    let mut asset_cache = animatix_render::video_assets::native_asset_cache();
    std::sync::Arc::make_mut(&mut asset_cache).set_base_dirs(Some(dir.path()), None);
    let options = animatix::timeline::BuildOptions::default().with_asset_cache(asset_cache);
    let report = animatix::composition::BuildTarget::build_with_options(
        &parsed,
        &std::collections::HashMap::new(),
        Some(&amx_path),
        options,
    );
    let errors: Vec<_> = report.diagnostics.iter().filter(|d| d.is_error()).collect();
    assert!(errors.is_empty(), "emitted AMX had errors: {errors:?}\nsource:\n{amx_src}");
}

#[test]
fn convert_ascii_stl_works() {
    let dir = tempfile::tempdir().unwrap();
    let stl_path = dir.path().join("tri.stl");
    std::fs::write(&stl_path, synthetic_ascii_stl_triangle()).unwrap();
    let args = ConvertArgs {
        input: stl_path,
        output: None,
        tolerance: 0.1,
        unit_scale: 1.0,
        emit_amx: None,
        backend: BackendChoice::Auto,
        json: false,
    };
    let report = convert_file(&args).expect("ASCII STL conversion should succeed");
    assert_eq!(report.triangle_count, 1);
    let glb_bytes = std::fs::read(&report.output_glb).unwrap();
    let doc = assert_valid_glb_structure(&glb_bytes);
    assert_eq!(doc["nodes"][0]["name"], "tri_part");
}

#[test]
fn rejects_invalid_extension_and_params() {
    let dir = tempfile::tempdir().unwrap();
    let bad = dir.path().join("model.obj");
    std::fs::write(&bad, b"v 0 0 0").unwrap();
    let err = convert_file(&ConvertArgs {
        input: bad,
        output: None,
        tolerance: 0.1,
        unit_scale: 1.0,
        emit_amx: None,
        backend: BackendChoice::Auto,
        json: false,
    })
    .unwrap_err();
    assert!(err.contains("expected .stl, .step, or .stp"), "got: {err}");

    let stl = dir.path().join("ok.stl");
    std::fs::write(&stl, synthetic_ascii_stl_triangle()).unwrap();
    let err = convert_file(&ConvertArgs {
        input: stl,
        output: None,
        tolerance: 0.0,
        unit_scale: 1.0,
        emit_amx: None,
        backend: BackendChoice::Auto,
        json: false,
    })
    .unwrap_err();
    assert!(err.contains("--tolerance"), "got: {err}");
}

#[test]
fn emit_amx_into_nested_nonexistent_dir_uses_valid_relative_path() {
    let dir = tempfile::tempdir().unwrap();
    let stl_path = dir.path().join("cube.stl");
    std::fs::write(&stl_path, synthetic_unit_cube_binary_stl()).unwrap();

    let glb_out = dir.path().join("assets").join("cube.glb");
    let amx_out = dir.path().join("scenes").join("nested").join("cube.amx");
    let report = convert_file(&ConvertArgs {
        input: stl_path,
        output: Some(glb_out.clone()),
        tolerance: 0.1,
        unit_scale: 100.0,
        emit_amx: Some(amx_out.clone()),
        backend: BackendChoice::Auto,
        json: false,
    })
    .expect("conversion into nested new directories should succeed");
    assert_eq!(report.triangle_count, 12);

    let amx_src = std::fs::read_to_string(&amx_out).unwrap();
    assert!(
        amx_src.contains("source: \"../../assets/cube.glb\""),
        "expected relative path to assets/cube.glb, got:\n{amx_src}"
    );
    assert!(
        amx_src.contains("top_port: Anchor, at: (50, 50, 100)"),
        "expected CAD +Z-up top_port at (50, 50, 100), got:\n{amx_src}"
    );

    let (parsed, parse_errors) = animatix_syntax::parser::parse_source(&amx_src);
    assert!(parse_errors.is_empty(), "parse errors: {parse_errors:?}");
    let parsed = parsed.unwrap();
    let mut asset_cache = animatix_render::video_assets::native_asset_cache();
    std::sync::Arc::make_mut(&mut asset_cache).set_base_dirs(amx_out.parent(), None);
    let options = animatix::timeline::BuildOptions::default().with_asset_cache(asset_cache);
    let build = animatix::composition::BuildTarget::build_with_options(
        &parsed,
        &std::collections::HashMap::new(),
        Some(&amx_out),
        options,
    );
    let errors: Vec<_> = build.diagnostics.iter().filter(|d| d.is_error()).collect();
    assert!(errors.is_empty(), "emitted AMX had errors: {errors:?}\n{amx_src}");
}

#[test]
fn missing_step_backend_error_is_actionable() {
    let msg = missing_backend_message("no STEP backend found");
    assert!(msg.contains("freecadcmd"));
    assert!(msg.contains("cadquery-ocp"));
    assert!(msg.contains(".stl"));
}

#[test]
fn sanitize_ident_handles_digits_and_punctuation() {
    assert_eq!(sanitize_ident("123-Housing Part!", "part"), "part_123_housing_part");
    assert_eq!(sanitize_ident("Valve_Body", "part"), "valve_body");
    assert_eq!(sanitize_ident("!!!", "fallback"), "fallback");
}
