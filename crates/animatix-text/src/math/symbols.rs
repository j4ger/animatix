//! AsciiMath symbol catalog, Unicode mathematical alphanumeric mapping, and color parsing.

use super::ast::{MathClass, MathVariant};

/// Static metadata for a recognized AsciiMath symbol or operator.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SymbolSpec {
    pub text: &'static str,
    pub class: MathClass,
    pub variant: MathVariant,
    pub is_big_op: bool,
    pub limits: bool,
}

const fn ord_italic(text: &'static str) -> SymbolSpec {
    SymbolSpec {
        text,
        class: MathClass::Ord,
        variant: MathVariant::Italic,
        is_big_op: false,
        limits: false,
    }
}

const fn ord_upright(text: &'static str) -> SymbolSpec {
    SymbolSpec {
        text,
        class: MathClass::Ord,
        variant: MathVariant::Upright,
        is_big_op: false,
        limits: false,
    }
}

const fn ord_normal(text: &'static str) -> SymbolSpec {
    SymbolSpec {
        text,
        class: MathClass::Ord,
        variant: MathVariant::Normal,
        is_big_op: false,
        limits: false,
    }
}

const fn bin(text: &'static str) -> SymbolSpec {
    SymbolSpec {
        text,
        class: MathClass::Bin,
        variant: MathVariant::Normal,
        is_big_op: false,
        limits: false,
    }
}

const fn rel(text: &'static str) -> SymbolSpec {
    SymbolSpec {
        text,
        class: MathClass::Rel,
        variant: MathVariant::Normal,
        is_big_op: false,
        limits: false,
    }
}

const fn fence(text: &'static str, class: MathClass) -> SymbolSpec {
    SymbolSpec {
        text,
        class,
        variant: MathVariant::Normal,
        is_big_op: false,
        limits: false,
    }
}

const fn big_op(text: &'static str, limits: bool) -> SymbolSpec {
    SymbolSpec {
        text,
        class: MathClass::Op,
        variant: MathVariant::Normal,
        is_big_op: true,
        limits,
    }
}

const fn fn_op(text: &'static str, limits: bool) -> SymbolSpec {
    SymbolSpec {
        text,
        class: MathClass::Op,
        variant: MathVariant::Upright,
        is_big_op: false,
        limits,
    }
}

fn lookup_greek_lower(ident: &str) -> Option<SymbolSpec> {
    let text = match ident {
        "alpha" => "α",
        "beta" => "β",
        "gamma" => "γ",
        "delta" => "δ",
        "epsilon" | "varepsilon" => "ε",
        "zeta" => "ζ",
        "eta" => "η",
        "theta" => "θ",
        "vartheta" => "ϑ",
        "iota" => "ι",
        "kappa" => "κ",
        "varkappa" => "ϰ",
        "lambda" => "λ",
        "mu" => "μ",
        "nu" => "ν",
        "xi" => "ξ",
        "omicron" => "ο",
        "pi" => "π",
        "varpi" => "ϖ",
        "rho" => "ρ",
        "varrho" => "ϱ",
        "sigma" => "σ",
        "varsigma" => "ς",
        "tau" => "τ",
        "upsilon" => "υ",
        "phi" => "ϕ",
        "varphi" => "φ",
        "chi" => "χ",
        "psi" => "ψ",
        "omega" => "ω",
        _ => return None,
    };
    Some(ord_italic(text))
}

fn lookup_greek_upper(ident: &str) -> Option<SymbolSpec> {
    let text = match ident {
        "Alpha" => "Α",
        "Beta" => "Β",
        "Gamma" => "Γ",
        "Delta" => "Δ",
        "Epsilon" => "Ε",
        "Zeta" => "Ζ",
        "Eta" => "Η",
        "Theta" => "Θ",
        "Iota" => "Ι",
        "Kappa" => "Κ",
        "Lambda" => "Λ",
        "Mu" => "Μ",
        "Nu" => "Ν",
        "Xi" => "Ξ",
        "Omicron" => "Ο",
        "Pi" => "Π",
        "Rho" => "Ρ",
        "Sigma" => "Σ",
        "Tau" => "Τ",
        "Upsilon" => "Υ",
        "Phi" => "Φ",
        "Chi" => "Χ",
        "Psi" => "Ψ",
        "Omega" => "Ω",
        _ => return None,
    };
    Some(ord_upright(text))
}

const FN_OPS: &[&str] = &[
    "sin", "cos", "tan", "csc", "sec", "cot", "sinh", "cosh", "tanh", "arcsin", "arccos", "arctan",
    "log", "ln", "exp", "det", "dim", "mod", "gcd", "lcm", "arg", "ker", "Pr", "sgn",
];

