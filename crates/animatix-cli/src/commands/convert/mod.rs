//! `animatix convert`: convert CAD meshes (`.stl`, `.step`, `.stp`) to `.glb`
//! with an optional `--emit-amx` scaffold using canonical `Space3D` + `Mesh3D` DSL.

pub mod amx;
pub mod glb;
pub mod step;
pub mod stl;

#[cfg(test)]
mod tests;

use std::path::{Component, Path, PathBuf};

use clap::Args;
use serde::Serialize;

pub use step::{BackendChoice, FreeCadBackend, OcpBackend, StepConverter};

/// Arguments for `animatix convert`.
#[derive(Args, Debug, Clone)]
#[command(after_help = "\
Examples:
  animatix convert bracket.stl
  animatix convert bracket.stl -o assets/bracket.glb --emit-amx
  animatix convert valve.step --tolerance 0.05 --unit-scale 100 --emit-amx scene.amx
  animatix convert housing.stp --backend ocp --json")]
pub struct ConvertArgs {
    /// Input CAD or mesh file (`.stl`, `.step`, `.stp`).
    #[arg(value_name = "INPUT")]
    pub input: PathBuf,

    /// Output `.glb` path (defaults to `<input_stem>.glb` next to `<input>`).
    #[arg(short, long, value_name = "OUTPUT_GLB")]
    pub output: Option<PathBuf>,

    /// Linear deflection tolerance in mm for STEP tessellation.
    #[arg(long, default_value_t = 0.1, value_name = "MM")]
    pub tolerance: f64,

    /// Uniform scale factor written into `--emit-amx` (`Mesh3D unit_scale`).
    #[arg(long, default_value_t = 1.0, value_name = "SCALE")]
    pub unit_scale: f64,

    /// Emit a ready-to-run `.amx` scaffold referencing the generated `.glb`.
    /// Defaults to `<output_stem>.amx` next to the output `.glb` when no path is given.
    #[arg(long, value_name = "PATH_AMX", num_args = 0..=1, default_missing_value = "")]
    pub emit_amx: Option<PathBuf>,

    /// STEP/STP tessellation backend (`auto`, `freecad`, `ocp`).
    #[arg(long, value_enum, default_value_t = BackendChoice::Auto)]
    pub backend: BackendChoice,

    /// Print structured JSON summary to stdout.
    #[arg(long)]
    pub json: bool,
}

/// A single named mesh part inside a converted assembly.
#[derive(Clone, Debug)]
pub struct ConvertedPart {
    pub name: String,
    pub positions: Vec<[f32; 3]>,
    pub normals: Vec<[f32; 3]>,
    pub indices: Vec<u32>,
    pub base_color: Option<[f32; 4]>,
    pub bounds_min: [f32; 3],
    pub bounds_max: [f32; 3],
}

/// A converted mesh assembly ready to be encoded as GLB 2.0.
#[derive(Clone, Debug)]
pub struct ConvertedAssembly {
    pub name: String,
    pub parts: Vec<ConvertedPart>,
    pub bounds_min: [f32; 3],
    pub bounds_max: [f32; 3],
}

impl ConvertedAssembly {
    pub fn from_parts(name: String, parts: Vec<ConvertedPart>) -> Result<Self, String> {
        if parts.is_empty() {
            return Err("converted assembly contains no parts".into());
        }
        let mut bounds_min = [f32::INFINITY; 3];
        let mut bounds_max = [f32::NEG_INFINITY; 3];
        for part in &parts {
            for axis in 0..3 {
                bounds_min[axis] = bounds_min[axis].min(part.bounds_min[axis]);
                bounds_max[axis] = bounds_max[axis].max(part.bounds_max[axis]);
            }
        }
        Ok(Self {
            name,
            parts,
            bounds_min,
            bounds_max,
        })
    }

    pub fn vertex_count(&self) -> usize {
        self.parts.iter().map(|p| p.positions.len()).sum()
    }

    pub fn triangle_count(&self) -> usize {
        self.parts.iter().map(|p| p.indices.len() / 3).sum()
    }
}

/// Compute axis-aligned `[min, max]` bounds over finite 3D positions.
pub fn compute_bounds(positions: &[[f32; 3]]) -> Result<([f32; 3], [f32; 3]), String> {
    if positions.is_empty() {
        return Err("cannot compute bounds of empty vertex list".into());
    }
    let mut min = [f32::INFINITY; 3];
    let mut max = [f32::NEG_INFINITY; 3];
    for p in positions {
        for axis in 0..3 {
            if !p[axis].is_finite() {
                return Err("geometry contains non-finite vertex coordinate".into());
            }
            min[axis] = min[axis].min(p[axis]);
            max[axis] = max[axis].max(p[axis]);
        }
    }
    Ok((min, max))
}

/// Machine-readable report returned by `convert_file`.
#[derive(Clone, Debug, Serialize)]
pub struct ConvertReport {
    pub input: String,
    pub output_glb: String,
    pub emitted_amx: Option<String>,
    pub backend: String,
    pub part_count: usize,
    pub vertex_count: usize,
    pub triangle_count: usize,
    pub bounds_min: [f32; 3],
    pub bounds_max: [f32; 3],
    pub bytes_written: usize,
}

