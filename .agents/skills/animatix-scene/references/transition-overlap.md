# Transition overlap

At rest, Scene A and Scene B can both look clean while a cross-dissolve smears two titles, labels, or anchors through each other. Each endpoint contributes partial opacity at the blend's center, so doubled text becomes ghosted and a duplicated mark becomes a false second state. Inspect the midpoint explicitly: `t_mid = scene_b_start + transition_duration / 2` (see `lookup_spec()` for `# SceneA` / `play SceneB [fade, 600ms]` syntax).

## Cross-dissolve checklist

1. **Clear outgoing headlines and clutter:** Fade outgoing Scene A titles, subtitles, and non-persisted panels to `opacity: 0` slightly before the dissolve starts, and delay Scene B's incoming titles until after `t_mid`. Moving Scene B's title to a corner avoids a bounds collision but still leaves half-opacity dual-scene ghosting at `t_mid`.
2. **Shared anchors and crosshairs:** Either `persist` a single named anchor actor across the handoff and animate it smoothly, or keep identical anchors in both scenes at full opacity (`opacity: 1`) at the exact same coordinates through the overlap so opacity never dips.
3. **Midpoint verification:** Inspect `t_mid` directly via MCP `inspect_visual(mode: "frame", time_sec: <t_mid>, max_width: 1920)` (or CLI `animatix storyboard film.amx --mode cuts --scene <SceneA> -o cuts.png` and `animatix render film.amx --at <t_mid>s -o mid.png`), plus an immediately post-dissolve frame (`t_post`) and the final rest frame. A clean resting frame and green audit do not cover the dissolve midpoint itself.