fn lookup_ops_and_functions(ident: &str) -> Option<SymbolSpec> {
    match ident {
        "*" | "cdot" => Some(bin("⋅")),
        "**" | "ast" => Some(bin("∗")),
        "***" | "star" => Some(bin("⋆")),
        "xx" | "times" => Some(bin("×")),
        "-:" | "div" => Some(bin("÷")),
        "+-" | "pm" => Some(bin("±")),
        "-+" | "mp" => Some(bin("∓")),
        "o+" | "oplus" => Some(bin("⊕")),
        "ox" | "otimes" => Some(bin("⊗")),
        "o." | "odot" => Some(bin("⊙")),
        "circ" => Some(bin("∘")),
        "//" => Some(ord_normal("/")),
        "setminus" => Some(bin("∖")),
        "bullet" => Some(bin("•")),
        "diamond" => Some(bin("⋄")),
        "+" => Some(bin("+")),
        "-" => Some(bin("−")),
        "cap" => Some(bin("∩")),
        "cup" => Some(bin("∪")),
        "and" | "^^" | "wedge" => Some(bin("∧")),
        "or" | "vv" | "vee" => Some(bin("∨")),
        "sum" => Some(big_op("∑", true)),
        "prod" => Some(big_op("∏", true)),
        "coprod" => Some(big_op("∐", true)),
        "int" => Some(big_op("∫", false)),
        "oint" => Some(big_op("∮", false)),
        "iint" => Some(big_op("∬", false)),
        "iiint" => Some(big_op("∭", false)),
        "bigcup" | "uuu" => Some(big_op("⋃", true)),
        "bigcap" | "nnn" => Some(big_op("⋂", true)),
        "bigwedge" | "^^^" => Some(big_op("⋀", true)),
        "bigvee" | "vvv" => Some(big_op("⋁", true)),
        "lim" => Some(fn_op("lim", true)),
        "sup" => Some(fn_op("sup", true)),
        "inf" => Some(fn_op("inf", true)),
        "max" => Some(fn_op("max", true)),
        "min" => Some(fn_op("min", true)),
        "liminf" => Some(fn_op("liminf", true)),
        "limsup" => Some(fn_op("limsup", true)),
        "argmax" => Some(fn_op("argmax", true)),
        "argmin" => Some(fn_op("argmin", true)),
        _ => FN_OPS
            .iter()
            .copied()
            .find(|&name| name == ident)
            .map(|name| fn_op(name, false)),
    }
}

fn lookup_rels_arrows_misc(ident: &str) -> Option<SymbolSpec> {
    match ident {
        "=" => Some(rel("=")),
        "!=" | "ne" | "neq" => Some(rel("≠")),
        "<" | "lt" => Some(rel("<")),
        ">" | "gt" => Some(rel(">")),
        "<=" | "le" | "leq" => Some(rel("≤")),
        ">=" | "ge" | "geq" => Some(rel("≥")),
        "~=" | "approx" | "~~" => Some(rel("≈")),
        "cong" => Some(rel("≅")),
        "~" | "sim" => Some(rel("∼")),
        "==" | "equiv" | "-=" => Some(rel("≡")),
        "prop" | "propto" => Some(rel("∝")),
        "in" => Some(rel("∈")),
        "!in" | "notin" => Some(rel("∉")),
        "sub" | "subset" => Some(rel("⊂")),
        "supset" => Some(rel("⊃")),
        "sube" | "subseteq" => Some(rel("⊆")),
        "supe" | "supseteq" => Some(rel("⊇")),
        "|=" | "models" => Some(rel("⊨")),
        "|-" | "vdash" => Some(rel("⊢")),
        "mlt" | "ll" => Some(rel("≪")),
        "mgt" | "gg" => Some(rel("≫")),
        "(:" | "<<" | "langle" => Some(fence("⟨", MathClass::Open)),
        ":)" | ">>" | "rangle" => Some(fence("⟩", MathClass::Close)),
        "->" | "to" | "rarr" => Some(rel("→")),
        "<-" | "larr" => Some(rel("←")),
        "<->" | "harr" => Some(rel("↔")),
        "=>" | "implies" | "rArr" => Some(rel("⇒")),
        "lArr" => Some(rel("⇐")),
        "<=>" | "iff" | "hArr" => Some(rel("⇔")),
        "|->" | "mapsto" => Some(rel("↦")),
        "longrightarrow" | "-->" => Some(rel("⟶")),
        "longleftarrow" | "<--" => Some(rel("⟵")),
        "longmapsto" | "|-->" => Some(rel("⟼")),
        "uarr" => Some(rel("↑")),
        "darr" => Some(rel("↓")),
        "oo" | "infty" | "infinity" => Some(ord_normal("∞")),
        "ell" => Some(ord_normal("ℓ")),
        "del" | "partial" => Some(ord_normal("∂")),
        "grad" | "nabla" => Some(ord_normal("∇")),
        "AA" | "forall" => Some(ord_normal("∀")),
        "EE" | "exists" => Some(ord_normal("∃")),
        "not" | "neg" => Some(ord_normal("¬")),
        "O/" | "emptyset" => Some(ord_normal("∅")),
        "..." | "ldots" | "dots" => Some(ord_normal("…")),
        "cdots" => Some(ord_normal("⋯")),
        "vdots" => Some(ord_normal("⋮")),
        "ddots" => Some(ord_normal("⋱")),
        "hbar" => Some(ord_normal("ℏ")),
        "aleph" => Some(ord_normal("ℵ")),
        "deg" => Some(ord_normal("°")),
        "perp" | "_|_" => Some(rel("⊥")),
        "bot" => Some(ord_normal("⊥")),
        "top" => Some(ord_normal("⊤")),
        "therefore" => Some(rel("∴")),
        "because" => Some(rel("∵")),
        "mid" => Some(rel("∣")),
        "square" | "qed" => Some(ord_normal("□")),
        "triangle" => Some(ord_normal("△")),
        "ang" | "angle" => Some(ord_normal("∠")),
        "NN" => Some(ord_normal("ℕ")),
        "ZZ" => Some(ord_normal("ℤ")),
        "QQ" => Some(ord_normal("ℚ")),
        "RR" => Some(ord_normal("ℝ")),
        "CC" => Some(ord_normal("ℂ")),
        "prime" | "'" => Some(ord_normal("′")),
        "||" => Some(ord_normal("‖")),
        _ => None,
    }
}

