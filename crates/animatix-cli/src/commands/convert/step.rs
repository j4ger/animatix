//! Pluggable STEP / STP conversion backends (`FreeCadBackend`, `OcpBackend`).
//!
//! No B-Rep crates are linked into `animatix` or `animatix-cli`. External
//! tessellation tools are discovered on `PATH` at runtime, and the
//! `StepConverter` trait allows a future pure-Rust `cad-step` backend to plug
//! in cleanly with zero CLI API changes.

use std::path::{Path, PathBuf};
use std::process::Command;

use clap::ValueEnum;
use serde::Deserialize;

use super::stl::read_stl_bytes;
use super::{ConvertedAssembly, ConvertedPart};

/// Backend selection for `.step` / `.stp` conversion.
#[derive(ValueEnum, Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum BackendChoice {
    /// Try `freecadcmd` first, then `python3` with `OCP` / `cadquery`.
    #[default]
    Auto,
    /// Use FreeCAD headless CLI (`freecadcmd`).
    Freecad,
    /// Use Python 3 with `OCP` / `cadquery-ocp`.
    Ocp,
}

impl BackendChoice {
    pub const fn label(self) -> &'static str {
        match self {
            Self::Auto => "auto",
            Self::Freecad => "freecad",
            Self::Ocp => "ocp",
        }
    }
}

/// Pluggable converter trait for STEP/STP CAD assemblies.
pub trait StepConverter {
    fn name(&self) -> &'static str;
    fn is_available(&self) -> bool;
    fn convert(&self, input: &Path, tolerance: f64) -> Result<ConvertedAssembly, String>;
}

#[derive(Deserialize)]
struct ManifestPart {
    name: String,
    stl: String,
    #[serde(default)]
    color: Option<[f32; 4]>,
}

fn find_on_path(binary: &str) -> Option<PathBuf> {
    let path_var = std::env::var_os("PATH")?;
    for dir in std::env::split_paths(&path_var) {
        let candidate = dir.join(binary);
        if candidate.is_file() {
            return Some(candidate);
        }
        #[cfg(windows)]
        {
            let with_exe = dir.join(format!("{binary}.exe"));
            if with_exe.is_file() {
                return Some(with_exe);
            }
        }
    }
    None
}

fn load_manifest_assembly(
    manifest_dir: &Path,
    default_name: &str,
) -> Result<ConvertedAssembly, String> {
    let manifest_path = manifest_dir.join("manifest.json");
    let raw = std::fs::read_to_string(&manifest_path)
        .map_err(|err| format!("backend did not produce manifest.json: {err}"))?;
    let entries: Vec<ManifestPart> = serde_json::from_str(&raw)
        .map_err(|err| format!("invalid manifest.json from STEP backend: {err}"))?;
    if entries.is_empty() {
        return Err("STEP backend produced zero mesh parts".into());
    }
    let mut parts: Vec<ConvertedPart> = Vec::with_capacity(entries.len());
    for entry in entries {
        let stl_rel = Path::new(&entry.stl);
        let mut comps = stl_rel.components();
        let is_single_normal =
            matches!((comps.next(), comps.next()), (Some(std::path::Component::Normal(_)), None));
        if !is_single_normal {
            return Err(format!(
                "invalid STL filename '{}' in STEP backend manifest.json",
                entry.stl
            ));
        }
        let stl_path = manifest_dir.join(stl_rel);
        let stl_bytes = std::fs::read(&stl_path)
            .map_err(|err| format!("failed to read exported part '{}': {err}", entry.stl))?;
        let mut asm = read_stl_bytes(&stl_bytes, &entry.name)?;
        if let Some(mut part) = asm.parts.pop() {
            part.name = entry.name;
            if entry.color.is_some() {
                part.base_color = entry.color;
            }
            parts.push(part);
        }
    }
    ConvertedAssembly::from_parts(default_name.to_string(), parts)
}

