# Transition overlap

At rest, Scene A and Scene B can both look clean while a cross-dissolve smears two titles, labels or anchors through each other. Each endpoint contributes partial opacity at the blend's center, so doubled text becomes ghosted and a duplicated mark becomes a false second state. Inspect the midpoint explicitly: `t_mid = scene_b_start + transition_duration / 2`.

This applies to a `transition` into a `# SceneB` section as well as a film's chapter handoff. Judge the composite, not either scene in isolation.

## Cross-dissolve checklist

1. **Headlines and subtitles.** Fade outgoing titles before the transition starts, or keep Scene A and Scene B titles in disjoint vertical or horizontal zones. A duplicate headline centered in both scenes will double at the midpoint.
2. **Shared anchors and crosshairs.** `persist` one visual anchor without recreating its label or crosshair in Scene B, or fade Scene A's non-persisted mark out cleanly. A persisted object can be driven from the new scene; a second copy cannot be assumed to land exactly on the first. Never rely on two coincident markers blending invisibly.
3. **Midpoint verification.** Open the transition tiles from `animatix storyboard film.amx --transition-from <SceneA> -o storyboard.png`, then render the exact frame:

```sh
animatix render film.amx --time 3.2 -o mid.png
```

With a multi-scene file, use the same global time represented by `t_mid`. Check the outgoing, midpoint and incoming tiles and the rendered midpoint at delivery size. Look for `transition.overlap` findings; they name the colliding visible subjects and sampled time. The finding is sampled, so an unreported overlap can still exist between samples. A clean resting frame and a green audit do not cover the dissolve itself.
