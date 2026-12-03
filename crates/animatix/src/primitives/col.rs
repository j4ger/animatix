//! Column layout container primitive.

use super::row::{LayoutKind, finalize_container_build as finalize_row_col_build};
use crate::ast::Property;
use crate::diagnostics::Diagnostic;
use crate::primitives::{BuildCtx, Primitive};
use crate::timeline::SceneDimensions;

/// The `Col` primitive.
pub struct ColPrimitive;

/// Singleton instance of `ColPrimitive`.
pub const COL: ColPrimitive = ColPrimitive;

impl Primitive for ColPrimitive {
    fn type_name(&self) -> &str {
        "Col"
    }

    fn finalize_container_build(
        &self,
        ctx: &mut BuildCtx,
        label: &str,
        props: &[Property],
    ) -> Result<(), Vec<Diagnostic>> {
        finalize_row_col_build(LayoutKind::Col, ctx, label, props)
    }

    fn evaluate(
        &self,
        _ctx: &crate::primitives::EvaluateCtx,
        _text_ctx: Option<&mut crate::primitives::TextCompileCtx>,
    ) -> Result<Option<Vec<crate::primitives::RenderCommand>>, crate::renderer::error::RenderError>
    {
        Ok(Some(vec![]))
    }

    fn default_props(&self, _scene: &SceneDimensions) -> Vec<Property> {
        super::container_props::spaced_layout_defaults()
    }
}

#[cfg(test)]
mod tests {
    use crate::test_support::build;
    use crate::timeline::LayoutType;

    #[test]
    fn col_uses_the_shared_layout_parser() {
        let report = build(
            r#"col: Col, gap: 6, padding: 4, align: "end", vertical_align: "top" {
                a: Rect, size: (10, 10)
            }"#,
        );
        let metadata = report.output.container_layout("col").expect("col metadata");
        assert_eq!(metadata.layout_type, LayoutType::Col);
        assert_eq!(metadata.gap, [6.0, 6.0]);
        assert_eq!(metadata.padding, [4.0, 4.0, 4.0, 4.0]);
        assert_eq!(metadata.align, "end");
        assert_eq!(metadata.vertical_align, "top");
    }
}
