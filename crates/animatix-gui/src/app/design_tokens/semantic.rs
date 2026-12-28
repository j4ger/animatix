//! Semantic token modules — the color API for Studio UI code.
//!
//! App-specific roles (`canvas`, `timeline`, `diagnostic`, `curve`, `category`)
//! live alongside the re-exported `eparts::tokens::semantic::status` constants.

use egui::Color32;
#[cfg(test)]
pub use eparts::tokens::semantic::status;

use super::primitive as p;

pub mod canvas {
    pub use eparts::tokens::semantic::lines::grid_line;
}

pub mod timeline {
    use super::*;

    pub fn loop_region() -> Color32 {
        Color32::from_rgba_unmultiplied(255, 173, 8, 36)
    }
}

pub mod diagnostic {
    use super::*;

    pub const PHASE_PARSE: Color32 = p::DIAG_PARSE;
    pub const PHASE_RESOLVE: Color32 = p::DIAG_RESOLVE;
    pub const PHASE_COMPILE: Color32 = p::DIAG_COMPILE;
}

pub mod category {
    use super::*;

    pub const ACTION: Color32 = p::PURPLE_500;
}

pub mod curve {
    use super::*;

    pub const GREEN: Color32 = p::CURVE_GREEN_RAW;
    pub const BLUE: Color32 = p::CURVE_BLUE_RAW;
    pub const GRAY: Color32 = p::CURVE_GRAY_RAW;
}
