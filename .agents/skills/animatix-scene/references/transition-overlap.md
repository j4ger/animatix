# Transition overlap

At rest, Scene A and Scene B can both look clean while a cross-dissolve smears two titles, labels or anchors through each other. Each endpoint contributes partial opacity at the blend's center, so doubled text becomes ghosted and a duplicated mark becomes a false second state. Inspect the midpoint explicitly: `t_mid = scene_b_start + transition_duration / 2`.

This applies to a `transition` into a `# SceneB` section as well as a film's chapter handoff. Judge the composite, not either scene in isolation.

## Cross-dissolve checklist

1. **Headlines and outgoing clutter.** Fade outgoing Scene A titles, subtitles and non-persisted panels to `opacity: 0` slightly before the dissolve starts, or hold/fade in Scene B's new titles after the dissolve midpoint (`t_mid`). Pushing Scene B's title into a corner avoids a `transition.overlap` bounds collision but does not fix visual clutter: at `t_mid` it still creates half-opacity dual-scene ghosting and an off-balance resting frame. A duplicate centered headline doubles at the midpoint.
2. **Shared anchors and crosshairs.** Either `persist` a single named anchor actor from Scene A into Scene B and animate it smoothly without fading it out, or keep Scene A's and Scene B's identical anchor at full opacity (`opacity: 1`) at the exact same coordinates through the overlap so opacity never dips mid-dissolve. Never rely on transient coincident markers, recreated labels or crosshairs blending invisibly.
3. **Midpoint verification.** Open the transition tiles from `animatix storyboard film.amx --mode cuts --scene <SceneA> -o storyboard.png`, then render the exact frame:

```sh
animatix render film.amx --at 3.2s -o mid.png
```

With a multi-scene file, use the same global time represented by `t_mid`. Inspect at delivery resolution the exact `t_mid` frame AND an immediately post-dissolve settled frame (`t_post`) plus the final rest frame. Look for `transition.overlap` findings; they name the colliding visible subjects and sampled time. The finding is sampled, so an unreported overlap can still exist between samples. A clean resting frame and a green audit do not cover the dissolve itself.
