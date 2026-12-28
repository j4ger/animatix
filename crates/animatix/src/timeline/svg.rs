use kurbo::{BezPath, Shape};
use peniko::Color;
use usvg::{Node, Options, Tree};

use super::VelloPath;

/// Compute the half-size bounding box of a set of SVG paths.
pub fn measure_svg_paths(paths: &[VelloPath]) -> [f32; 2] {
    let mut min_x = f64::INFINITY;
    let mut max_x = f64::NEG_INFINITY;
    let mut min_y = f64::INFINITY;
    let mut max_y = f64::NEG_INFINITY;

    for path in paths {
        let bounds = path.path.bounding_box();
        min_x = min_x.min(bounds.x0);
        max_x = max_x.max(bounds.x1);
        min_y = min_y.min(bounds.y0);
        max_y = max_y.max(bounds.y1);
    }

    if min_x.is_finite() && max_x.is_finite() && min_y.is_finite() && max_y.is_finite() {
        [
            ((max_x - min_x) as f32) / 2.0,
            ((max_y - min_y) as f32) / 2.0,
        ]
    } else {
        [0.0, 0.0]
    }
}

/// Center a set of SVG paths around the origin by translating their bounding box.
pub fn center_svg_paths(paths: &mut [VelloPath]) {
    let mut min_x = f64::INFINITY;
    let mut max_x = f64::NEG_INFINITY;
    let mut min_y = f64::INFINITY;
    let mut max_y = f64::NEG_INFINITY;

    for path in paths.iter() {
        let bounds = path.path.bounding_box();
        min_x = min_x.min(bounds.x0);
        max_x = max_x.max(bounds.x1);
        min_y = min_y.min(bounds.y0);
        max_y = max_y.max(bounds.y1);
    }

    if min_x.is_finite() && max_x.is_finite() && min_y.is_finite() && max_y.is_finite() {
        let center_x = (min_x + max_x) / 2.0;
        let center_y = (min_y + max_y) / 2.0;
        let offset = kurbo::Affine::translate((-center_x, -center_y));

        for path in paths.iter_mut() {
            std::sync::Arc::make_mut(&mut path.path).apply_affine(offset);
        }
    }
}

/// Result of extracting a named node from an SVG document with a two-level pivot.
#[derive(Clone, Debug)]
pub struct ParsedSvgNode {
    /// Vector paths for the extracted node, centered around the node's own bounds center.
    pub paths: Vec<VelloPath>,
    /// Offset from the full SVG document's bounds center to this node's bounds center.
    pub part_offset: [f32; 2],
}

fn paths_bounds_center(paths: &[VelloPath]) -> Option<[f64; 2]> {
    let mut min_x = f64::INFINITY;
    let mut max_x = f64::NEG_INFINITY;
    let mut min_y = f64::INFINITY;
    let mut max_y = f64::NEG_INFINITY;

    for path in paths {
        let bounds = path.path.bounding_box();
        min_x = min_x.min(bounds.x0);
        max_x = max_x.max(bounds.x1);
        min_y = min_y.min(bounds.y0);
        max_y = max_y.max(bounds.y1);
    }

    if min_x.is_finite() && max_x.is_finite() && min_y.is_finite() && max_y.is_finite() {
        Some([(min_x + max_x) / 2.0, (min_y + max_y) / 2.0])
    } else {
        None
    }
}

fn collect_usvg_path(p: &usvg::Path, paths: &mut Vec<VelloPath>) {
    let mut bez_path = BezPath::new();
    for segment in p.data().segments() {
        match segment {
            usvg::tiny_skia_path::PathSegment::MoveTo(pt) => {
                bez_path.move_to((pt.x as f64, pt.y as f64));
            },
            usvg::tiny_skia_path::PathSegment::LineTo(pt) => {
                bez_path.line_to((pt.x as f64, pt.y as f64));
            },
            usvg::tiny_skia_path::PathSegment::QuadTo(p1, p2) => {
                bez_path.quad_to((p1.x as f64, p1.y as f64), (p2.x as f64, p2.y as f64));
            },
            usvg::tiny_skia_path::PathSegment::CubicTo(p1, p2, p3) => {
                bez_path.curve_to(
                    (p1.x as f64, p1.y as f64),
                    (p2.x as f64, p2.y as f64),
                    (p3.x as f64, p3.y as f64),
                );
            },
            usvg::tiny_skia_path::PathSegment::Close => {
                bez_path.close_path();
            },
        }
    }

    let mut fill_color = None;
    if let Some(fill) = p.fill() {
        if let usvg::Paint::Color(c) = fill.paint() {
            fill_color = Some(Color::from_rgba8(c.red, c.green, c.blue, fill.opacity().to_u8()));
        } else {
            fill_color = Some(Color::BLACK);
        }
    }

    let mut stroke_opts = None;
    if let Some(stroke) = p.stroke() {
        if let usvg::Paint::Color(c) = stroke.paint() {
            stroke_opts = Some((
                Color::from_rgba8(c.red, c.green, c.blue, stroke.opacity().to_u8()),
                stroke.width().get(),
            ));
        } else {
            stroke_opts = Some((Color::BLACK, stroke.width().get()));
        }
    }

    let t = p.abs_transform();
    let affine = kurbo::Affine::new([
        t.sx as f64,
        t.ky as f64,
        t.kx as f64,
        t.sy as f64,
        t.tx as f64,
        t.ty as f64,
    ]);
    let bez_path = affine * bez_path;

    paths.push(VelloPath {
        path: std::sync::Arc::new(bez_path),
        fill: fill_color,
        stroke: stroke_opts,
        line_cap: 0,
        line_join: 0,
        dash_pattern: None,
        dash_offset: 0.0,
        fill_gradient: None,
        stroke_gradient: None,
    });
}

