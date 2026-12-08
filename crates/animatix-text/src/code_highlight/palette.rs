//! Semantic highlight roles and colorscheme palette resolution for `Code`.

/// Semantic token role produced by the lightweight `Code` lexer.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum HighlightRole {
    /// Unhighlighted text, punctuation, and plain identifiers (inherits actor color).
    Base,
    /// Language keywords, storage modifiers, and primitive types.
    Keyword,
    /// Function/method names, macros, and key names.
    Function,
    /// String and character literals, and added diff lines.
    String,
    /// Numeric and built-in constant literals.
    Number,
    /// Line/block comments and diff metadata headers.
    Comment,
    /// String interpolation expressions, types, and diff hunk headers.
    Interpolation,
    /// Escape sequences and character/HTML entities.
    Escape,
    /// Attributes, decorators, directives, and lifetimes.
    Annotation,
}

/// Recolours syntax-highlighted `Code` tokens to follow the active colorscheme
/// by mapping semantic token roles to concrete RGBA values.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct HighlightPalette {
    /// Keywords and storage modifiers (Typst theme `#d73948`).
    pub keyword: [f32; 4],
    /// Function / entity names and macros (`#4b69c6`).
    pub function: [f32; 4],
    /// Strings and inserted-diff text (`#198810`).
    pub string: [f32; 4],
    /// Constants and numbers (`#b60157`).
    pub number: [f32; 4],
    /// Comments and raw markup (`#74747c`).
    pub comment: [f32; 4],
    /// Interpolation and other-name scopes (`#8b41b1`).
    pub interpolation: [f32; 4],
    /// Escapes, math operators and labels (`#1d6c76`).
    pub escape: [f32; 4],
    /// Meta annotations (`#301414`).
    pub annotation: [f32; 4],
}

const fn rgb_u8(r: u8, g: u8, b: u8) -> [f32; 4] {
    [r as f32 / 255.0, g as f32 / 255.0, b as f32 / 255.0, 1.0]
}

impl HighlightPalette {
    /// A stable, hashable fingerprint of this palette for the text cache key
    /// (two colorschemes must not share a highlighted compile entry).
    pub fn cache_bits(&self) -> Vec<u32> {
        [
            self.keyword,
            self.function,
            self.string,
            self.number,
            self.comment,
            self.interpolation,
            self.escape,
            self.annotation,
        ]
        .into_iter()
        .flat_map(|c| c.map(f32::to_bits))
        .collect()
    }

    /// Resolve a token role against this palette.
    ///
    /// [`HighlightRole::Base`] returns `None` so the actor's own `color` applies.
    pub fn resolve_role(&self, role: HighlightRole) -> Option<[f32; 4]> {
        match role {
            HighlightRole::Base => None,
            HighlightRole::Keyword => Some(self.keyword),
            HighlightRole::Function => Some(self.function),
            HighlightRole::String => Some(self.string),
            HighlightRole::Number => Some(self.number),
            HighlightRole::Comment => Some(self.comment),
            HighlightRole::Interpolation => Some(self.interpolation),
            HighlightRole::Escape => Some(self.escape),
            HighlightRole::Annotation => Some(self.annotation),
        }
    }

    /// Typst's readable default token colours when no colorscheme palette is active.
    ///
    /// [`HighlightRole::Base`] returns `None` so un-highlighted text inherits the actor's color.
    pub fn default_role_color(role: HighlightRole) -> Option<[f32; 4]> {
        match role {
            HighlightRole::Base => None,
            HighlightRole::Keyword => Some(rgb_u8(0xd7, 0x39, 0x48)),
            HighlightRole::Function => Some(rgb_u8(0x4b, 0x69, 0xc6)),
            HighlightRole::String => Some(rgb_u8(0x19, 0x88, 0x10)),
            HighlightRole::Number => Some(rgb_u8(0xb6, 0x01, 0x57)),
            HighlightRole::Comment => Some(rgb_u8(0x74, 0x74, 0x7c)),
            HighlightRole::Interpolation => Some(rgb_u8(0x8b, 0x41, 0xb1)),
            HighlightRole::Escape => Some(rgb_u8(0x1d, 0x6c, 0x76)),
            HighlightRole::Annotation => Some(rgb_u8(0x30, 0x14, 0x14)),
        }
    }
}
