//! Named equation highlights follow typeset ink through transforms and formula transitions.

use animatix::timeline::SceneDimensions;
use animatix_render::offscreen::{OffscreenRenderer, RenderedFrame};

use super::common;

const SOURCE: &str = r####"
config { canvas_size: (600, 240), duration: 7 }
#0s
holder: Group, at: (230, 105) {
  eq: Equation, at: (0, 0), equation_transition: 1,
    equation_source: r##"$ #term("p", text(fill: rgb("00ff00"))[$M$]) + n + #term("q", $x$) $"##
}
#0.2s
highlight(target: holder.eq, term: "p", color: red, outline: 3, blend: normal, padding: 5, duration: 0.2s)
highlight(target: holder.eq, term: "q", color: blue, outline: 3, blend: normal, duration: 0.2s)
#0.6s
unhighlight(target: holder.eq, term: "q", duration: 0.2s)
#1s
holder.eq.equation_source = r##"$ #term("q", $x$) + n + #term("p", text(fill: rgb("00ff00"))[$M$]) $"##
holder.at = (330, 125) [1s]
holder.scale = 1.5 [1s]
#3s
holder.eq.equation_source = r##"$ #term("q", $x$) $"##
#4.2s
holder.eq.equation_source = r##"$ #term("p", text(fill: rgb("00ff00"))[$M$]) $"##
#5.5s
unhighlight(target: holder.eq, term: "p", duration: 0.2s)
"####;

fn ink(frame: &RenderedFrame, channel: usize) -> Option<(f64, f64, usize, usize)> {
    let mut x_min = usize::MAX;
    let mut y_min = usize::MAX;
    let mut x_max = 0;
    let mut y_max = 0;
    for (i, px) in frame.rgba.as_chunks::<4>().0.iter().enumerate() {
        if px[channel] > 130 && px[(channel + 1) % 3] < 65 && px[(channel + 2) % 3] < 65 {
            let x = i % frame.width as usize;
            let y = i / frame.width as usize;
            x_min = x_min.min(x);
            x_max = x_max.max(x);
            y_min = y_min.min(y);
            y_max = y_max.max(y);
        }
    }
    (x_min != usize::MAX).then(|| {
        (
            (x_min + x_max) as f64 / 2.0,
            (y_min + y_max) as f64 / 2.0,
            x_max - x_min + 1,
            y_max - y_min + 1,
        )
    })
}

#[test]
fn named_outlines_follow_reordered_ink_and_disappear_with_their_term() {
    let Ok(mut renderer) = OffscreenRenderer::new() else {
        animatix_render::testing::skip_if_no_gpu();
        return;
    };
    let dims = SceneDimensions {
        width: 600,
        height: 240,
    };
    let timeline = common::build_checked(SOURCE);
    let mut render = |time| renderer.render_timeline(&timeline, time, dims).unwrap();
    let opening = render(0.5);
    assert!(ink(&opening, 2).is_some(), "independent highlight on q");
    let mut centers = Vec::new();
    for time in [0.9, 1.25, 1.75, 2.1, 5.25] {
        let frame = render(time);
        assert!(ink(&frame, 2).is_none(), "q is unhighlighted at {time}");
        let (hx, hy, w, h) = ink(&frame, 0).expect("red outline");
        let (gx, gy, gw, gh) = ink(&frame, 1).expect("green term");
        assert!(
            (hx - gx).abs() <= 2.0 && (hy - gy).abs() <= 2.0,
            "{time}: ({hx},{hy}) vs ({gx},{gy})"
        );
        assert!(w >= gw + 8 && h >= gh + 8, "padding encloses the actual ink");
        let inside_red = (hy as usize - 3..=hy as usize + 3).any(|y| {
            let i = (y * dims.width as usize + hx as usize) * 4;
            frame.rgba[i] > 140 && frame.rgba[i + 1] < 65
        });
        assert!(!inside_red, "outline leaves the inside transparent");
        centers.push((hx, w));
    }
    assert!(centers[..4].windows(2).all(|p| p[1].0 > p[0].0 + 10.0));
    assert!(centers[3].1 as f64 > 1.4 * centers[0].1 as f64);
    for time in [3.5, 4.7] {
        let frame = render(time);
        let red_peak = frame
            .rgba
            .as_chunks::<4>()
            .0
            .iter()
            .filter(|px| px[1] < 30 && px[2] < 30)
            .map(|px| px[0])
            .max()
            .unwrap();
        assert!((120..=195).contains(&red_peak), "partially visible red at {time}: {red_peak}");
    }
    for time in [4.1, 6.1, 0.0] {
        assert!(ink(&render(time), 0).is_none(), "highlight absent at {time}");
    }
    assert_eq!(render(0.5).rgba, opening.rgba, "backward seeks restore both terms");
}

#[test]
fn term_selectors_report_unknown_names_and_invalid_owners() {
    for (source, message) in [
        (SOURCE.replace("term: \"p\"", "term: \"typo\""), "no named term 'typo'"),
        (
            SOURCE
                .replace("target: holder.eq", "target: plain")
                .replace("holder: Group", "plain: Rect, size: (10, 10)\nholder: Group"),
            "term selects a named term on an Equation",
        ),
    ] {
        let report = animatix::timeline::Timeline::build_with_diagnostics(
            &common::parse(&source),
            &Default::default(),
        );
        assert!(
            report.diagnostics.iter().any(|d| d.is_error() && d.message.contains(message)),
            "{message}: {:?}",
            report.diagnostics
        );
    }
}
