//! Zero-allocation per-frame GPU work ledger and calibrated hardware cost model.

/// Per-frame GPU work counters recorded by [`super::FrameGpu`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct FrameGpuCounters {
    /// Number of `wgpu::Queue::submit` calls issued for the frame.
    pub queue_submits: u32,
    /// Number of Vello GPU raster passes executed.
    pub vello_passes: u32,
    /// Total target pixels rasterized across all Vello passes.
    pub vello_pixels: u64,
    /// Number of portable fragment effect passes (including alpha conversions).
    pub effect_passes: u32,
    /// Total target pixels shaded across all effect passes.
    pub effect_pixels: u64,
    /// Number of 3D spatial depth-tested passes executed.
    pub spatial_passes: u32,
    /// Total active target pixels shaded across all spatial passes.
    pub spatial_pixels: u64,
    /// Resident 3D face artwork texture cache hits.
    pub face_cache_hits: u32,
    /// Resident 3D face artwork texture cache misses (requiring Vello face raster).
    pub face_cache_misses: u32,
    /// Whether the top-level retained static prefix texture was reused.
    pub retained_prefix_hit: bool,
    /// Whether the top-level retained static suffix texture was reused.
    pub retained_suffix_hit: bool,
    /// Total CPU-to-GPU upload bytes (uniform writes, image uploads).
    pub upload_bytes: u64,
    /// Number of GPU textures, buffers, bind groups, or pipelines allocated during the frame.
    pub transient_gpu_objects: u32,
}

impl FrameGpuCounters {
    /// Total Vello rasterized pixels expressed in megapixels.
    #[inline]
    pub fn vello_mpx(&self) -> f64 {
        self.vello_pixels as f64 / 1_000_000.0
    }

    /// Total fragment effect shaded pixels expressed in megapixels.
    #[inline]
    pub fn effect_mpx(&self) -> f64 {
        self.effect_pixels as f64 / 1_000_000.0
    }

    /// Total 3D spatial shaded pixels expressed in megapixels.
    #[inline]
    pub fn spatial_mpx(&self) -> f64 {
        self.spatial_pixels as f64 / 1_000_000.0
    }

    /// Accumulate another counter ledger into `self`.
    #[inline]
    pub(crate) fn merge(&mut self, other: Self) {
        self.queue_submits += other.queue_submits;
        self.vello_passes += other.vello_passes;
        self.vello_pixels += other.vello_pixels;
        self.effect_passes += other.effect_passes;
        self.effect_pixels += other.effect_pixels;
        self.spatial_passes += other.spatial_passes;
        self.spatial_pixels += other.spatial_pixels;
        self.face_cache_hits += other.face_cache_hits;
        self.face_cache_misses += other.face_cache_misses;
        self.retained_prefix_hit |= other.retained_prefix_hit;
        self.retained_suffix_hit |= other.retained_suffix_hit;
        self.upload_bytes += other.upload_bytes;
        self.transient_gpu_objects += other.transient_gpu_objects;
    }
}

/// Target GPU class for analytical frame-time estimation from [`FrameGpuCounters`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HardwareProfile {
    /// Modern desktop discrete GPU (high bandwidth, low submit overhead).
    DesktopDgpu,
    /// Integrated laptop GPU (shared LPDDR memory bandwidth, moderate submit overhead).
    LaptopIgpu,
    /// Mobile GPU or WebGL2 browser backend (higher driver/submit and fill-rate cost).
    MobileWebGl2,
}

#[derive(Clone, Copy)]
struct ProfileWeights {
    submit_ms: f64,
    vello_pass_ms: f64,
    vello_mpx_ms: f64,
    effect_pass_ms: f64,
    effect_mpx_ms: f64,
    spatial_pass_ms: f64,
    spatial_mpx_ms: f64,
    upload_mib_ms: f64,
    transient_obj_ms: f64,
}

