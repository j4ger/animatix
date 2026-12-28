//! Deterministic, span-free canonical hashing for Animatix AST nodes.
//!
//! All source spans (`Span`, `ByteSpan`), standalone `Stmt::Comment` nodes, and
//! trailing property comments are excluded so whitespace, line-number, and
//! comment edits produce identical hashes. Matches on AST enums are exhaustive
//! so adding a new variant forces updating the canonical hash at compile time.

mod helpers;
mod stmt;

use crate::ast::{CallArgument, Expr, Modifier, ParamDef, Stmt, TypeAnnotation};
use crate::easing::Easing;

use helpers::*;
use stmt::{hash_decl_and_scene_stmt, hash_eval_stmt, hash_timeline_stmt};

const FNV_OFFSET_BASIS_128: u128 = 0x6c62_272e_07bb_0142_62b8_2175_6295_c58d;
const FNV_PRIME_128: u128 = 0x0000_0000_0100_0000_0000_0000_0000_013b;

/// Byte-sink trait for deterministic, length-prefixed canonical AST hashing.
///
/// Implement [`CanonicalHasher::write_raw`] for any digest algorithm (such as
/// [`Fnv1a128`], SHA-256, or BLAKE3) to hash AST nodes without extra allocations
/// or crate dependencies.
pub trait CanonicalHasher {
    /// Feed raw bytes into the underlying hash state.
    fn write_raw(&mut self, bytes: &[u8]);

    /// Feed a single domain-separator or enum discriminant byte.
    #[inline]
    fn tag(&mut self, tag: u8) {
        self.write_raw(&[tag]);
    }

    /// Feed a boolean value as `0u8` or `1u8`.
    #[inline]
    fn bool(&mut self, v: bool) {
        self.tag(u8::from(v));
    }

    /// Feed a `u64` in little-endian byte order.
    #[inline]
    fn u64(&mut self, v: u64) {
        self.write_raw(&v.to_le_bytes());
    }

    /// Feed an `i64` in little-endian byte order.
    #[inline]
    fn i64(&mut self, v: i64) {
        self.write_raw(&v.to_le_bytes());
    }

    /// Feed a `u128` in little-endian byte order.
    #[inline]
    fn u128(&mut self, v: u128) {
        self.write_raw(&v.to_le_bytes());
    }

    /// Feed a `usize` width-independently as a little-endian `u64`.
    #[inline]
    fn usize(&mut self, v: usize) {
        self.u64(v as u64);
    }

    /// Feed an `f32` using IEEE-754 bits with canonical NaN normalization.
    #[inline]
    fn f32(&mut self, v: f32) {
        let bits = if v.is_nan() {
            f32::NAN.to_bits()
        } else {
            v.to_bits()
        };
        self.write_raw(&bits.to_le_bytes());
    }

    /// Feed an `f64` using IEEE-754 bits with canonical NaN normalization.
    #[inline]
    fn f64(&mut self, v: f64) {
        let bits = if v.is_nan() {
            f64::NAN.to_bits()
        } else {
            v.to_bits()
        };
        self.u64(bits);
    }

    /// Feed a length-prefixed byte slice.
    #[inline]
    fn bytes(&mut self, data: &[u8]) {
        self.usize(data.len());
        self.write_raw(data);
    }

    /// Feed a length-prefixed UTF-8 string.
    #[inline]
    fn str(&mut self, s: &str) {
        self.bytes(s.as_bytes());
    }
}

/// Deterministic 128-bit FNV-1a hasher implementing [`CanonicalHasher`].
#[derive(Clone, Debug)]
pub struct Fnv1a128 {
    state: u128,
}

impl Default for Fnv1a128 {
    fn default() -> Self {
        Self::new()
    }
}

impl Fnv1a128 {
    /// Create a new 128-bit FNV-1a hasher at the standard offset basis.
    pub fn new() -> Self {
        Self {
            state: FNV_OFFSET_BASIS_128,
        }
    }

    /// Create a new 128-bit FNV-1a hasher seeded with a length-prefixed domain separator.
    pub fn with_domain(domain: &[u8]) -> Self {
        let mut h = Self::new();
        h.bytes(domain);
        h
    }

    /// Finalize and return the 128-bit hash value.
    #[inline]
    pub fn finish(self) -> u128 {
        self.state
    }
}

impl CanonicalHasher for Fnv1a128 {
    #[inline]
    fn write_raw(&mut self, bytes: &[u8]) {
        for &b in bytes {
            self.state ^= b as u128;
            self.state = self.state.wrapping_mul(FNV_PRIME_128);
        }
    }
}

/// Hash a slice of statements, omitting standalone [`Stmt::Comment`] nodes.
pub fn hash_stmts<H: CanonicalHasher + ?Sized>(h: &mut H, stmts: &[Stmt]) {
    let non_comment_count = stmts.iter().filter(|s| !matches!(s, Stmt::Comment(..))).count();
    h.usize(non_comment_count);
    for stmt in stmts {
        if !matches!(stmt, Stmt::Comment(..)) {
            hash_stmt(h, stmt);
        }
    }
}

