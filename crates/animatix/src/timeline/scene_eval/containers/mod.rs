//! Child-pipeline strategies for the container primitives.
//!
//! Content filters, backdrop filters, `Mask`, `Equation` and `Captions` each own a specialized
//! sub-pipeline; the region and bounds helpers every effect scope shares live in
//! [`render`].

mod backdrop;
mod captions;
mod equation;
mod filter;
mod mask;
mod render;
