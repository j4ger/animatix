//! Pure AST for AsciiMath expressions.

/// Typographic variant for math symbols and styled runs.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum MathVariant {
    Normal,
    Italic,
    Bold,
    BoldItalic,
    Upright,
    Blackboard,
    Sans,
    Mono,
}

/// TeX-style math atom classification controlling inter-atom spacing.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum MathClass {
    Ord,
    Op,
    Bin,
    Rel,
    Open,
    Close,
    Punct,
    Inner,
}

/// Over/under accents applied to a math body.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum AccentKind {
    Hat,
    Bar,
    Vec,
    Dot,
    DDot,
    Tilde,
    Underline,
    Overline,
    WideHat,
    WideTilde,
    OverRightArrow,
    Cancel,
}

/// Explicit TeX math style override (`\displaystyle` / `\textstyle`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum MathStyleOverride {
    Display,
    Text,
}

/// Parsed AsciiMath AST node.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum MathNode {
    Row(Vec<MathNode>),
    Symbol {
        text: String,
        class: MathClass,
        variant: MathVariant,
        is_big_op: bool,
        limits: bool,
    },
    Number(String),
    Text(String),
    Frac {
        num: Box<MathNode>,
        den: Box<MathNode>,
        bar: bool,
    },
    Root {
        index: Option<Box<MathNode>>,
        body: Box<MathNode>,
    },
    Scripts {
        base: Box<MathNode>,
        sub: Option<Box<MathNode>>,
        sup: Option<Box<MathNode>>,
        limits: bool,
    },
    Delimited {
        left: Option<char>,
        body: Box<MathNode>,
        right: Option<char>,
    },
    Accent {
        kind: AccentKind,
        body: Box<MathNode>,
    },
    Matrix {
        rows: Vec<Vec<MathNode>>,
        left: Option<char>,
        right: Option<char>,
    },
    Color {
        rgba: [u8; 4],
        body: Box<MathNode>,
    },
    Styled {
        variant: MathVariant,
        body: Box<MathNode>,
    },
    Term {
        name: String,
        body: Box<MathNode>,
    },
    Brace {
        over: bool,
        body: Box<MathNode>,
        label: Option<Box<MathNode>>,
    },
    Stack {
        over: Option<Box<MathNode>>,
        base: Box<MathNode>,
        under: Option<Box<MathNode>>,
    },
    StyleOverride {
        style: Option<MathStyleOverride>,
        limits: Option<bool>,
        body: Box<MathNode>,
    },
    Aligned {
        rows: Vec<Vec<MathNode>>,
    },
    Space(i16),
}

impl MathNode {
    /// Unwrap transparent presentation wrappers (`Term`, `Color`, `Styled`, and
    /// `StyleOverride` without a limits override) to inspect the underlying node.
    pub(crate) fn unwrap_transparent(&self) -> &Self {
        let mut cur = self;
        loop {
            match cur {
                Self::Term { body, .. }
                | Self::Color { body, .. }
                | Self::Styled { body, .. }
                | Self::StyleOverride {
                    limits: None, body, ..
                } => cur = body,
                _ => return cur,
            }
        }
    }

    /// Explicit `limits` / `nolimits` override attached to this node or its wrappers.
    pub(crate) fn limits_override(&self) -> Option<bool> {
        match self.unwrap_transparent() {
            Self::StyleOverride { limits, .. } => *limits,
            _ => None,
        }
    }

    /// Whether scripts attached to this node default to stacked limits in display style.
    pub(crate) fn default_limits(&self) -> bool {
        match self.unwrap_transparent() {
            Self::Symbol { limits, .. } => *limits,
            Self::StyleOverride {
                limits: Some(l), ..
            } => *l,
            _ => false,
        }
    }
}
