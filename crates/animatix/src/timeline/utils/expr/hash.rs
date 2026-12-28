//! Structural hashing of expression trees for evaluation cache keying.

use std::hash::{Hash, Hasher};

use crate::ast::{Expr, MatchPattern};

/// Hash an expression tree for cache keying. Plan-bearing expressions are
/// intentionally uncached because evaluation captures a fresh plan value.
pub(crate) fn expr_hash(expr: &Expr) -> Option<u64> {
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    hash_expr_recursive(expr, &mut hasher)?;
    Some(hasher.finish())
}

fn hash_match_pattern<V: Hasher>(pat: &MatchPattern, hasher: &mut V) {
    match pat {
        MatchPattern::Wildcard => 0u8.hash(hasher),
        MatchPattern::Num(n) => (1u8, n.to_bits()).hash(hasher),
        MatchPattern::Str(s) => (2u8, s).hash(hasher),
        MatchPattern::Bool(b) => (3u8, b).hash(hasher),
        MatchPattern::Range(lo, hi) => {
            4u8.hash(hasher);
            hash_match_pattern(lo, hasher);
            hash_match_pattern(hi, hasher);
        },
        MatchPattern::Or(pats) | MatchPattern::Tuple(pats) => {
            let tag: u8 = if matches!(pat, MatchPattern::Or(_)) {
                5
            } else {
                6
            };
            (tag, pats.len()).hash(hasher);
            for p in pats {
                hash_match_pattern(p, hasher);
            }
        },
    }
}

fn hash_expr_recursive<V: Hasher>(expr: &Expr, hasher: &mut V) -> Option<()> {
    match expr {
        Expr::Num(n) => (0u8, n.to_bits()).hash(hasher),
        Expr::Percent(n) => (1u8, n.to_bits()).hash(hasher),
        Expr::Angle(n) => (23u8, n.to_bits()).hash(hasher),
        Expr::Str(s) => (2u8, s).hash(hasher),
        Expr::Bool(b) => (3u8, b).hash(hasher),
        Expr::Null => 4u8.hash(hasher),
        Expr::Ident(s) => (5u8, s).hash(hasher),
        Expr::Path(p) => (6u8, p).hash(hasher),
        Expr::Index(a, b) => {
            7u8.hash(hasher);
            hash_expr_recursive(a, hasher)?;
            hash_expr_recursive(b, hasher)?;
        },
        Expr::Tuple(xs) | Expr::List(xs) => {
            let tag: u8 = if matches!(expr, Expr::Tuple(_)) { 8 } else { 9 };
            (tag, xs.len()).hash(hasher);
            for e in xs {
                hash_expr_recursive(e, hasher)?;
            }
        },
        Expr::Binary(a, op, b) => {
            10u8.hash(hasher);
            hash_expr_recursive(a, hasher)?;
            op.hash(hasher);
            hash_expr_recursive(b, hasher)?;
        },
        Expr::Unary(op, e) => {
            11u8.hash(hasher);
            op.hash(hasher);
            hash_expr_recursive(e, hasher)?;
        },
        Expr::Call(callee, args) => {
            12u8.hash(hasher);
            hash_expr_recursive(callee, hasher)?;
            args.len().hash(hasher);
            for a in args {
                a.name.hash(hasher);
                hash_expr_recursive(&a.value, hasher)?;
            }
        },
        Expr::Field(r, name) => {
            13u8.hash(hasher);
            hash_expr_recursive(r, hasher)?;
            name.hash(hasher);
        },
        Expr::QualifiedPath(p) => (14u8, p).hash(hasher),
        Expr::Closure(p, b) => {
            15u8.hash(hasher);
            p.hash(hasher);
            hash_expr_recursive(b, hasher)?;
        },
        Expr::Timeline(_) | Expr::Sequence(_) | Expr::Stagger { .. } => return None,
        Expr::Duration(s) => (20u8, s.to_bits()).hash(hasher),
        Expr::Unit => 21u8.hash(hasher),
        Expr::Color(c) => (22u8, c).hash(hasher),
        Expr::LetChain(bs, t) => {
            (16u8, bs.len()).hash(hasher);
            for (n, v) in bs {
                n.hash(hasher);
                hash_expr_recursive(v, hasher)?;
            }
            hash_expr_recursive(t, hasher)?;
        },
        Expr::Conditional(c, t, e) => {
            17u8.hash(hasher);
            hash_expr_recursive(c, hasher)?;
            hash_expr_recursive(t, hasher)?;
            hash_expr_recursive(e, hasher)?;
        },
        Expr::Match(s, arms) => {
            18u8.hash(hasher);
            hash_expr_recursive(s, hasher)?;
            arms.len().hash(hasher);
            for (p, e) in arms {
                hash_match_pattern(p, hasher);
                hash_expr_recursive(e, hasher)?;
            }
        },
        Expr::Construct(name, props) => {
            (19u8, name, props.len()).hash(hasher);
            for prop in props {
                prop.name.hash(hasher);
                hash_expr_recursive(&prop.value, hasher)?;
            }
        },
    }
    Some(())
}
