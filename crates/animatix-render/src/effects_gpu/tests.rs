use animatix::timeline::effects::{
    EFFECTS, EffectChain, EffectInstance, EffectParamKind, EffectParamSpec, EffectPassSpec,
    PluginEffectData, register_extension_effect, unregister_extension_effect,
};
use animatix_core::effect::{EffectParamValue, EffectParams};

use super::helpers::ALPHA_CONVERSION_WGSL;
use super::{EffectsExtent, EffectsGpu, FORMAT, FRAGMENT_ENTRY, FULLSCREEN_VERTEX};

mod harness;
mod pixels;
mod spatial_alpha;

#[test]
fn effect_plan_enforces_the_context_slot_limit() {
    let Some(mut harness) = harness::EffectHarness::new() else {
        return;
    };
    let effect = harness::effect_chain(
        "Grain",
        vec![
            EffectParamValue::F32(0.2),
            EffectParamValue::F32(7.0),
            EffectParamValue::Bool(false),
        ],
    )
    .instances
    .remove(0);
    let mut chain = EffectChain {
        instances: vec![effect.clone(); super::MAX_CHAIN_PASSES],
        time_ms: 0.0,
        ..Default::default()
    };
    assert_eq!(harness.effects.plan_effect_passes(&chain, 1.0).unwrap().len(), 64);
    chain.instances.push(effect);
    let Err(error) = harness.effects.plan_effect_passes(&chain, 1.0) else {
        panic!("65 effect passes must exceed the context slot limit");
    };
    assert!(error.contains("65") && error.contains("64"), "{error}");
}

#[test]
fn pixel_scaling_respects_the_parameter_schema() {
    use super::helpers::scale_pixel_parameters;

    let radius =
        EffectParamSpec::new("radius", EffectParamKind::F32, EffectParamValue::F32(0.0), 0, 4)
            .pixel();
    let amount =
        EffectParamSpec::new("amount", EffectParamKind::F32, EffectParamValue::F32(0.0), 0, 4);
    let mut scalar = 20.0f32.to_le_bytes();
    scale_pixel_parameters(&[amount], 0.5, &mut scalar);
    assert_eq!(f32::from_le_bytes(scalar), 20.0);
    scale_pixel_parameters(&[radius], 0.5, &mut scalar);
    assert_eq!(f32::from_le_bytes(scalar), 10.0);

    let offset = EffectParamSpec::new(
        "offset",
        EffectParamKind::Vec2,
        EffectParamValue::Vec2([0.0, 0.0]),
        0,
        8,
    )
    .pixel();
    let mut vector = [4.0f32.to_le_bytes(), (-8.0f32).to_le_bytes()].concat();
    scale_pixel_parameters(&[offset], 0.25, &mut vector);
    assert_eq!(vector, [1.0f32.to_le_bytes(), (-2.0f32).to_le_bytes()].concat());
}

#[test]
fn all_builtin_fragment_shaders_validate_and_expose_fullscreen_entries() {
    assert_eq!(EFFECTS.len(), 16);
    for effect in EFFECTS {
        let shader = effect
            .fragment_shader()
            .unwrap_or_else(|| panic!("{} has no fragment shader", effect.type_name()));
        let module = naga::front::wgsl::parse_str(shader)
            .unwrap_or_else(|error| panic!("{} WGSL parse failed: {error}", effect.type_name()));
        naga::valid::Validator::new(
            naga::valid::ValidationFlags::all(),
            naga::valid::Capabilities::all(),
        )
        .validate(&module)
        .unwrap_or_else(|error| panic!("{} WGSL validation failed: {error}", effect.type_name()));
        let (_, params) = module
            .global_variables
            .iter()
            .find(|(_, global)| {
                global
                    .binding
                    .as_ref()
                    .is_some_and(|binding| binding.group == 0 && binding.binding == 2)
            })
            .unwrap_or_else(|| panic!("{} has no author uniform", effect.type_name()));
        let naga::TypeInner::Struct { span, .. } = module.types[params.ty].inner else {
            panic!("{} author uniform must be a struct", effect.type_name());
        };
        assert_eq!(
            span,
            effect.author_uniform_size(),
            "{} WGSL author uniform must match the 16-byte-aligned host buffer",
            effect.type_name(),
        );
        assert!(module.entry_points.iter().any(|entry| {
            entry.name == FULLSCREEN_VERTEX && entry.stage == naga::ShaderStage::Vertex
        }));
        assert!(module.entry_points.iter().any(|entry| {
            entry.name == FRAGMENT_ENTRY && entry.stage == naga::ShaderStage::Fragment
        }));
    }

    let alpha_module = naga::front::wgsl::parse_str(ALPHA_CONVERSION_WGSL)
        .expect("alpha conversion shader must parse");
    naga::valid::Validator::new(
        naga::valid::ValidationFlags::all(),
        naga::valid::Capabilities::all(),
    )
    .validate(&alpha_module)
    .expect("alpha conversion shader must validate");
}

