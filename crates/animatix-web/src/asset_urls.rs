//! Literal asset URL discovery shared by the wasm player and native tests.
//!
//! `Image`/`Svg` actors can appear at any nesting depth: inside scenes,
//! components, sequence/always/conditional/loop blocks, keyframes, and
//! container `children` blocks. The statement walk below delegates body
//! recursion to [`animatix_syntax::walk`] so new body-bearing statements are
//! covered automatically; only inline container items need the extra walker.

use animatix_syntax::ast::{Expr, InlineItem, PositionalArg, Property, Stmt};
use animatix_syntax::parser::parse_source;
use animatix_syntax::walk::{walk_inline_items, walk_stmts};

/// Literal `url` properties on `Image`/`Svg` actors in `stmts`, in declaration
/// order and deduplicated by first occurrence.
pub fn collect_asset_urls(stmts: &[Stmt]) -> Vec<String> {
    let mut urls = Vec::new();
    walk_stmts(stmts, &mut |stmt| {
        if let Stmt::ActorDecl {
            ty,
            positional_args,
            props,
            children,
            ..
        } = stmt
        {
            push_actor_url(ty, positional_args, props, &mut urls);
            // `walk_stmts` only descends into statement bodies; container
            // children are an inline-item tree of their own.
            walk_inline_items(children, &mut |item| {
                if let InlineItem::Anonymous {
                    ty,
                    positional_args,
                    props,
                    ..
                }
                | InlineItem::Labeled {
                    ty,
                    positional_args,
                    props,
                    ..
                } = item
                {
                    push_actor_url(ty, positional_args, props, &mut urls);
                }
            });
        }
    });
    urls
}

/// Parse `source` and return its literal asset URLs. Parse errors yield no
/// URLs: `load_source` reports them with full context, and a source that does
/// not parse has no asset declarations to fetch.
pub fn collect_asset_urls_from_source(source: &str) -> Vec<String> {
    let (ast, _) = parse_source(source);
    ast.as_deref().map(collect_asset_urls).unwrap_or_default()
}

fn push_actor_url(
    ty: &str,
    positional_args: &[PositionalArg],
    props: &[Property],
    urls: &mut Vec<String>,
) {
    if animatix_core::builtins::value_prop_for_type(ty) != Some("source") {
        return;
    }
    let expr = props
        .iter()
        .find(|prop| {
            animatix_core::builtins::canonical_property_alias(ty, prop.name.as_str()) == "source"
        })
        .map(|prop| &prop.value)
        .or_else(|| positional_args.first().map(|arg| &arg.value));
    let Some(Expr::Str(url)) = expr else {
        return;
    };
    if !url.is_empty() && !urls.iter().any(|seen| seen == url) {
        urls.push(url.clone());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn urls(source: &str) -> Vec<String> {
        let (ast, errors) = parse_source(source);
        assert!(errors.is_empty(), "parse errors: {errors:?}");
        collect_asset_urls(&ast.expect("AST"))
    }

    #[test]
    fn collects_urls_from_every_scene() {
        let source = r#"
# One
hero: Image, source: "hero.png", at: (0, 0)

# Two
detail: Svg, source: "detail.svg", at: (0, 0)
"#;
        assert_eq!(urls(source), ["hero.png", "detail.svg"]);
    }

    #[test]
    fn collects_container_children_at_any_depth() {
        let source = r#"
row: Row {
    avatar: Image, source: "avatar.png"
    inner: Col {
        logo: Svg, source: "logo.svg"
    }
}
"#;
        assert_eq!(urls(source), ["avatar.png", "logo.svg"]);
    }

    #[test]
    fn collects_component_bodies() {
        let source = r#"
pub component Card(icon: Str = "card.png") {
    badge: Image, source: "badge.png"
    nested: Row {
        glyph: Svg, source: "glyph.svg"
    }
}
"#;
        assert_eq!(urls(source), ["badge.png", "glyph.svg"]);
    }

    #[test]
    fn collects_keyframes_and_nested_blocks() {
        let source = r#"
# SceneOne
#0s
first: Image, source: "first.png"
sequence {
    second: Svg, source: "second.svg"
}
always {
    third: Image, source: "third.png"
}
#1s
if true {
    fourth: Image, source: "fourth.png"
}
for item in {1, 2} {
    looped: Svg, source: "looped.svg"
}
"#;
        assert_eq!(
            urls(source),
            [
                "first.png",
                "second.svg",
                "third.png",
                "fourth.png",
                "looped.svg"
            ]
        );
    }

    #[test]
    fn dedupes_by_first_occurrence() {
        let source = r#"
# One
a: Image, source: "shared.png"
b: Svg, source: "shared.png"
c: Image, source: "other.png"
row: Row {
    d: Image, source: "shared.png"
}
"#;
        assert_eq!(urls(source), ["shared.png", "other.png"]);
    }

    #[test]
    fn ignores_dynamic_and_non_asset_urls() {
        let source = r#"
img: Image, source: dynamic_url
tile: Rect, source: "not-an-asset.png"
svg: Svg, source: ""
"#;
        assert!(urls(source).is_empty());
    }
}