fn has_parent_traversal(path: &Path) -> bool {
    // Reject explicit parent-directory traversal in relative output paths.
    !path.is_absolute() && path.components().any(|c| matches!(c, Component::ParentDir))
}

fn default_output_glb(input: &Path) -> PathBuf {
    input.with_extension("glb")
}

fn resolve_amx_path(emit_amx: &Path, output_glb: &Path) -> Result<PathBuf, String> {
    if emit_amx.as_os_str().is_empty() {
        Ok(output_glb.with_extension("amx"))
    } else {
        if has_parent_traversal(emit_amx) {
            return Err(format!(
                "refusing relative path traversal in --emit-amx path '{}'",
                emit_amx.display()
            ));
        }
        Ok(emit_amx.to_path_buf())
    }
}

fn write_atomic_bytes(path: &Path, bytes: &[u8]) -> Result<(), String> {
    if let Some(parent) = path.parent().filter(|p| !p.as_os_str().is_empty()) {
        std::fs::create_dir_all(parent)
            .map_err(|err| format!("failed to create directory '{}': {err}", parent.display()))?;
    }
    std::fs::write(path, bytes)
        .map_err(|err| format!("failed to write '{}': {err}", path.display()))
}

/// Convert an input `.stl`, `.step`, or `.stp` file into `.glb` (and optional `.amx`).
pub fn convert_file(args: &ConvertArgs) -> Result<ConvertReport, String> {
    if !args.tolerance.is_finite() || args.tolerance <= 0.0 {
        return Err(format!(
            "--tolerance must be a finite positive number (got {})",
            args.tolerance
        ));
    }
    if !args.unit_scale.is_finite() || args.unit_scale <= 0.0 {
        return Err(format!(
            "--unit-scale must be a finite positive number (got {})",
            args.unit_scale
        ));
    }
    let ext = args
        .input
        .extension()
        .and_then(|e| e.to_str())
        .map(|e| e.to_ascii_lowercase())
        .ok_or_else(|| {
            format!(
                "unsupported input '{}': expected .stl, .step, or .stp extension",
                args.input.display()
            )
        })?;
    if !matches!(ext.as_str(), "stl" | "step" | "stp") {
        return Err(format!(
            "unsupported input extension '.{ext}' for '{}': expected .stl, .step, or .stp",
            args.input.display()
        ));
    }

    let output_glb = match &args.output {
        Some(out) => {
            if has_parent_traversal(out) {
                return Err(format!(
                    "refusing relative path traversal in --output path '{}'",
                    out.display()
                ));
            }
            out.clone()
        },
        None => default_output_glb(&args.input),
    };
    let amx_path = match &args.emit_amx {
        Some(p) => Some(resolve_amx_path(p, &output_glb)?),
        None => None,
    };

    if !args.input.is_file() {
        return Err(format!("input file not found: '{}'", args.input.display()));
    }

    let stem = args.input.file_stem().and_then(|s| s.to_str()).unwrap_or("model");
    let (assembly, backend_name) = match ext.as_str() {
        "stl" => {
            let bytes = std::fs::read(&args.input)
                .map_err(|err| format!("failed to read '{}': {err}", args.input.display()))?;
            (stl::read_stl_bytes(&bytes, stem)?, "native-stl".to_string())
        },
        "step" | "stp" => {
            let backend = step::select_step_backend(args.backend)?;
            let name = backend.name().to_string();
            let asm = backend.convert(&args.input, args.tolerance)?;
            (asm, name)
        },
        _ => unreachable!(),
    };

    let glb_bytes = glb::write_glb(&assembly)?;
    write_atomic_bytes(&output_glb, &glb_bytes)?;

    let emitted_amx = if let Some(ref path) = amx_path {
        let scaffold = amx::emit_amx_scaffold(&assembly, &output_glb, path, args.unit_scale);
        write_atomic_bytes(path, scaffold.as_bytes())?;
        Some(path.display().to_string())
    } else {
        None
    };

    Ok(ConvertReport {
        input: args.input.display().to_string(),
        output_glb: output_glb.display().to_string(),
        emitted_amx,
        backend: backend_name,
        part_count: assembly.parts.len(),
        vertex_count: assembly.vertex_count(),
        triangle_count: assembly.triangle_count(),
        bounds_min: assembly.bounds_min,
        bounds_max: assembly.bounds_max,
        bytes_written: glb_bytes.len(),
    })
}

/// CLI entrypoint for `animatix convert`.
pub fn run(args: ConvertArgs) -> Result<(), String> {
    let report = convert_file(&args)?;
    if args.json {
        let json = serde_json::to_string_pretty(&report)
            .map_err(|err| format!("failed to serialize conversion report: {err}"))?;
        println!("{json}");
    } else {
        println!(
            "Converted {} -> {} ({} part(s), {} triangles, {} bytes, backend: {})",
            report.input,
            report.output_glb,
            report.part_count,
            report.triangle_count,
            report.bytes_written,
            report.backend
        );
        if let Some(amx) = report.emitted_amx {
            println!("Emitted AMX scaffold: {amx}");
        }
    }
    Ok(())
}
