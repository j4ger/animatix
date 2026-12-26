//! Actor building logic: processes actor declarations, generates VelloPaths,
//! inserts keyframes, and dispatches primitive builds.

use super::*;

mod decl;
pub(super) use decl::{bind_mask_clips, bind_space_sources};
mod extensions;
mod helpers;
pub(in crate::timeline::build) use helpers::ActorKeyframeValues;
mod prepare;