#[test]
fn all_builtin_fragment_pipelines_execute_on_a_headless_device() {
    let Some((device, queue)) = pollster::block_on(crate::test_support::create_headless_device(
        "Animatix Portable Effect Test Device",
    )) else {
        return;
    };
    let width = 8;
    let height = 8;
    let input = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("Animatix Portable Effect Test Input"),
        size: wgpu::Extent3d {
            width,
            height,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: FORMAT,
        usage: wgpu::TextureUsages::TEXTURE_BINDING
            | wgpu::TextureUsages::COPY_DST
            | wgpu::TextureUsages::COPY_SRC
            | wgpu::TextureUsages::RENDER_ATTACHMENT,
        view_formats: &[],
    });
    let pixels: Vec<u8> = (0..height)
        .flat_map(|y| {
            (0..width).flat_map(move |x| {
                let alpha = if (x + y) % 3 == 0 { 128u8 } else { 255u8 };
                let alpha = u16::from(alpha);
                [
                    ((x * 30 * u32::from(alpha) / 255) as u8),
                    ((y * 30 * u32::from(alpha) / 255) as u8),
                    (((x + y) * 15 * u32::from(alpha) / 255) as u8),
                    alpha as u8,
                ]
            })
        })
        .collect();
    queue.write_texture(
        wgpu::TexelCopyTextureInfo {
            texture: &input,
            mip_level: 0,
            origin: wgpu::Origin3d::ZERO,
            aspect: wgpu::TextureAspect::All,
        },
        &pixels,
        wgpu::TexelCopyBufferLayout {
            offset: 0,
            bytes_per_row: Some(width * 4),
            rows_per_image: Some(height),
        },
        wgpu::Extent3d {
            width,
            height,
            depth_or_array_layers: 1,
        },
    );
    let input_view = input.create_view(&wgpu::TextureViewDescriptor::default());
    let mut executor = EffectsGpu::new(device.clone(), queue);
    for descriptor in EFFECTS {
        let mut params = EffectParams {
            values: descriptor.params().iter().map(|spec| spec.identity).collect(),
        };
        if let Some(first) = descriptor.params().first() {
            params.values[0] = match first.identity {
                EffectParamValue::F32(value) => {
                    EffectParamValue::F32(if value == 0.0 { 0.5 } else { value + 0.25 })
                },
                EffectParamValue::U32(value) => EffectParamValue::U32(value.saturating_add(1)),
                EffectParamValue::Vec2(value) => {
                    EffectParamValue::Vec2([value[0] + 1.0, value[1] - 1.0])
                },
                EffectParamValue::Vec4(value) => {
                    EffectParamValue::Vec4([value[0] + 0.25, value[1], value[2], value[3]])
                },
                EffectParamValue::Bool(value) => EffectParamValue::Bool(!value),
            };
        }
        let chain = EffectChain {
            instances: vec![EffectInstance {
                id: animatix_core::effect::EffectId::new(descriptor.type_name()),
                enabled: true,
                params,
            }],
            time_ms: 250.0,
            ..Default::default()
        };
        let validation_scope = device.push_error_scope(wgpu::ErrorFilter::Validation);
        let output = executor
            .apply(
                &input_view,
                &chain,
                EffectsExtent {
                    width,
                    height,
                    origin: [0.0, 0.0],
                },
                1.0,
            )
            .unwrap_or_else(|error| panic!("{} apply failed: {error}", descriptor.type_name()));
        let error = pollster::block_on(validation_scope.pop());
        assert!(
            error.is_none(),
            "{} render pipeline validation failed: {error:?}",
            descriptor.type_name()
        );
        assert_eq!(output.view.texture().width(), width);
        assert_eq!(output.view.texture().height(), height);
        assert!(
            output.view.texture().usage().contains(wgpu::TextureUsages::COPY_SRC),
            "{} output must support the shared frame copy",
            descriptor.type_name()
        );
    }
}