fn collect_group_paths(group: &usvg::Group, paths: &mut Vec<VelloPath>) {
    for node in group.children() {
        match node {
            Node::Group(g) => collect_group_paths(g, paths),
            Node::Path(p) => collect_usvg_path(p, paths),
            Node::Image(_) | Node::Text(_) => {},
        }
    }
}

fn find_and_collect_node_paths(
    group: &usvg::Group,
    node_id: &str,
    out: &mut Vec<VelloPath>,
) -> bool {
    for node in group.children() {
        match node {
            Node::Group(g) if g.id() == node_id => {
                collect_group_paths(g, out);
                return true;
            },
            Node::Group(g) => {
                if find_and_collect_node_paths(g, node_id, out) {
                    return true;
                }
            },
            Node::Path(p) if p.id() == node_id => {
                collect_usvg_path(p, out);
                return true;
            },
            Node::Path(_) | Node::Image(_) | Node::Text(_) => {},
        }
    }
    false
}

/// Parse an SVG string into a list of `VelloPath` objects.
pub fn parse_svg(svg_data: &str) -> Result<Vec<VelloPath>, String> {
    let opt = Options::default();
    let tree = Tree::from_str(svg_data, &opt).map_err(|error| format!("{error:?}"))?;

    let mut paths = Vec::new();
    collect_group_paths(tree.root(), &mut paths);
    center_svg_paths(&mut paths);

    Ok(paths)
}

/// Parse a named node (`id`) from an SVG string, returning paths centered on the
/// node's own bounds center plus `part_offset` (node center minus full document center).
pub fn parse_svg_node(svg_data: &str, node_id: &str) -> Result<ParsedSvgNode, String> {
    let opt = Options::default();
    let tree = Tree::from_str(svg_data, &opt).map_err(|error| format!("{error:?}"))?;

    let mut all_paths = Vec::new();
    collect_group_paths(tree.root(), &mut all_paths);
    let doc_center = paths_bounds_center(&all_paths).unwrap_or([0.0, 0.0]);

    let mut node_paths = Vec::new();
    if !find_and_collect_node_paths(tree.root(), node_id, &mut node_paths) {
        return Err(format!("SVG node '{node_id}' not found"));
    }
    if node_paths.is_empty() {
        return Err(format!("SVG node '{node_id}' contains no vector paths"));
    }
    let node_center = paths_bounds_center(&node_paths).unwrap_or([0.0, 0.0]);
    let part_offset = [
        (node_center[0] - doc_center[0]) as f32,
        (node_center[1] - doc_center[1]) as f32,
    ];
    center_svg_paths(&mut node_paths);

    Ok(ParsedSvgNode {
        paths: node_paths,
        part_offset,
    })
}

/// Read and parse an SVG file.
pub fn parse_svg_file(path: &str) -> Result<Vec<VelloPath>, String> {
    let svg_content = std::fs::read_to_string(path)
        .map_err(|error| format!("Failed to read SVG file '{path}': {error}"))?;
    parse_svg(&svg_content)
}

/// Read and parse a named node from an SVG file.
pub fn parse_svg_node_file(path: &str, node_id: &str) -> Result<ParsedSvgNode, String> {
    let svg_content = std::fs::read_to_string(path)
        .map_err(|error| format!("Failed to read SVG file '{path}': {error}"))?;
    parse_svg_node(&svg_content, node_id)
}
