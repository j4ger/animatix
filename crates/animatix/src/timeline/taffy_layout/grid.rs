//! Grid layout computation.

use super::style::fixed_leaf_style;
use super::*;

/// Compute layout using Taffy for Grid containers.
pub fn compute_taffy_grid_layout(
    children: &[ChildExtent],
    gap: [f32; 2],
    padding: [f32; 4],
    cols: usize,
) -> TaffyLayoutOutput {
    compute_taffy_grid_layout_internal(children, gap, padding, cols, false, None, |_i, child| {
        (Some(ChildSizeSpec::fixed(child.half_size)), SizeConstraints::default())
    })
}

/// Compute layout for Grid containers with size specs and constraints.
pub fn compute_taffy_grid_layout_with_specs(
    children: &[ChildExtent],
    gap: [f32; 2],
    padding: [f32; 4],
    cols: usize,
    size_specs: &[Option<ChildSizeSpec>],
    constraints: &[SizeConstraints],
    parent_content_size: [f32; 2],
) -> TaffyLayoutOutput {
    let size_tracks_to_parent = size_specs
        .iter()
        .flatten()
        .any(|spec| matches!(spec.width, SizeSpec::Fill | SizeSpec::Percent(_)));
    let cols = cols.max(1);
    let cell_width = if size_tracks_to_parent && parent_content_size[0] > 0.0 {
        (parent_content_size[0] - padding[0] - padding[2] - gap[0] * (cols - 1) as f32)
            .max(cols as f32)
            / cols as f32
    } else {
        parent_content_size[0]
    };
    let child_parent_content_size = [cell_width, parent_content_size[1]];
    compute_taffy_grid_layout_internal(
        children,
        gap,
        padding,
        cols,
        true,
        size_tracks_to_parent.then_some(parent_content_size[0]),
        |i, _child| {
            let spec = size_specs.get(i).copied().flatten().map(|mut spec| {
                if !size_tracks_to_parent || parent_content_size[0] <= 0.0 {
                    return spec;
                }
                // Grid items with an auto/fill width do not reliably stretch
                // to fixed template tracks in Taffy. Resolve their relative
                // width against this cell explicitly so nested containers see
                // the final width before measuring text.
                spec.width = match spec.width {
                    SizeSpec::Fill => SizeSpec::Fixed(cell_width),
                    SizeSpec::Percent(percent) => SizeSpec::Fixed(cell_width * percent),
                    other => other,
                };
                spec
            });
            let cons = constraints.get(i).copied().unwrap_or_default();
            let _ = child_parent_content_size;
            (spec, cons)
        },
    )
}