/// Multi-character ASCII punctuation symbols recognized by the lexer, ordered longest-first.
pub(crate) const PUNCT_SYMBOL_KEYS: &[&str] = &[
    "|-->", "...", "<=>", "<->", "|->", "-->", "<--", "^^^", "***", "_|_", "O/", "o+", "o.", "-:",
    "+-", "-+", "//", "^^", "**", "!=", "<=", ">=", "~=", "~~", "==", "-=", "|=", "|-", "->", "<-",
    "=>",
];

/// Look up an AsciiMath symbol, operator, function, or Greek identifier.
pub fn lookup_symbol(ident: &str) -> Option<SymbolSpec> {
    lookup_greek_lower(ident)
        .or_else(|| lookup_greek_upper(ident))
        .or_else(|| lookup_ops_and_functions(ident))
        .or_else(|| lookup_rels_arrows_misc(ident))
}

/// Classify a non-ASCII Unicode math character into `(class, variant, is_big_op, limits)`.
pub(crate) fn classify_unicode_char(ch: char) -> (MathClass, MathVariant, bool, bool) {
    match ch {
        'Α'..='Ω' => (MathClass::Ord, MathVariant::Upright, false, false),
        'α'..='ω' | 'ϵ' | 'ϑ' | 'ϕ' | 'ϱ' | 'ϖ' | 'ϰ' => {
            (MathClass::Ord, MathVariant::Italic, false, false)
        },
        '∑' | '∏' | '∐' | '⋃' | '⋂' | '⋀' | '⋁' => {
            (MathClass::Op, MathVariant::Normal, true, true)
        },
        '∫' | '∬' | '∭' | '∮' => (MathClass::Op, MathVariant::Normal, true, false),
        '·' | '⋅' | '×' | '÷' | '±' | '∓' | '⊕' | '⊗' | '⊙' | '∘' | '∧' | '∨' | '∩' | '∪' | '∖'
        | '∗' | '⋆' | '•' | '⋄' => (MathClass::Bin, MathVariant::Normal, false, false),
        '≠' | '≤' | '≥' | '≈' | '≡' | '∝' | '∈' | '∉' | '⊂' | '⊃' | '⊆' | '⊇' | '⊨' | '⊢' | '≪'
        | '≫' | '→' | '←' | '↔' | '⇒' | '⇐' | '⇔' | '↦' | '⟶' | '⟵' | '⟼' | '↑' | '↓' | '⊥'
        | '⊤' | '∴' | '∵' | '∣' | '∼' | '≅' => {
            (MathClass::Rel, MathVariant::Normal, false, false)
        },
        _ => (MathClass::Ord, MathVariant::Normal, false, false),
    }
}

