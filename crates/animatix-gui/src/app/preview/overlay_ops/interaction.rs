use super::execute::*;
use super::layout::painter_text_size;
use super::*;

pub fn hover_highlight_ops(
    theme: &eparts::Theme,
    hovered_actor: &str,
    hover_rect: kurbo::Rect,
    tx: PreviewTransform,
) -> Vec<PreviewOverlayOp> {
    let mut ops = Vec::new();
    let hover_color = theme.palette.accent.ghost;
    let corners = [
        kurbo::Point::new(hover_rect.x0, hover_rect.y0),
        kurbo::Point::new(hover_rect.x1, hover_rect.y0),
        kurbo::Point::new(hover_rect.x1, hover_rect.y1),
        kurbo::Point::new(hover_rect.x0, hover_rect.y1),
    ];
    for i in 0..4 {
        push_dashed(
            &mut ops,
            corners[i],
            corners[(i + 1) % 4],
            DASH_LEN,
            GAP_LEN,
            OverlayStroke::new(STROKE_WIDTH, hover_color),
        );
    }

    let hover_screen = scene_rect_to_screen(&tx, &hover_rect);
    let font = egui::FontId::proportional(12.0);
    let text_size = painter_text_size(hovered_actor, font.clone());
    let pill_size = text_size + Vec2::new(8.0, 4.0);
    let display = tx.display_rect();
    let margin = 4.0;
    let half_w = pill_size.x * 0.5;
    let half_h = pill_size.y * 0.5;
    let min_y = display.top() + margin + half_h;
    let max_y = display.bottom() - margin - half_h;
    let above_y = hover_screen.top() - half_h - 6.0;
    let tooltip_y = if min_y > max_y {
        display.center().y
    } else if above_y - half_h < display.top() + margin {
        (hover_screen.top().max(display.top()) + margin + half_h).min(max_y)
    } else {
        above_y.clamp(min_y, max_y)
    };
    let min_x = display.left() + margin + half_w;
    let max_x = display.right() - margin - half_w;
    let tooltip_x = if min_x <= max_x {
        hover_screen.center().x.clamp(min_x, max_x)
    } else {
        display.center().x
    };
    let tooltip_rect = Rect::from_center_size(egui::pos2(tooltip_x, tooltip_y), pill_size);
    push_screen_rect_fill(&mut ops, tooltip_rect, RADIUS_M, theme.palette.overlay.badge_bg);
    push_screen_rect_stroke(
        &mut ops,
        tooltip_rect,
        RADIUS_M,
        OverlayStroke::new(STROKE_WIDTH, theme.palette.border.default),
        StrokeKind::Outside,
    );
    push_screen_text(
        &mut ops,
        tooltip_rect.left_center() + Vec2::new(4.0, -text_size.y / 2.0),
        Align2::LEFT_TOP,
        hovered_actor,
        font,
        theme.palette.text.primary,
    );
    ops
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::preview::SceneDimensions;

    #[test]
    fn hover_pill_stays_inside_display_rect_for_full_canvas_actor() {
        let theme = eparts::Theme::dark();
        let dims = SceneDimensions {
            width: 1280,
            height: 720,
        };
        let preview_rect =
            egui::Rect::from_min_size(egui::pos2(100.0, 100.0), egui::vec2(640.0, 360.0));
        let tx = PreviewTransform::new(dims, preview_rect, 1.0, egui::vec2(640.0, 360.0));
        let full_canvas = kurbo::Rect::new(0.0, 0.0, 1280.0, 720.0);
        let ops = hover_highlight_ops(&theme, "bg_grid.floor", full_canvas, tx);
        let badge_rect = ops
            .iter()
            .find_map(|op| match op {
                PreviewOverlayOp::Screen(ScreenOverlayOp::RectFill { rect, .. }) => Some(*rect),
                _ => None,
            })
            .expect("hover badge fill rect");
        let display = tx.display_rect();
        assert!(
            badge_rect.top() >= display.top(),
            "badge top {} < display top {}",
            badge_rect.top(),
            display.top()
        );
        assert!(badge_rect.bottom() <= display.bottom());
        assert!(badge_rect.left() >= display.left());
        assert!(badge_rect.right() <= display.right());
    }
}