#[cfg(not(target_arch = "wasm32"))]
#[test]
fn extension_compute_effect_runs_pixelate_shader() {
    const EFFECT_NAME: &str = "PortableComputePixelateCheck";
    const PIXELATE_WGSL: &str = r#"
struct PixelateParams {
    size: f32,
    _pad0: f32,
    _pad1: f32,
    _pad2: f32,
}

struct EffectContext {
    tex_size: vec2<u32>,
    _pad0: vec2<u32>,
    inv_size: vec2<f32>,
    _pad1: vec2<f32>,
    pass_index: u32,
    pass_count: u32,
    time_ms: f32,
    _pad2: f32,
}

@group(0) @binding(0) var src: texture_2d<f32>;
@group(0) @binding(1) var dst: texture_storage_2d<rgba8unorm, write>;
@group(0) @binding(2) var<uniform> params: PixelateParams;
@group(0) @binding(3) var<uniform> ctx: EffectContext;
@group(0) @binding(4) var samp: sampler;

@compute @workgroup_size(16, 16)
fn main(@builtin(global_invocation_id) gid: vec3<u32>) {
    let coord = vec2<u32>(gid.x, gid.y);
    let size = ctx.tex_size;
    if (coord.x >= size.x || coord.y >= size.y) {
        return;
    }
    let texel = textureLoad(src, vec2<i32>(coord), 0);
    if (params.size < 1.5) {
        textureStore(dst, coord, texel);
        return;
    }
    let block = max(params.size, 2.0);
    let cell = (floor(vec2<f32>(coord) / vec2<f32>(block)) + vec2<f32>(0.5)) * vec2<f32>(block);
    let uv = cell / vec2<f32>(size);
    let sampled = textureSampleLevel(src, samp, uv, 0.0);
    textureStore(dst, coord, vec4<f32>(sampled.rgb, texel.a));
}
"#;

    let Some((device, queue)) = pollster::block_on(crate::test_support::create_headless_device(
        "Animatix Extension Effect Test Device",
    )) else {
        return;
    };
    let data = PluginEffectData {
        type_name: EFFECT_NAME.into(),
        display_name: "Pixelate check".into(),
        params: vec![EffectParamSpec::new(
            "size",
            EffectParamKind::F32,
            EffectParamValue::F32(0.0),
            0,
            4,
        )],
        passes: vec![EffectPassSpec::new("Pixelate", PIXELATE_WGSL, "main")],
        author_uniform_size: 16,
        support_px: 0.0,
    };
    assert_eq!(register_extension_effect(data).as_deref(), Some(EFFECT_NAME));

    let width = 16;
    let height = 16;
    let input = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("Animatix Pixelate Check Input"),
        size: wgpu::Extent3d {
            width,
            height,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: FORMAT,
        usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
        view_formats: &[],
    });
    let pixels: Vec<u8> = (0..height)
        .flat_map(|y| (0..width).flat_map(move |x| [((x * 13) as u8), ((y * 13) as u8), 90, 255]))
        .collect();
    queue.write_texture(
        wgpu::TexelCopyTextureInfo {
            texture: &input,
            mip_level: 0,
            origin: wgpu::Origin3d::ZERO,
            aspect: wgpu::TextureAspect::All,
        },
        &pixels,
        wgpu::TexelCopyBufferLayout {
            offset: 0,
            bytes_per_row: Some(width * 4),
            rows_per_image: Some(height),
        },
        wgpu::Extent3d {
            width,
            height,
            depth_or_array_layers: 1,
        },
    );
    let chain = EffectChain {
        instances: vec![EffectInstance {
            id: animatix_core::effect::EffectId::new(EFFECT_NAME),
            enabled: true,
            params: EffectParams {
                values: vec![EffectParamValue::F32(4.0)],
            },
        }],
        time_ms: 0.0,
        ..Default::default()
    };
    let input_view = input.create_view(&wgpu::TextureViewDescriptor::default());
    let mut executor = EffectsGpu::new(device.clone(), queue.clone());
    let validation_scope = device.push_error_scope(wgpu::ErrorFilter::Validation);
    let result = executor.apply(
        &input_view,
        &chain,
        EffectsExtent {
            width,
            height,
            origin: [0.0, 0.0],
        },
        1.0,
    );
    let error = pollster::block_on(validation_scope.pop());
    let output = result.expect("native compute-only effect should execute");
    assert!(error.is_none(), "Pixelate pipeline validation failed: {error:?}");
    assert!(output.view.texture().usage().contains(wgpu::TextureUsages::COPY_SRC));
    let output_pixels = readback_rgba(&device, &queue, output.view.texture(), width, height);
    let first = pixel(&output_pixels, width, 0, 0);
    let same_cell = pixel(&output_pixels, width, 3, 3);
    let source = pixel(&pixels, width, 0, 0);
    assert_eq!(first, same_cell, "Pixelate should share color within one cell");
    assert_ne!(first, source, "Pixelate should sample the cell center");

    unregister_extension_effect(EFFECT_NAME);
}

