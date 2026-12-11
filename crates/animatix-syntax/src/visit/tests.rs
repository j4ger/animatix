use super::*;
use crate::ast::*;

struct IdentifierCollector {
    idents: Vec<String>,
}

impl<'ast> AstVisitor<'ast> for IdentifierCollector {
    fn visit_expr(&mut self, expr: &'ast Expr) {
        if let Expr::Ident(name) = expr {
            self.idents.push(name.clone());
        }
        walk_expr(self, expr);
    }
}

#[test]
fn visitor_collects_nested_identifiers() {
    let stmt = Stmt::LetDecl {
        is_pub: false,
        name: "x".to_string(),
        value: Expr::Binary(
            Box::new(Expr::Ident("a".to_string())),
            BinaryOp::Add,
            Box::new(Expr::Call(
                Box::new(Expr::Ident("f".to_string())),
                vec![CallArgument::positional(Expr::Ident("b".to_string()))],
            )),
        ),
        span: None,
    };

    let mut collector = IdentifierCollector { idents: Vec::new() };
    collector.visit_stmt(&stmt);
    assert_eq!(collector.idents, vec!["a".to_string(), "f".to_string(), "b".to_string()]);
}

struct IdentifierRenamer;

impl AstFolder for IdentifierRenamer {
    fn fold_expr(&mut self, expr: Expr) -> Expr {
        match expr {
            Expr::Ident(name) if name == "old" => Expr::Ident("new".to_string()),
            other => walk_fold_expr(self, other),
        }
    }
}

#[test]
fn folder_renames_identifiers_in_deep_tree() {
    let stmt = Stmt::Assignment {
        target: vec![TargetSegment::Static("rect".to_string())],
        property: "width".to_string(),
        op: crate::ast::AssignOp::Set,
        value: Expr::Binary(
            Box::new(Expr::Ident("old".to_string())),
            BinaryOp::Mul,
            Box::new(Expr::Num(2.0)),
        ),
        modifiers: vec![],
        easing: None,
        value_span: None,
        span: None,
    };

    let folded = IdentifierRenamer.fold_stmt(stmt);
    match folded {
        Stmt::Assignment { value, .. } => match value {
            Expr::Binary(left, _, _) => {
                assert_eq!(*left, Expr::Ident("new".to_string()));
            },
            other => panic!("expected binary expr, got {:?}", other),
        },
        other => panic!("expected assignment, got {:?}", other),
    }
}

#[test]
fn computed_keyframe_times_are_visited_and_folded() {
    let stmt = Stmt::Keyframe {
        cue_group: None,
        time: Time::Expression(Box::new(Expr::Ident("old".into()))),
        modifiers: vec![],
        body: vec![],
        span: None,
    };

    let mut collector = IdentifierCollector { idents: Vec::new() };
    collector.visit_stmt(&stmt);
    assert_eq!(collector.idents, vec!["old".to_string()]);

    let folded = IdentifierRenamer.fold_stmt(stmt);
    let Stmt::Keyframe {
        cue_group: None,
        time: Time::Expression(expr),
        ..
    } = folded
    else {
        panic!("expected computed keyframe time")
    };
    assert_eq!(*expr, Expr::Ident("new".into()));
}