/// Hash a single [`Stmt`] canonically, ignoring all source spans and comments.
pub fn hash_stmt<H: CanonicalHasher + ?Sized>(h: &mut H, stmt: &Stmt) {
    match stmt {
        Stmt::Comment(_, _) => {},
        Stmt::StateDecl { .. }
        | Stmt::LetDecl { .. }
        | Stmt::Assignment { .. }
        | Stmt::Conditional { .. }
        | Stmt::Block { .. }
        | Stmt::Return { .. }
        | Stmt::Expr { .. }
        | Stmt::Match { .. }
        | Stmt::ForLoop { .. }
        | Stmt::Evolve { .. }
        | Stmt::Integrate { .. }
        | Stmt::PoseDecl { .. }
        | Stmt::OnEvent { .. } => hash_eval_stmt(h, stmt),
        Stmt::ActorDecl { .. }
        | Stmt::TypeAlias { .. }
        | Stmt::Import { .. }
        | Stmt::Keyframe { .. }
        | Stmt::RelativeKeyframe { .. }
        | Stmt::RelativeEndKeyframe { .. }
        | Stmt::Sequence { .. }
        | Stmt::Stagger { .. }
        | Stmt::Always { .. } => hash_timeline_stmt(h, stmt),
        Stmt::ReactiveBinding { .. }
        | Stmt::PublicProp { .. }
        | Stmt::ComponentDef(_, _)
        | Stmt::FnDecl { .. }
        | Stmt::Config { .. }
        | Stmt::Scene { .. }
        | Stmt::Play { .. }
        | Stmt::Step { .. } => hash_decl_and_scene_stmt(h, stmt),
    }
}

/// Hash a single [`Expr`] canonically, ignoring all source spans and comments.
pub fn hash_expr<H: CanonicalHasher + ?Sized>(h: &mut H, expr: &Expr) {
    match expr {
        Expr::Num(n) => {
            h.tag(0x20);
            h.f64(*n);
        },
        Expr::Percent(n) => {
            h.tag(0x21);
            h.f64(*n);
        },
        Expr::Angle(n) => {
            h.tag(0x3A);
            h.f64(*n);
        },
        Expr::Duration(n) => {
            h.tag(0x22);
            h.f64(*n);
        },
        Expr::Str(s) => {
            h.tag(0x23);
            h.str(s);
        },
        Expr::Bool(b) => {
            h.tag(0x24);
            h.bool(*b);
        },
        Expr::Null => h.tag(0x25),
        Expr::Unit => h.tag(0x26),
        Expr::Color(rgba) => {
            h.tag(0x27);
            h.write_raw(rgba);
        },
        Expr::Ident(s) => {
            h.tag(0x28);
            h.str(s);
        },
        Expr::Path(parts) => {
            h.tag(0x29);
            hash_strings(h, parts);
        },
        Expr::QualifiedPath(parts) => {
            h.tag(0x2A);
            hash_strings(h, parts);
        },
        Expr::Field(recv, field) => {
            h.tag(0x2B);
            hash_expr(h, recv);
            h.str(field);
        },
        Expr::Index(recv, idx) => {
            h.tag(0x2C);
            hash_expr(h, recv);
            hash_expr(h, idx);
        },
        Expr::Tuple(items) => {
            h.tag(0x2D);
            hash_exprs(h, items);
        },
        Expr::List(items) => {
            h.tag(0x2E);
            hash_exprs(h, items);
        },
        Expr::Binary(l, op, r) => {
            h.tag(0x2F);
            hash_binary_op(h, op);
            hash_expr(h, l);
            hash_expr(h, r);
        },
        Expr::Unary(op, inner) => {
            h.tag(0x30);
            hash_unary_op(h, op);
            hash_expr(h, inner);
        },
        Expr::Call(callee, args) => {
            h.tag(0x31);
            hash_expr(h, callee);
            h.usize(args.len());
            for CallArgument {
                name,
                value,
                byte_span: _,
            } in args
            {
                hash_opt_str(h, name.as_deref());
                hash_expr(h, value);
            }
        },
        Expr::Closure(params, body) => {
            h.tag(0x32);
            hash_strings(h, params);
            hash_expr(h, body);
        },
        Expr::LetChain(bindings, tail) => {
            h.tag(0x33);
            h.usize(bindings.len());
            for (name, val) in bindings {
                h.str(name);
                hash_expr(h, val);
            }
            hash_expr(h, tail);
        },
        Expr::Conditional(c, t, e) => {
            h.tag(0x34);
            hash_expr(h, c);
            hash_expr(h, t);
            hash_expr(h, e);
        },
        Expr::Match(scrutinee, arms) => {
            h.tag(0x35);
            hash_expr(h, scrutinee);
            h.usize(arms.len());
            for (pat, body) in arms {
                hash_match_pattern(h, pat);
                hash_expr(h, body);
            }
        },
        Expr::Construct(ty, props) => {
            h.tag(0x36);
            h.str(ty);
            hash_properties(h, props);
        },
        Expr::Timeline(plan) => {
            h.tag(0x37);
            hash_plan_body(h, plan);
        },
        Expr::Sequence(plan) => {
            h.tag(0x38);
            hash_plan_body(h, plan);
        },
        Expr::Stagger { modifiers, plan } => {
            h.tag(0x39);
            hash_modifiers(h, modifiers);
            hash_plan_body(h, plan);
        },
    }
}

