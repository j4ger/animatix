use animatix::timeline::{DebugRenderOptions, SceneDimensions, SpatialDepthMode};

use super::new_renderer;

#[test]
fn spatial_cylinder_pulse_flows_with_pattern_phase() {
    let Some(mut renderer) = new_renderer() else {
        return;
    };
    let timeline = super::build(
        r#"
config { canvas_size:(96,64), duration:1s }
#0s
stage: Space3D, at:(48,32), view:ortho(0, 20deg), lighting:studio_pbr {
    pipe: Cylinder, radius:12, height:68, rotate:(0, 90deg, 0),
        color:#38bdf8, surface_pattern:"pulse", pattern_phase:0, emissive:0.8
}
stage.pipe.pattern_phase = 0.5 [1s]
"#,
    );
    let dims = SceneDimensions {
        width: 96,
        height: 64,
    };
    let opts = DebugRenderOptions {
        spatial_depth: SpatialDepthMode::Gpu,
        ..Default::default()
    };
    let (f0, _) = renderer.render_canvas_observable(&timeline, 0.0, dims, opts).unwrap();
    let (f1, _) = renderer.render_canvas_observable(&timeline, 0.5, dims, opts).unwrap();
    let changed_pixels = f0
        .rgba
        .as_chunks::<4>()
        .0
        .iter()
        .zip(f1.rgba.as_chunks::<4>().0)
        .filter(|(a, b)| {
            a[0].abs_diff(b[0]) > 8 || a[1].abs_diff(b[1]) > 8 || a[2].abs_diff(b[2]) > 8
        })
        .count();
    assert!(
        changed_pixels > 40,
        "Cylinder with surface_pattern: pulse must animate across pattern_phase (changed={changed_pixels})"
    );
}

#[test]
fn spatial_section_cap_color_and_hatch_modify_cut_pixels() {
    let Some(mut renderer) = new_renderer() else {
        return;
    };
    let plain = super::build(
        r#"
config { canvas_size:(96,96) }
#0s
stage: Space3D, at:(48,48), view:ortho(-28deg, 24deg), lighting:studio_pbr {
    cut: Group, section_normal:(1, 0, 0), section_offset:0 {
        block: Box3D, size:(44, 44, 44), color:#334155
    }
}
"#,
    );
    let hatched = super::build(
        r#"
config { canvas_size:(96,96) }
#0s
stage: Space3D, at:(48,48), view:ortho(-28deg, 24deg), lighting:studio_pbr {
    cut: Group, section_normal:(1, 0, 0), section_offset:0,
        section_cap_color:#f59e0b, section_hatch:true {
        block: Box3D, size:(44, 44, 44), color:#334155
    }
}
"#,
    );
    let dims = SceneDimensions {
        width: 96,
        height: 96,
    };
    let opts = DebugRenderOptions {
        spatial_depth: SpatialDepthMode::Gpu,
        ..Default::default()
    };
    let (p0, _) = renderer.render_canvas_observable(&plain, 0.0, dims, opts).unwrap();
    let (p1, _) = renderer.render_canvas_observable(&hatched, 0.0, dims, opts).unwrap();
    let changed_pixels = p0
        .rgba
        .as_chunks::<4>()
        .0
        .iter()
        .zip(p1.rgba.as_chunks::<4>().0)
        .filter(|(a, b)| a[0].abs_diff(b[0]) > 25)
        .count();
    assert!(
        changed_pixels > 150,
        "section_cap_color + section_hatch must visibly style the cut cap (changed={changed_pixels})"
    );
}