fn map_greek_alphanumeric(ch: char, variant: MathVariant) -> Option<char> {
    let base: u32 = match variant {
        MathVariant::Bold => 0x1D6A8,
        MathVariant::Italic => 0x1D6E2,
        MathVariant::BoldItalic => 0x1D71C,
        _ => return None,
    };
    let offset = match ch {
        'Α'..='Ω' if ch != '\u{03A2}' => (ch as u32) - 0x0391,
        '∇' => 25,
        'α'..='ω' => 26 + ((ch as u32) - 0x03B1),
        '∂' => 51,
        'ϵ' => 52,
        'ϑ' => 53,
        'ϰ' => 54,
        'ϕ' => 55,
        'ϱ' => 56,
        'ϖ' => 57,
        _ => return None,
    };
    char::from_u32(base + offset)
}

/// Map an ASCII letter/digit or Greek letter to its Unicode Mathematical
/// Alphanumeric Symbol codepoint for the given `MathVariant`.
pub fn map_math_alphanumeric(ch: char, variant: MathVariant) -> char {
    if matches!(variant, MathVariant::Normal | MathVariant::Upright) {
        return ch;
    }

    if ch.is_ascii_digit() {
        let offset = (ch as u32) - ('0' as u32);
        let base = match variant {
            MathVariant::Bold => 0x1D7CE,
            MathVariant::Blackboard => 0x1D7D8,
            MathVariant::Sans => 0x1D7E2,
            MathVariant::Mono => 0x1D7F6,
            _ => return ch,
        };
        return char::from_u32(base + offset).unwrap_or(ch);
    }

    if ch.is_ascii_alphabetic() {
        let offset = if ch.is_ascii_uppercase() {
            (ch as u32) - ('A' as u32)
        } else {
            26 + ((ch as u32) - ('a' as u32))
        };
        let cp = match variant {
            MathVariant::Bold => 0x1D400 + offset,
            MathVariant::Italic => {
                if ch == 'h' {
                    return '\u{210E}';
                }
                0x1D434 + offset
            },
            MathVariant::BoldItalic => 0x1D468 + offset,
            MathVariant::Blackboard => match ch {
                'C' => return '\u{2102}',
                'H' => return '\u{210D}',
                'N' => return '\u{2115}',
                'P' => return '\u{2119}',
                'Q' => return '\u{211A}',
                'R' => return '\u{211D}',
                'Z' => return '\u{2124}',
                _ => 0x1D538 + offset,
            },
            MathVariant::Sans => 0x1D5A0 + offset,
            MathVariant::Mono => 0x1D670 + offset,
            MathVariant::Normal | MathVariant::Upright => return ch,
        };
        return char::from_u32(cp).unwrap_or(ch);
    }

    map_greek_alphanumeric(ch, variant).unwrap_or(ch)
}

/// Parse a hex (`#rgb`, `#rrggbb`, `#rrggbbaa`) or named math color into RGBA bytes.
pub fn parse_math_color(spec: &str) -> Option<[u8; 4]> {
    let trimmed = spec.trim();
    if let Some(hex) = trimmed.strip_prefix('#') {
        if !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
            return None;
        }
        return match hex.len() {
            3 => {
                let r = u8::from_str_radix(&hex[0..1], 16).ok()? * 17;
                let g = u8::from_str_radix(&hex[1..2], 16).ok()? * 17;
                let b = u8::from_str_radix(&hex[2..3], 16).ok()? * 17;
                Some([r, g, b, 255])
            },
            6 => {
                let r = u8::from_str_radix(&hex[0..2], 16).ok()?;
                let g = u8::from_str_radix(&hex[2..4], 16).ok()?;
                let b = u8::from_str_radix(&hex[4..6], 16).ok()?;
                Some([r, g, b, 255])
            },
            8 => {
                let r = u8::from_str_radix(&hex[0..2], 16).ok()?;
                let g = u8::from_str_radix(&hex[2..4], 16).ok()?;
                let b = u8::from_str_radix(&hex[4..6], 16).ok()?;
                let a = u8::from_str_radix(&hex[6..8], 16).ok()?;
                Some([r, g, b, a])
            },
            _ => None,
        };
    }

    match trimmed.to_ascii_lowercase().as_str() {
        "red" => Some([255, 0, 0, 255]),
        "blue" => Some([0, 0, 255, 255]),
        "green" => Some([0, 255, 0, 255]),
        "yellow" => Some([255, 255, 0, 255]),
        "orange" => Some([255, 165, 0, 255]),
        "purple" => Some([128, 0, 128, 255]),
        "cyan" => Some([0, 255, 255, 255]),
        "magenta" => Some([255, 0, 255, 255]),
        "white" => Some([255, 255, 255, 255]),
        "black" => Some([0, 0, 0, 255]),
        "gray" | "grey" => Some([128, 128, 128, 255]),
        "amber" => Some([255, 191, 0, 255]),
        "pink" => Some([255, 192, 203, 255]),
        "teal" => Some([0, 128, 128, 255]),
        "indigo" => Some([75, 0, 130, 255]),
        _ => None,
    }
}