/// Hash a single [`Modifier`] canonically.
pub fn hash_modifier<H: CanonicalHasher + ?Sized>(h: &mut H, m: &Modifier) {
    hash_opt_str(h, m.name.as_deref());
    hash_expr(h, &m.value);
}

/// Hash a single [`ParamDef`] canonically.
pub fn hash_param_def<H: CanonicalHasher + ?Sized>(h: &mut H, p: &ParamDef) {
    h.str(&p.name);
    hash_opt_type_annotation(h, p.param_type.as_ref());
    hash_opt(h, p.default.as_ref(), hash_expr);
}

/// Hash an optional [`TypeAnnotation`] canonically.
pub fn hash_opt_type_annotation<H: CanonicalHasher + ?Sized>(
    h: &mut H,
    ty: Option<&TypeAnnotation>,
) {
    hash_opt(h, ty, hash_type_annotation);
}

/// Hash a [`TypeAnnotation`] canonically.
pub fn hash_type_annotation<H: CanonicalHasher + ?Sized>(h: &mut H, ty: &TypeAnnotation) {
    match ty {
        TypeAnnotation::Num => h.tag(0),
        TypeAnnotation::Duration => h.tag(1),
        TypeAnnotation::Timeline => h.tag(2),
        TypeAnnotation::Unit => h.tag(3),
        TypeAnnotation::Str => h.tag(4),
        TypeAnnotation::Bool => h.tag(5),
        TypeAnnotation::Vec2 => h.tag(6),
        TypeAnnotation::Vec3 => h.tag(7),
        TypeAnnotation::Vec4 => h.tag(8),
        TypeAnnotation::Color => h.tag(9),
        TypeAnnotation::Easing => h.tag(10),
        TypeAnnotation::Actor => h.tag(11),
        TypeAnnotation::Scene => h.tag(12),
        TypeAnnotation::List(inner) => {
            h.tag(13);
            hash_type_annotation(h, inner);
        },
        TypeAnnotation::Tuple(items) => {
            h.tag(14);
            h.usize(items.len());
            for item in items {
                hash_type_annotation(h, item);
            }
        },
        TypeAnnotation::Function { params, ret } => {
            h.tag(15);
            h.usize(params.len());
            for param in params {
                hash_type_annotation(h, param);
            }
            hash_type_annotation(h, ret);
        },
        TypeAnnotation::Union(types) => {
            h.tag(16);
            h.usize(types.len());
            for ty in types {
                hash_type_annotation(h, ty);
            }
        },
        TypeAnnotation::Enum(variants) => {
            h.tag(17);
            hash_strings(h, variants);
        },
        TypeAnnotation::Alias(name) => {
            h.tag(18);
            h.str(name);
        },
        TypeAnnotation::Any => h.tag(19),
    }
}

/// Hash an [`Easing`] curve canonically.
pub fn hash_easing<H: CanonicalHasher + ?Sized>(h: &mut H, easing: &Easing) {
    match easing {
        Easing::Linear => h.tag(0),
        Easing::EaseIn => h.tag(1),
        Easing::EaseOut => h.tag(2),
        Easing::EaseInOut => h.tag(3),
        Easing::Bounce => h.tag(4),
        Easing::Elastic => h.tag(5),
        Easing::Back => h.tag(6),
        Easing::Expo => h.tag(7),
        Easing::ExpoOut => h.tag(8),
        Easing::ExpoInOut => h.tag(9),
        Easing::Spring { damping, frequency } => {
            h.tag(10);
            h.f32(*damping);
            h.f32(*frequency);
        },
        Easing::SpringV0 {
            damping,
            frequency,
            v0,
        } => {
            h.tag(11);
            h.f32(*damping);
            h.f32(*frequency);
            h.f32(*v0);
        },
        Easing::CubicBezier(pts) => {
            h.tag(12);
            for p in pts {
                h.f32(*p);
            }
        },
        Easing::BounceOut => h.tag(13),
        Easing::ElasticOut => h.tag(14),
        Easing::ElasticInOut => h.tag(18),
        Easing::BackOut => h.tag(15),
        Easing::SpringOut { damping, frequency } => {
            h.tag(16);
            h.f32(*damping);
            h.f32(*frequency);
        },
        Easing::SpringV0Out {
            damping,
            frequency,
            v0,
        } => {
            h.tag(17);
            h.f32(*damping);
            h.f32(*frequency);
            h.f32(*v0);
        },
    }
}

#[cfg(test)]
#[path = "ast_hash_tests.rs"]
mod tests;
