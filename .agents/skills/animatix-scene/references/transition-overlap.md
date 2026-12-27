# Scene transitions

Choose the transition primitive that matches the intended visual handoff:

- **Non-overlapping chapter breaks (`dip`, `wipe_left`, `push_left`, `cut`):** `dip` fades outgoing to black and fades incoming up from black with zero overlap; `wipe_left` / `push_left` separate outgoing and incoming spatially. No manual chapter-wide `fade_out` is needed before `play Next [...]`.
- **Cross-dissolve (`fade`):** Blends outgoing and incoming scenes simultaneously. Ideal when carrying a shared anchor across with `persist` or `shared_id`; if unrelated full-screen headlines collide at the blend midpoint, `animatix audit` flags `transition.overlap` with the exact timestamp—resolve by switching to `dip`/`wipe_left`, persisting the shared element, or staggering the colliding title.
- **Verification:** `animatix storyboard <scene.amx> --max-frames <chapters> --cols 2` previews each chapter's resting frame in one image; only inspect a transition midpoint (`--mode cuts` or `--at <t_mid>`) when `audit` flags `transition.overlap` or when verifying a custom `persist` / `shared_id` handoff.