impl HardwareProfile {
    const fn weights(self) -> ProfileWeights {
        match self {
            Self::DesktopDgpu => ProfileWeights {
                submit_ms: 0.04,
                vello_pass_ms: 0.08,
                vello_mpx_ms: 0.35,
                effect_pass_ms: 0.03,
                effect_mpx_ms: 0.18,
                spatial_pass_ms: 0.05,
                spatial_mpx_ms: 0.25,
                upload_mib_ms: 0.08,
                transient_obj_ms: 0.06,
            },
            Self::LaptopIgpu => ProfileWeights {
                submit_ms: 0.12,
                vello_pass_ms: 0.25,
                vello_mpx_ms: 1.40,
                effect_pass_ms: 0.10,
                effect_mpx_ms: 0.85,
                spatial_pass_ms: 0.18,
                spatial_mpx_ms: 1.10,
                upload_mib_ms: 0.25,
                transient_obj_ms: 0.20,
            },
            Self::MobileWebGl2 => ProfileWeights {
                submit_ms: 0.45,
                vello_pass_ms: 0.70,
                vello_mpx_ms: 4.50,
                effect_pass_ms: 0.35,
                effect_mpx_ms: 3.20,
                spatial_pass_ms: 0.55,
                spatial_mpx_ms: 3.80,
                upload_mib_ms: 0.90,
                transient_obj_ms: 0.75,
            },
        }
    }

    /// Estimate GPU execution time in milliseconds for the recorded frame counters.
    pub fn estimated_gpu_ms(&self, counters: &FrameGpuCounters) -> f64 {
        let w = self.weights();
        let upload_mib = counters.upload_bytes as f64 / (1024.0 * 1024.0);
        f64::from(counters.queue_submits) * w.submit_ms
            + f64::from(counters.vello_passes) * w.vello_pass_ms
            + counters.vello_mpx() * w.vello_mpx_ms
            + f64::from(counters.effect_passes) * w.effect_pass_ms
            + counters.effect_mpx() * w.effect_mpx_ms
            + f64::from(counters.spatial_passes) * w.spatial_pass_ms
            + counters.spatial_mpx() * w.spatial_mpx_ms
            + upload_mib * w.upload_mib_ms
            + f64::from(counters.transient_gpu_objects) * w.transient_obj_ms
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_counters(scale: u32) -> FrameGpuCounters {
        let s64 = u64::from(scale);
        FrameGpuCounters {
            queue_submits: 2 * scale,
            vello_passes: 3 * scale,
            vello_pixels: 2_073_600 * s64,
            effect_passes: 4 * scale,
            effect_pixels: 512 * 512 * 4 * s64,
            spatial_passes: scale,
            spatial_pixels: 640 * 360 * s64,
            face_cache_hits: 4 * scale,
            face_cache_misses: 0,
            retained_prefix_hit: true,
            retained_suffix_hit: false,
            upload_bytes: 65_536 * s64,
            transient_gpu_objects: scale,
        }
    }

    #[test]
    fn hardware_profile_is_strictly_monotonic() {
        let c = sample_counters(1);
        let dgpu = HardwareProfile::DesktopDgpu.estimated_gpu_ms(&c);
        let igpu = HardwareProfile::LaptopIgpu.estimated_gpu_ms(&c);
        let mobile = HardwareProfile::MobileWebGl2.estimated_gpu_ms(&c);
        assert!(dgpu > 0.0);
        assert!(dgpu < igpu, "expected DesktopDgpu ({dgpu}) < LaptopIgpu ({igpu})");
        assert!(igpu < mobile, "expected LaptopIgpu ({igpu}) < MobileWebGl2 ({mobile})");
    }

    #[test]
    fn hardware_profile_scales_proportionally() {
        let c1 = sample_counters(1);
        let c3 = sample_counters(3);
        for profile in [
            HardwareProfile::DesktopDgpu,
            HardwareProfile::LaptopIgpu,
            HardwareProfile::MobileWebGl2,
        ] {
            let zero = profile.estimated_gpu_ms(&FrameGpuCounters::default());
            assert_eq!(zero, 0.0);
            let t1 = profile.estimated_gpu_ms(&c1);
            let t3 = profile.estimated_gpu_ms(&c3);
            assert!(
                (t3 - 3.0 * t1).abs() < 1e-9,
                "profile {profile:?} did not scale linearly: 3 * {t1} != {t3}"
            );
        }
    }

    #[test]
    fn vello_mpx_matches_megapixels() {
        let c = FrameGpuCounters {
            vello_pixels: 2_073_600,
            ..Default::default()
        };
        assert!((c.vello_mpx() - 2.0736).abs() < 1e-12);
    }
}
