#![allow(unused_imports, dead_code)]

pub(super) use super::super::{Affine, Camera, Geometry, Pose};
pub(super) use crate::scene::{Draw, Scene};
pub(super) use crate::timeline::{DebugRenderOptions, SceneDimensions, Timeline};
pub(super) use kurbo::Point;

pub(super) fn timeline(body: &str) -> Timeline {
    let (ast, errors) = animatix_syntax::parser::parse_source(body);
    assert!(errors.is_empty(), "{errors:?}");
    let report = Timeline::build_with_diagnostics(&ast.unwrap(), &Default::default());
    assert!(!report.diagnostics.iter().any(|d| d.is_error()), "{:?}", report.diagnostics);
    report.output
}

pub(super) const RED: &str =
    r#"block: Box3D, size:(40,40,20), color:hex_color("ef1100"), shade:"flat""#;
pub(super) const BLUE: &str =
    r#"ball: Sphere, radius:12, xyz:(0,0,2), color:hex_color("1122ff"), shade:"flat""#;

pub(super) fn fixture(first: &str, second: &str, order: &str) -> String {
    format!(
        r#"#0s
        space: Space3D, at:(32,32), view:"top", order:"{order}" {{
            a: Group {{ {first} }}
            b: Group {{ {second} }}
        }}
        #1s
        space.view = "bottom" [1s]"#
    )
}

pub(super) fn sample(tl: &Timeline, t: f64) -> Scene {
    tl.evaluate_with_debug(
        t,
        SceneDimensions {
            width: 64,
            height: 64,
        },
        DebugRenderOptions {
            compute_hit_regions: true,
            ..Default::default()
        },
        &mut None,
    )
}

// All colors in these fixtures are fully opaque, so the last covering solid
// sample also identifies the authored-mode result.
pub(super) fn color(scene: &Scene, x: u32, y: u32) -> [u8; 4] {
    let mut result = [0; 4];
    for draw in scene.draws() {
        if let Draw::Fill {
            brush, transform, ..
        }
        | Draw::FillRect {
            brush, transform, ..
        } = draw
            && let Some(brush) = brush.as_image()
        {
            let p = transform.inverse() * Point::new(x as f64 + 0.5, y as f64 + 0.5);
            let image = &brush.image;
            if p.x >= 0. && p.y >= 0. && p.x < (image.width as f64) && p.y < (image.height as f64) {
                let idx = ((p.y as usize) * image.width as usize + p.x as usize) * 4;
                let pixel = &image.data.data()[idx..idx + 4];
                if pixel[3] > 0 {
                    result.copy_from_slice(pixel);
                }
            }
        }
    }
    result
}
pub(super) fn hit(tl: &Timeline, x: u32, y: u32) -> Option<String> {
    let sample = Point::new(x as f64 + 0.5, y as f64 + 0.5);
    tl.hit_regions()
        .into_iter()
        .rev()
        .find(|(_, rect)| rect.contains(sample))
        .map(|(id, _)| id)
}

pub(super) fn widest_clip(scene: &Scene) -> f64 {
    use kurbo::Shape as _;
    scene
        .draws()
        .iter()
        .filter_map(|draw| match draw {
            Draw::Push { clip, .. } => Some(clip.bounding_box().width()),
            _ => None,
        })
        .fold(0., f64::max)
}