fn readback_rgba(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    texture: &wgpu::Texture,
    width: u32,
    height: u32,
) -> Vec<u8> {
    let bytes_per_row = (width * 4).next_multiple_of(256);
    let buffer = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("Animatix effect test readback"),
        size: u64::from(bytes_per_row * height),
        usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
        mapped_at_creation: false,
    });
    let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
        label: Some("Animatix effect test readback encoder"),
    });
    encoder.copy_texture_to_buffer(
        wgpu::TexelCopyTextureInfo {
            texture,
            mip_level: 0,
            origin: wgpu::Origin3d::ZERO,
            aspect: wgpu::TextureAspect::All,
        },
        wgpu::TexelCopyBufferInfo {
            buffer: &buffer,
            layout: wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(bytes_per_row),
                rows_per_image: Some(height),
            },
        },
        wgpu::Extent3d {
            width,
            height,
            depth_or_array_layers: 1,
        },
    );
    queue.submit([encoder.finish()]);
    let slice = buffer.slice(..);
    let (sender, receiver) = std::sync::mpsc::channel();
    slice.map_async(wgpu::MapMode::Read, move |result| {
        sender.send(result).ok();
    });
    device
        .poll(wgpu::PollType::Wait {
            submission_index: None,
            timeout: None,
        })
        .expect("effect output readback poll");
    receiver
        .recv()
        .expect("effect output readback callback")
        .expect("effect output readback map");
    let mapped = slice.get_mapped_range().expect("mapped output");
    let mut compact = Vec::with_capacity((width * height * 4) as usize);
    for row in 0..height as usize {
        let start = row * bytes_per_row as usize;
        compact.extend_from_slice(&mapped[start..start + (width * 4) as usize]);
    }
    drop(mapped);
    buffer.unmap();
    compact
}

fn pixel(pixels: &[u8], width: u32, x: u32, y: u32) -> [u8; 4] {
    let offset = ((y * width + x) * 4) as usize;
    pixels[offset..offset + 4].try_into().expect("RGBA pixel")
}
