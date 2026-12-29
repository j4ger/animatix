# Motion and Aesthetics Direction

Make every scene look like a crafted motion-graphics explainer, not a flat static slide. Keep syntax and actor signatures in `lookup_spec()` / `assets/templates/`; this guide covers visual craft and choreography principles only.

## 1. Depth, Surfaces & Color Restraint
- **Avoid flat voids:** Give the canvas subtle atmospheric depth (`import "std/fx"` — subtle grid/grain `Backdrop` and soft `Atmosphere` appropriate to the theme) declared first at the very top of the scene (before any pre-`#0s` delayed actors, or first in `#0s` when no pre-`#0s` actors exist) so delayed and foreground layers always paint on top.
- **Surface ladder:** Separate canvas (`bg`), cards (`surface`), focal elevations (`surface_raised`), and quiet inactive hairlines (`line_subtle`, reserving `line` or semantic accents for active state). Use translucent accent fills (`with_alpha(..., 0.14)`) for status pills and badges.
- **Color restraint:** Use 1 neutral hierarchy + at most 2–3 distinct semantic hues (`accent`, `accent_2`, `ok`, `warn`, `danger`). Never pair `accent` and `info` as competing categories in `studio` (both are cyan).

## 2. Typography & Composition
- **Three clear levels:** Tracked uppercase eyebrow (`accent` or `ink_muted`) → crisp primary title (`ink`) → concise annotations/footer (`ink_secondary`).
- **Generous breathing room:** Maintain `>= 6%` outer canvas margins, `>= 24px` inner card padding, and clear separation between header, focal stage, and footer takeaway.
- **Scannable copy:** Card headings <= 3 words, subtitles <= 6 words, footer takeaway in one crisp sentence.

## 3. Semantic Motion Choreography
Match each entrance and emphasis motion to what the element *does* instead of spamming plain `fade_in` everywhere:
- **Headlines & titles:** Crisp reveal (`reveal_in` with `out` easing).
- **Connectors, rules & curves:** Trace along the path (`draw_in` with `out` easing).
- **Charts & framed panels:** Directional `wipe_in` or subtle `opacity` + `scale` (`0.94 -> 1.0`, `spring_snappy`) settle.
- **Staggered causal rhythm:** Chain sibling elements with `#+0.12s`–`#+0.25s` staggers so the viewer tracks one step at a time; avoid dumping 5+ elements at once or leaving dead 2-second pauses.
- **Progressive spotlighting:** When walking through stages or terms, elevate the active element (`scale = 1.04`, accent highlight/border) while gently dimming inactive siblings (`opacity = 0.55`), then restore balanced full opacity on the final resting beat.
- **3D stages:** Use `lighting: studio_pbr` or `cyber_rim` with `shadows: true` for grounded models, smooth `[..., in_out]` camera sweeps, and keep the entire 3D silhouette outside 2D title and HUD zones across the full orbit.

## 4. Aesthetic Self-Critique
Before delivery, inspect both the multi-beat `storyboard` and full-res resting `frame`:
1. Does the storyboard show clear causal progression across beats?
2. Is there a strong focal point, generous negative space, and zero text/3D-over-2D clipping?
3. Are inactive borders quiet and active highlights unmistakable?
4. Does the final resting frame stand on its own as a polished blog/keynote hero graphic?
