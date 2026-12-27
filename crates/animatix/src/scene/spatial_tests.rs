use super::*;

#[test]
fn point_lights_uniform_is_256_bytes_and_packs_active_lights_and_fog() {
    assert_eq!(std::mem::size_of::<SpatialPointLightsUniform>(), 256);
    assert_eq!(std::mem::size_of::<LightingProfile>(), 64);

    let inactive = SpatialPointLight::default();
    let active = SpatialPointLight {
        position: [1.0, 2.0, 3.0],
        radius: 10.0,
        color: [1.0, 0.5, 0.0],
        intensity: 2.5,
        direction: [0.0, -3.0, -4.0],
        cos_outer: 0.7,
        cos_inner: 0.9,
    };
    let fog = SpatialFog {
        color: [0.2, 0.4, 0.8, 1.0],
        density: 0.05,
        near: 100.0,
        far: 500.0,
    };
    let packed = SpatialPointLightsUniform::from_lights_and_fog(
        [active, inactive, inactive, inactive],
        fog,
        [10.0, 0.5, 0.05, 0.001],
        1000.0,
    );
    assert_eq!(packed.pos_radius[0], [1.0, 2.0, 3.0, 0.01]);
    assert!((packed.color_power[0][0] - 1.0).abs() < 1e-6);
    assert!(packed.color_power[0][1] < 0.5 && packed.color_power[0][1] > 0.0);
    assert_eq!(packed.color_power[0][2], 0.0);
    assert_eq!(packed.color_power[0][3], 2.5);
    assert!((packed.spot_dir_outer[0][1] + 0.6).abs() < 1e-5);
    assert!((packed.spot_dir_outer[0][2] + 0.8).abs() < 1e-5);
    assert_eq!(packed.spot_dir_outer[0][3], 0.7);
    assert_eq!(packed.spot_inner[0], 0.9);
    assert_eq!(packed.pos_radius[1], [0.0; 4]);
    assert_eq!(packed.color_power[1], [0.0; 4]);
    assert_eq!(packed.spot_dir_outer[1][3], -2.0);
    assert_eq!(packed.fog_range_mode, [100.0, 500.0, 1.0, 1000.0]);
    assert_eq!(packed.fog_depth_decode, [10.0, 0.5, 0.05, 0.001]);
}

#[test]
fn glass_edge_alpha_boosts_only_translucent_smooth_dielectrics() {
    let glass = SpatialMaterial {
        metallic: 0.0,
        roughness: 0.1,
        ..Default::default()
    };
    let center_a = glass.glass_edge_alpha(0.3, [0.0, 0.0, 1.0], [0.0, 0.0, 1.0], false);
    let edge_a = glass.glass_edge_alpha(0.3, [1.0, 0.0, 0.0], [0.0, 0.0, 1.0], false);
    assert!(edge_a > center_a + 0.35);
    assert_eq!(glass.glass_edge_alpha(1.0, [1.0, 0.0, 0.0], [0.0, 0.0, 1.0], false), 1.0);

    let rough = SpatialMaterial {
        roughness: 0.8,
        ..glass
    };
    assert_eq!(rough.glass_edge_alpha(0.3, [1.0, 0.0, 0.0], [0.0, 0.0, 1.0], false), 0.3);

    let metal = SpatialMaterial {
        metallic: 0.5,
        ..glass
    };
    assert_eq!(metal.glass_edge_alpha(0.3, [1.0, 0.0, 0.0], [0.0, 0.0, 1.0], false), 0.3);
}

