//! Single registry of built-in names, type signatures, and documentation.
//!
//! Runtime implementations live in the `animatix` crate, but their names,
//! static types, and documentation are defined here so the tokenizer, type
//! checker, symbol table, completions, hover, diagnostics, and highlighting
//! cannot drift.

/// Structural keywords recognized by the tokenizer and parser.
pub const KEYWORDS: &[&str] = &[
    "config",
    "import",
    "as",
    "let",
    "pub",
    "type",
    "component",
    "fn",
    "return",
    "sequence",
    "stagger",
    "always",
    "evolve",
    "state",
    "for",
    "in",
    "if",
    "else",
    "match",
    "play",
    "hex_color",
];

/// Reserved words that are lexed as keywords but rejected as identifiers.
pub const RESERVED_KEYWORDS: &[&str] = &["loop", "yield", "stop", "pause", "resume"];

/// Built-in actor/scene primitive type names, derived from the shared
/// primitive spec table plus component-system types. Adding a primitive needs
/// no edit here — its `builtin_primitive_specs()` row is the single source.
pub fn types() -> &'static [String] {
    use std::sync::OnceLock;
    static TYPES: OnceLock<Vec<String>> = OnceLock::new();
    TYPES.get_or_init(|| {
        let mut names: Vec<String> = crate::schema::builtin_primitive_specs()
            .iter()
            .map(|spec| spec.type_name.clone())
            .collect();
        for alias in animatix_core::builtins::ACTOR_ALIASES {
            names.push(alias.alias_name.to_string());
        }
        // Built-in component, handled by the component system rather than a
        // primitive.
        names.push("Button".to_string());
        names.sort();
        names.dedup();
        names
    })
}

pub use animatix_core::builtins::constants::{
    COLOR_NAMES, NamedColor, THEME_COLOR_TOKENS, THEME_MOTION_TOKENS, THEME_SHAPE_TOKENS,
    named_color_rgba,
};

/// Documentation for a keyword.
pub fn keyword_documentation(name: &str) -> &'static str {
    match name {
        "let" => "Declare a variable: `let name = value`",
        "import" => "Import another file: `import \"path\"`",
        "always" => "Reactive block that runs continuously.",
        "evolve" => "Pure-state simulation block stepped deterministically over time.",
        "state" => "Declare a persistent state variable at the top of an `evolve` block.",
        "if" => "Conditional: `if condition { ... }`",
        "else" => "Else branch: `if ... { } else { }`",
        "for" => "Loop: `for item in collection { ... }`",
        "in" => "Used in for loops.",
        "pub" => "Make visible to other files.",
        "component" => "Define a reusable component.",
        "sequence" => "Run actions in sequence.",
        "stagger" => "Stagger actions with delay.",
        "hex_color" => {
            "Construct a Color from six or eight quoted hexadecimal digits (optional leading `#`), such as `hex_color(\"#fff1d6\")` or `hex_color(\"fff1d6\")`."
        },
        _ => "Keyword.",
    }
}
