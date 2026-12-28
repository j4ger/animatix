use super::*;
use crate::ast::BinaryOp;
use crate::parser::parse_source;

fn hash_source(src: &str) -> u128 {
    let (parsed, errors) = parse_source(src);
    assert!(errors.is_empty(), "unexpected parse errors: {errors:?}");
    let stmts = parsed.expect("source should parse cleanly");
    let mut h = Fnv1a128::new();
    hash_stmts(&mut h, &stmts);
    h.finish()
}

#[test]
fn identical_asts_with_different_spans_whitespace_and_comments_hash_equally() {
    let src_a = r#"
evolve [dt: 1/120, from: 0s, to: 2s] {
pub state x = 1.0
state v = 0.0
v += (-4.0 * x) * dt
x += v * dt
}
"#;
    let src_b = r#"
// Leading comment shifting all line numbers and byte spans


// Another comment
evolve [ dt: 1 / 120 ,  from: 0s ,  to: 2s ] {
// Inner comment should be stripped
pub state x = 1.0

state v = 0.0
// Comment between updates
v += (-4.0 * x) * dt
x += v * dt
}
"#;
    assert_eq!(hash_source(src_a), hash_source(src_b));
}

#[test]
fn semantically_different_expressions_and_statements_hash_distinctly() {
    let base = "let x = a + b";
    let diff_op = "let x = a - b";
    let diff_name = "let y = a + b";
    let diff_pub = "pub let x = a + b";
    let diff_lit = "let x = a + 1";

    let h_base = hash_source(base);
    assert_ne!(h_base, hash_source(diff_op));
    assert_ne!(h_base, hash_source(diff_name));
    assert_ne!(h_base, hash_source(diff_pub));
    assert_ne!(h_base, hash_source(diff_lit));
}

#[test]
fn custom_canonical_hasher_receives_deterministic_bytes() {
    struct VecSink(Vec<u8>);
    impl CanonicalHasher for VecSink {
        fn write_raw(&mut self, bytes: &[u8]) {
            self.0.extend_from_slice(bytes);
        }
    }

    let expr_a =
        Expr::Binary(Box::new(Expr::Num(2.0)), BinaryOp::Mul, Box::new(Expr::Ident("x".into())));
    let expr_b =
        Expr::Binary(Box::new(Expr::Num(2.0)), BinaryOp::Add, Box::new(Expr::Ident("x".into())));

    let mut sink_a1 = VecSink(Vec::new());
    let mut sink_a2 = VecSink(Vec::new());
    let mut sink_b = VecSink(Vec::new());
    hash_expr(&mut sink_a1, &expr_a);
    hash_expr(&mut sink_a2, &expr_a);
    hash_expr(&mut sink_b, &expr_b);

    assert_eq!(sink_a1.0, sink_a2.0);
    assert_ne!(sink_a1.0, sink_b.0);
}

#[test]
fn nan_floats_canonicalize_consistently() {
    let mut h1 = Fnv1a128::new();
    let mut h2 = Fnv1a128::new();
    let nan_a = f64::from_bits(0x7ff8_0000_0000_0001);
    let nan_b = f64::from_bits(0x7ff8_0000_0000_0002);
    hash_expr(&mut h1, &Expr::Num(nan_a));
    hash_expr(&mut h2, &Expr::Num(nan_b));
    assert_eq!(h1.finish(), h2.finish());
}