#[test]
fn analytic_sphere_and_cylinder_blur_under_dof() {
    let Some(mut renderer) = new_renderer() else {
        return;
    };
    let make_scene = |blur: f32| {
        super::build(&format!(
            r#"
config {{ canvas_size:(128, 128), bg:#000000 }}
#0s
stage: Space3D, at:(64, 64), size:(128, 128), view:perspective(0, 0, distance:180),
    dof_focus:180, dof_range:4, dof_blur:{blur}, lighting:studio_pbr {{
    orb: Sphere, radius:14, xyz:(-28, -70, 0), color:#ff3333
    rod: Cylinder, radius:10, height:28, xyz:(28, -70, 0), color:#3388ff, opacity:0.65
}}
"#
        ))
    };
    let dims = SceneDimensions {
        width: 128,
        height: 128,
    };
    let opts = DebugRenderOptions {
        spatial_depth: SpatialDepthMode::Gpu,
        ..Default::default()
    };
    let (sharp, _) = renderer.render_canvas_observable(&make_scene(0.0), 0.0, dims, opts).unwrap();
    let (blurred, _) =
        renderer.render_canvas_observable(&make_scene(18.0), 0.0, dims, opts).unwrap();

    let mut sphere_bokeh_pixels = 0usize;
    let mut cylinder_bokeh_pixels = 0usize;
    let mut cylinder_center_lit = 0usize;
    for y in 0..128usize {
        for x in 0..128usize {
            let i = (y * 128 + x) * 4;
            let [sr, sg, sb, _] = [
                sharp.rgba[i],
                sharp.rgba[i + 1],
                sharp.rgba[i + 2],
                sharp.rgba[i + 3],
            ];
            let [br, _bg, bb, _] = [
                blurred.rgba[i],
                blurred.rgba[i + 1],
                blurred.rgba[i + 2],
                blurred.rgba[i + 3],
            ];
            let sharp_bg = sr <= 4 && sg <= 4 && sb <= 4;
            if x < 64 && sharp_bg && br >= 12 {
                sphere_bokeh_pixels += 1;
            }
            if x >= 64 {
                if bb >= 40 {
                    cylinder_center_lit += 1;
                }
                if sharp_bg && bb >= 8 {
                    cylinder_bokeh_pixels += 1;
                }
            }
        }
    }
    assert!(
        sphere_bokeh_pixels >= 40,
        "opaque analytic Sphere must write DoF CoC and bleed bokeh outside its sharp silhouette (got {sphere_bokeh_pixels})"
    );
    assert!(
        cylinder_center_lit >= 80,
        "translucent analytic Cylinder must render in separated DoF translucency pass (got {cylinder_center_lit})"
    );
    assert!(
        cylinder_bokeh_pixels >= 20,
        "translucent analytic Cylinder must write translucent DoF CoC and bleed bokeh (got {cylinder_bokeh_pixels})"
    );
}

#[test]
fn translucent_box_quads_use_separate_dof_translucency_pass() {
    let Some(mut renderer) = new_renderer() else {
        return;
    };
    let make_scene = |blur: f32| {
        super::build(&format!(
            r#"
config {{ canvas_size:(128, 128), bg:#000000 }}
#0s
stage: Space3D, at:(64, 64), size:(128, 128), view:perspective(0, 0, distance:180),
    dof_focus:180, dof_range:4, dof_blur:{blur}, lighting:studio_pbr {{
    backdrop: Box3D, size:(46, 30, 12), xyz:(-10, -70, 0), color:#ff3333
    glass: Box3D, size:(24, 24, 24), xyz:(10, 50, 0), color:#33aaff, opacity:0.45
}}
"#
        ))
    };
    let dims = SceneDimensions {
        width: 128,
        height: 128,
    };
    let opts = DebugRenderOptions {
        spatial_depth: SpatialDepthMode::Gpu,
        ..Default::default()
    };
    let (sharp, _) = renderer.render_canvas_observable(&make_scene(0.0), 0.0, dims, opts).unwrap();
    let (blurred, _) =
        renderer.render_canvas_observable(&make_scene(18.0), 0.0, dims, opts).unwrap();

    let mut backdrop_bokeh_pixels = 0usize;
    let mut glass_bokeh_pixels = 0usize;
    let mut center_blended_pixels = 0usize;
    for y in 0..128usize {
        for x in 0..128usize {
            let i = (y * 128 + x) * 4;
            let [sr, sg, sb, _] = [
                sharp.rgba[i],
                sharp.rgba[i + 1],
                sharp.rgba[i + 2],
                sharp.rgba[i + 3],
            ];
            let [br, _bg, bb, _] = [
                blurred.rgba[i],
                blurred.rgba[i + 1],
                blurred.rgba[i + 2],
                blurred.rgba[i + 3],
            ];
            let sharp_bg = sr <= 4 && sg <= 4 && sb <= 4;
            if sharp_bg && br >= 10 {
                backdrop_bokeh_pixels += 1;
            }
            if sharp_bg && bb >= 8 {
                glass_bokeh_pixels += 1;
            }
            if (48..80).contains(&x) && (48..80).contains(&y) && br >= 25 && bb >= 25 {
                center_blended_pixels += 1;
            }
        }
    }
    assert!(
        center_blended_pixels >= 32,
        "translucent Box3D must composite over the opaque backdrop in DoF (got {center_blended_pixels})"
    );
    assert!(
        backdrop_bokeh_pixels >= 30,
        "opaque backdrop behind translucent Box3D must still blur cleanly (got {backdrop_bokeh_pixels})"
    );
    assert!(
        glass_bokeh_pixels >= 20,
        "translucent Box3D quads must write translucent DoF CoC and bleed bokeh (got {glass_bokeh_pixels})"
    );
}
