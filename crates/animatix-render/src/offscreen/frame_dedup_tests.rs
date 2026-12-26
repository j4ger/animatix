    use super::*;

    #[test]
    fn dedup_cache_distinguishes_opaque_and_transparent_frames() {
        let dims = SceneDimensions {
            width: 320,
            height: 240,
        };
        let mapping = CanvasMapping::new(dims, dims);
        let scene = Scene::default();

        let fp_opaque =
            FrameFingerprint::compute_with_transparency(mapping, &scene, false).expect("fp opaque");
        let fp_transparent =
            FrameFingerprint::compute_with_transparency(mapping, &scene, true).expect("fp trans");
        assert_ne!(fp_opaque, fp_transparent);

        let mut cache = FrameDedupCache::new(true);
        let d0 = cache.check(mapping, &scene, false);
        let id0 = d0.pending_render_id().expect("first opaque frame misses");
        cache.commit_submitted(d0, mapping, &scene, false);

        let d1 = cache.check(mapping, &scene, false);
        assert_eq!(d1.hit_render_id(), Some(id0));

        let d2 = cache.check(mapping, &scene, true);
        assert!(
            d2.pending_render_id().is_some(),
            "toggling transparent=true must miss dedup cache"
        );
    }
