use super::{SceneDimensions, build_checked, new_renderer, render};

const DIMS: SceneDimensions = SceneDimensions {
    width: 192,
    height: 96,
};

#[test]
fn graph_curve_stays_visible_when_zoom_moves_its_origin_offscreen() {
    let Some(mut renderer) = new_renderer() else {
        return;
    };
    let timeline = build_checked(
        r#"
config { canvas_size: (192, 96), duration: 2 }
#0s
  plane: Graph, at: (96, 48), size: (640, 96), padding: 0, x_domain: (-1,1), y_domain: (-1,1), stroke: black, grid: false, ticks: false {
    wave: PlotCurve, kind: "parametric", t_domain: (-1,1), func: (t) => (t, 0.25), stroke: red, stroke_width: 3
  }
#1s
  camera.zoom = 2
  camera.at = (450, 0)
"#,
    );
    for time in [0.25, 1.25, 0.25] {
        let frame = render(&mut renderer, &timeline, time, DIMS);
        let columns = (0..192)
            .filter(|x| {
                (0..96).any(|y| {
                    let i = (y * 192 + x) * 4;
                    frame.rgba[i] > 200 && frame.rgba[i + 1] < 50
                })
            })
            .count();
        assert!(columns > 175, "{time}: {columns} visible columns");
    }
}

#[test]
fn evaluated_curve_paint_survives_caching_function_blends_and_seeking() {
    let Some(mut renderer) = new_renderer() else {
        return;
    };
    let timeline = build_checked(
        r#"
config { canvas_size: (192, 96), duration: 5 }
#0s
  plane: Graph, at: (96, 48), size: (192, 96), padding: 0, x_domain: (-1,1), y_domain: (-1,1), stroke: black, grid: false, ticks: false {
    wave: PlotCurve, kind: "parametric", t_domain: (-1,1), func: (t) => (t, 0.5), stroke: hex_color("ff0000"), stroke_width: 0
  }
#1s
  plane.wave.stroke_width = 4
  plane.wave.stroke = hex_color("0000ff") [1s, ease: linear]
#3s
  plane.wave.func = (t) => (t, -0.5) [1s, ease: linear, blend: opacity]
  plane.wave.color = hex_color("00ff00")
"#,
    );
    for (time, sample_y, expected) in [
        (0.5, 24, [0, 0, 0]),
        (2.5, 24, [0, 0, 255]),
        (1.5, 24, [128, 0, 128]),
        (3.5, 24, [0, 128, 0]),
        (3.5, 72, [0, 128, 0]),
        (4.5, 72, [0, 255, 0]),
        (2.5, 24, [0, 0, 255]),
        (0.5, 24, [0, 0, 0]),
    ] {
        let frame = render(&mut renderer, &timeline, time, DIMS);
        let i = (192 * sample_y + 70) * 4;
        let rgb = &frame.rgba[i..i + 3];
        assert!(
            rgb.iter().zip(expected).all(|(a, b)| a.abs_diff(b) <= 4),
            "{time} y={sample_y}: {rgb:?}, expected {expected:?}"
        );
    }
}