const FREECAD_SCRIPT: &str = r#"
import json, os, re, sys
import FreeCAD, Part, MeshPart

step_path = os.environ["AMX_STEP_INPUT"]
out_dir = os.environ["AMX_STEP_OUTDIR"]
tol = float(os.environ.get("AMX_STEP_TOLERANCE", "0.1"))

shape = Part.Shape()
shape.read(step_path)
solids = shape.Solids if shape.Solids else [shape]
manifest = []
for idx, solid in enumerate(solids):
    name = f"part_{idx}"
    mesh = MeshPart.meshFromShape(Shape=solid, LinearDeflection=tol, AngularDeflection=0.35, Relative=False)
    stl_name = f"part_{idx}.stl"
    mesh.write(os.path.join(out_dir, stl_name))
    manifest.append({"name": name, "stl": stl_name})

with open(os.path.join(out_dir, "manifest.json"), "w", encoding="utf-8") as fh:
    json.dump(manifest, fh)
"#;

const OCP_SCRIPT: &str = r#"
import json, os, sys
from OCP.STEPControl import STEPControl_Reader
from OCP.IFSelect import IFSelect_RetDone
from OCP.TopExp import TopExp_Explorer
from OCP.TopAbs import TopAbs_SOLID
from OCP.BRepMesh import BRepMesh_IncrementalMesh
from OCP.StlAPI import StlAPI_Writer

step_path = os.environ["AMX_STEP_INPUT"]
out_dir = os.environ["AMX_STEP_OUTDIR"]
tol = float(os.environ.get("AMX_STEP_TOLERANCE", "0.1"))

reader = STEPControl_Reader()
status = reader.ReadFile(step_path)
if status != IFSelect_RetDone:
    sys.stderr.write(f"Failed to read STEP file: {step_path}\n")
    sys.exit(2)
reader.TransferRoots()
shape = reader.OneShape()
BRepMesh_IncrementalMesh(shape, tol, False, 0.35, True)

writer = StlAPI_Writer()
exp = TopExp_Explorer(shape, TopAbs_SOLID)
manifest = []
idx = 0
while exp.More():
    solid = exp.Current()
    stl_name = f"part_{idx}.stl"
    writer.Write(solid, os.path.join(out_dir, stl_name))
    manifest.append({"name": f"part_{idx}", "stl": stl_name})
    idx += 1
    exp.Next()

if not manifest:
    stl_name = "part_0.stl"
    writer.Write(shape, os.path.join(out_dir, stl_name))
    manifest.append({"name": "part_0", "stl": stl_name})

with open(os.path.join(out_dir, "manifest.json"), "w", encoding="utf-8") as fh:
    json.dump(manifest, fh)
"#;

/// FreeCAD headless backend (`freecadcmd`).
pub struct FreeCadBackend;

impl StepConverter for FreeCadBackend {
    fn name(&self) -> &'static str {
        "freecad"
    }

    fn is_available(&self) -> bool {
        find_on_path("freecadcmd").is_some()
    }

    fn convert(&self, input: &Path, tolerance: f64) -> Result<ConvertedAssembly, String> {
        let exe = find_on_path("freecadcmd")
            .ok_or("FreeCAD backend unavailable: `freecadcmd` not found on PATH")?;
        let tmp = tempfile::tempdir()
            .map_err(|err| format!("failed to create temp directory for FreeCAD export: {err}"))?;
        let script_path = tmp.path().join("convert_step.py");
        std::fs::write(&script_path, FREECAD_SCRIPT)
            .map_err(|err| format!("failed to write FreeCAD conversion script: {err}"))?;
        let output = Command::new(exe)
            .arg(&script_path)
            .env("AMX_STEP_INPUT", input)
            .env("AMX_STEP_OUTDIR", tmp.path())
            .env("AMX_STEP_TOLERANCE", tolerance.to_string())
            .output()
            .map_err(|err| format!("failed to invoke `freecadcmd`: {err}"))?;
        if !output.status.success() {
            let stderr = String::from_utf8_lossy(&output.stderr);
            return Err(format!("`freecadcmd` failed ({}): {}", output.status, stderr.trim()));
        }
        let stem = input.file_stem().and_then(|s| s.to_str()).unwrap_or("assembly");
        load_manifest_assembly(tmp.path(), stem)
    }
}