fn compute_taffy_grid_layout_internal(
    children: &[ChildExtent],
    gap: [f32; 2],
    padding: [f32; 4],
    cols: usize,
    clamp_tracks: bool,
    track_budget_width: Option<f32>,
    mut child_spec: impl FnMut(usize, &ChildExtent) -> (Option<ChildSizeSpec>, SizeConstraints),
) -> TaffyLayoutOutput {
    if children.is_empty() {
        return TaffyLayoutOutput {
            positions: Vec::new(),
            container_size: [0.0, 0.0],
        };
    }

    let cols = cols.max(1);
    let rows = children.len().div_ceil(cols);

    let (mut col_widths, row_heights) = compute_grid_tracks(children, cols, rows);
    if let Some(budget) = track_budget_width.filter(|width| width.is_finite() && *width > 0.0) {
        // Relative-width Grid children need final cell widths before nested
        // text can be measured. A single equal-track allocation gives every
        // column a stable share of the declared content box; wrapped height
        // then feeds back into the per-row intrinsic tracks below. Grids with
        // only intrinsic children keep their content-derived track widths.
        let content_width =
            (budget - padding[0] - padding[2] - gap[0] * (cols - 1) as f32).max(cols as f32);
        col_widths.fill(content_width / cols as f32);
    }

    if clamp_tracks {
        col_widths.iter_mut().for_each(|width| *width = width.max(1.0));
    }
    let row_heights = if clamp_tracks {
        row_heights.iter().copied().map(|height| height.max(1.0)).collect()
    } else {
        row_heights
    };

    let raw_container_size = [
        padding[0]
            + col_widths.iter().sum::<f32>()
            + gap[0] * cols.saturating_sub(1) as f32
            + padding[2],
        padding[1]
            + row_heights.iter().sum::<f32>()
            + gap[1] * rows.saturating_sub(1) as f32
            + padding[3],
    ];
    let container_size = [raw_container_size[0].round(), raw_container_size[1].round()];
    let mut results: Vec<TaffyLayoutResult> = Vec::with_capacity(children.len());

    for (i, child) in children.iter().enumerate() {
        let row = i / cols;
        let col = i % cols;
        let (spec, constraints) = child_spec(i, child);
        let spec = spec.unwrap_or_else(|| ChildSizeSpec::fixed(child.half_size));
        let child_size = resolve_grid_child_size(
            spec,
            child.half_size,
            constraints,
            col_widths[col],
            row_heights[row],
        );
        let raw_left = padding[0] + col_widths[..col].iter().sum::<f32>() + gap[0] * col as f32;
        let raw_top = padding[1] + row_heights[..row].iter().sum::<f32>() + gap[1] * row as f32;
        // Taffy rounds the layout tree by absolute edges. Round both edges
        // together so a fractional track does not accumulate one-pixel drift
        // across later columns or rows.
        let left = raw_left.round();
        let top = raw_top.round();
        let size = [
            (raw_left + child_size[0]).round() - left,
            (raw_top + child_size[1]).round() - top,
        ];
        results.push(TaffyLayoutResult {
            position: [
                left + size[0] / 2.0 - container_size[0] / 2.0,
                top + size[1] / 2.0 - container_size[1] / 2.0,
            ],
            size,
        });
    }

    TaffyLayoutOutput {
        positions: results,
        container_size,
    }
}

fn resolve_grid_child_size(
    spec: ChildSizeSpec,
    half_size: [f32; 2],
    constraints: SizeConstraints,
    track_width: f32,
    track_height: f32,
) -> [f32; 2] {
    let measured = [half_size[0] * 2.0, half_size[1] * 2.0];
    let width = match spec.width {
        SizeSpec::Fixed(value) => value,
        SizeSpec::Percent(percent) => track_width * percent,
        SizeSpec::Auto | SizeSpec::Fit if measured[0] > 0.0 => measured[0],
        SizeSpec::Auto | SizeSpec::Fit | SizeSpec::Fill => track_width,
    };
    let height = match spec.height {
        SizeSpec::Fixed(value) => value,
        SizeSpec::Percent(percent) => track_height * percent,
        SizeSpec::Auto | SizeSpec::Fit if measured[1] > 0.0 => measured[1],
        SizeSpec::Auto | SizeSpec::Fit | SizeSpec::Fill => track_height,
    };
    [
        clamp_grid_dimension(width, constraints.min_width, constraints.max_width),
        clamp_grid_dimension(height, constraints.min_height, constraints.max_height),
    ]
}

fn clamp_grid_dimension(value: f32, min: Option<f32>, max: Option<f32>) -> f32 {
    let value = min.map_or(value, |min| value.max(min));
    max.filter(|max| max.is_finite()).map_or(value, |max| value.min(max))
}

/// Compute grid column widths and row heights.
fn compute_grid_tracks(children: &[ChildExtent], cols: usize, rows: usize) -> (Vec<f32>, Vec<f32>) {
    let cols = cols.max(1);
    let rows = rows.max(1);

    let mut col_widths = vec![0.0f32; cols];
    let mut row_heights = vec![0.0f32; rows];

    for (index, child) in children.iter().enumerate() {
        // Reuse the shared fixed-leaf style so grid track measurement and the
        // linear path derive an intrinsic child extent the same way.
        let leaf = fixed_leaf_style(child.half_size);
        let (child_w, child_h) = (leaf.size.width.value(), leaf.size.height.value());
        let row = index / cols;
        let col = index % cols;
        col_widths[col] = col_widths[col].max(child_w);
        row_heights[row] = row_heights[row].max(child_h);
    }

    (col_widths, row_heights)
}
