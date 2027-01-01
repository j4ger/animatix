//! `animatix convert`: convert CAD meshes (`.stl`, `.step`, `.stp`) to `.glb`
//! with an optional `--emit-amx` scaffold using canonical `Space3D` + `Mesh3D` DSL.

pub mod amx;
pub mod glb;
mod runner;
pub mod step;
pub mod stl;

#[cfg(test)]
mod tests;

pub use runner::{
    ConvertArgs, ConvertReport, ConvertedAssembly, ConvertedPart, compute_bounds, convert_file, run,
};
pub use step::{BackendChoice, FreeCadBackend, OcpBackend, StepConverter};
