//! Child-pipeline strategies for the container primitives.
//!
//! Content filters, backdrop filters, `Mask` and `Captions` each own a specialized
//! sub-pipeline; the region and bounds helpers every effect scope shares live in
//! [`render`].

mod backdrop;
pub(crate) mod captions;
mod filter;
mod mask;
mod render;