#[test]
fn point_lights_attenuate_smoothly_and_zero_out_when_disabled() {
    let mat = SpatialMaterial {
        metallic: 0.0,
        roughness: 0.4,
        ..Default::default()
    };
    let profile = SpatialLightingPreset::StudioPbr.profile();
    let zero = SpatialPointLightsUniform::default();
    assert_eq!(
        mat.eval_point_lights_linear(
            [0.5; 3],
            [0.0; 3],
            [0.0, 0.0, 1.0],
            [0.0, 0.0, 1.0],
            false,
            profile,
            zero,
        ),
        [0.0; 3]
    );

    let light = SpatialPointLight {
        position: [0.0, 0.0, 2.0],
        radius: 5.0,
        color: [1.0, 0.6, 0.2],
        intensity: 2.0,
        ..Default::default()
    };
    let packed = SpatialPointLightsUniform::from_lights([
        light,
        SpatialPointLight::default(),
        SpatialPointLight::default(),
        SpatialPointLight::default(),
    ]);
    let near = mat.eval_point_lights_linear(
        [0.5; 3],
        [0.0, 0.0, 0.0],
        [0.0, 0.0, 1.0],
        [0.0, 0.0, 1.0],
        false,
        profile,
        packed,
    );
    let far = mat.eval_point_lights_linear(
        [0.5; 3],
        [0.0, 0.0, -4.0],
        [0.0, 0.0, 1.0],
        [0.0, 0.0, 1.0],
        false,
        profile,
        packed,
    );
    assert!(near[0] > near[1] && near[1] > near[2] && near[2] > 0.0);
    assert_eq!(far, [0.0; 3]);
}

#[test]
fn spotlight_cone_attenuates_inside_penumbra_and_outside_outer() {
    let mat = SpatialMaterial {
        metallic: 0.0,
        roughness: 0.5,
        ..Default::default()
    };
    let profile = SpatialLightingPreset::StudioPbr.profile();
    let outer = 45.0_f32.to_radians().cos();
    let inner = 20.0_f32.to_radians().cos();
    let spot = SpatialPointLight {
        position: [0.0, 0.0, 4.0],
        radius: 20.0,
        color: [1.0, 1.0, 1.0],
        intensity: 2.0,
        direction: [0.0, 0.0, -1.0],
        cos_outer: outer,
        cos_inner: inner,
    };
    let packed = SpatialPointLightsUniform::from_lights([
        spot,
        SpatialPointLight::default(),
        SpatialPointLight::default(),
        SpatialPointLight::default(),
    ]);
    let center = mat.eval_point_lights_linear(
        [0.5; 3],
        [0.0, 0.0, 0.0],
        [0.0, 0.0, 1.0],
        [0.0, 0.0, 1.0],
        false,
        profile,
        packed,
    );
    // ~32 degrees off-axis (inside penumbra between 20 and 45 deg)
    let penumbra = mat.eval_point_lights_linear(
        [0.5; 3],
        [2.5, 0.0, 0.0],
        [0.0, 0.0, 1.0],
        [0.0, 0.0, 1.0],
        false,
        profile,
        packed,
    );
    // > 60 degrees off-axis (outside 45 deg outer cone)
    let outside = mat.eval_point_lights_linear(
        [0.5; 3],
        [8.0, 0.0, 0.0],
        [0.0, 0.0, 1.0],
        [0.0, 0.0, 1.0],
        false,
        profile,
        packed,
    );
    assert!(center[0] > penumbra[0] && penumbra[0] > 0.0);
    assert_eq!(outside, [0.0; 3]);
}

#[test]
fn glass_edge_alpha_cut_backface_uses_flipped_shade_normal_parity() {
    let glass = SpatialMaterial {
        metallic: 0.0,
        roughness: 0.08,
        ..Default::default()
    };
    let view_dir = [0.0, 0.0, 1.0];
    let raw_backface_normal = [0.0, 0.0, -1.0];
    let flipped_shade_normal = [0.0, 0.0, 1.0];

    let front_center = glass.glass_edge_alpha(0.3, [0.0, 0.0, 1.0], view_dir, false);
    let cut_backface_with_shade_normal =
        glass.glass_edge_alpha(0.3, flipped_shade_normal, view_dir, false);
    let unflipped_buggy = glass.glass_edge_alpha(0.3, raw_backface_normal, view_dir, false);

    assert!((cut_backface_with_shade_normal - front_center).abs() < 1e-6);
    let grazing_edge = glass.glass_edge_alpha(0.3, [1.0, 0.0, 0.0], view_dir, false);
    assert!((unflipped_buggy - grazing_edge).abs() < 1e-6);
    assert!(unflipped_buggy > front_center + 0.4);
}

#[test]
fn spatial_shape_enum_stays_compact() {
    assert!(
        std::mem::size_of::<SpatialShape>() <= 32,
        "SpatialShape grew to {} bytes; heavy variants must stay boxed",
        std::mem::size_of::<SpatialShape>()
    );
}
