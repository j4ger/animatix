//! Source paragraphs and transcript selectors for narrated scenes.

mod guard;
mod selector;
mod source;

pub use guard::{NarrationViolation, check_narration_preservation};
pub use selector::{
    AnchorEdge, AnchorKey, NarrationAnchor, TRACK, decode_anchor, encode_anchor,
    is_implicit_anchor, normalize, phrase_ranges,
};
pub(crate) use selector::{implicit_anchor, implicit_anchor_text, strip_implicit_anchor_text};
pub(crate) use source::paragraphs_with_tokens;
pub use source::{NarrationParagraph, paragraphs};