/// Python OCP / CadQuery backend (`python3 -c "import OCP"`).
pub struct OcpBackend;

impl StepConverter for OcpBackend {
    fn name(&self) -> &'static str {
        "ocp"
    }

    fn is_available(&self) -> bool {
        let Some(py) = find_on_path("python3") else {
            return false;
        };
        Command::new(py)
            .args(["-c", "import OCP.STEPControl, OCP.BRepMesh, OCP.StlAPI"])
            .output()
            .map(|o| o.status.success())
            .unwrap_or(false)
    }

    fn convert(&self, input: &Path, tolerance: f64) -> Result<ConvertedAssembly, String> {
        let py = find_on_path("python3")
            .ok_or("OCP backend unavailable: `python3` not found on PATH")?;
        let tmp = tempfile::tempdir()
            .map_err(|err| format!("failed to create temp directory for OCP export: {err}"))?;
        let script_path = tmp.path().join("convert_step.py");
        std::fs::write(&script_path, OCP_SCRIPT)
            .map_err(|err| format!("failed to write OCP conversion script: {err}"))?;
        let output = Command::new(py)
            .arg(&script_path)
            .env("AMX_STEP_INPUT", input)
            .env("AMX_STEP_OUTDIR", tmp.path())
            .env("AMX_STEP_TOLERANCE", tolerance.to_string())
            .output()
            .map_err(|err| format!("failed to invoke `python3` (OCP): {err}"))?;
        if !output.status.success() {
            let stderr = String::from_utf8_lossy(&output.stderr);
            return Err(format!(
                "OCP STEP conversion failed ({}): {}",
                output.status,
                stderr.trim()
            ));
        }
        let stem = input.file_stem().and_then(|s| s.to_str()).unwrap_or("assembly");
        load_manifest_assembly(tmp.path(), stem)
    }
}

/// Select an available STEP backend and produce an actionable error if none exists.
pub fn select_step_backend(choice: BackendChoice) -> Result<Box<dyn StepConverter>, String> {
    match choice {
        BackendChoice::Freecad => {
            let backend = FreeCadBackend;
            if backend.is_available() {
                Ok(Box::new(backend))
            } else {
                Err(missing_backend_message("freecad (`freecadcmd` not found on PATH)"))
            }
        },
        BackendChoice::Ocp => {
            let backend = OcpBackend;
            if backend.is_available() {
                Ok(Box::new(backend))
            } else {
                Err(missing_backend_message(
                    "ocp (`python3` with `OCP` / `cadquery-ocp` not available)",
                ))
            }
        },
        BackendChoice::Auto => {
            let freecad = FreeCadBackend;
            if freecad.is_available() {
                return Ok(Box::new(freecad));
            }
            let ocp = OcpBackend;
            if ocp.is_available() {
                return Ok(Box::new(ocp));
            }
            Err(missing_backend_message("no STEP backend found on this system"))
        },
    }
}

/// Format a clear, actionable installation message when no STEP backend is available.
pub fn missing_backend_message(reason: &str) -> String {
    format!(
        "Cannot convert STEP/STP file: {reason}.\n\
         Install one of the supported tessellation backends:\n\
         - FreeCAD CLI (`freecadcmd`): https://www.freecad.org/downloads.php\n\
         - Python OCP (`pip install cadquery-ocp`)\n\
         Or export the CAD model to `.glb` or `.stl` first (`.stl` converts natively with zero external tools)."
    )
}
