# Web design guide

Use this guide for showcase scenes and the pages that present them. Review the
actual animation, not just the page or a passing gate. The storyboard should
include the first frame, main cues and resting composition.

## Scene composition

1. **Open on a composed stage.** Show a backdrop, title or subject at time zero;
   animate entrances within it rather than fading up from an empty black frame.
2. **Keep a useful resting frame.** An `autoplay loop` cycle holds the final
   frame. Do not erase the cast in an outro; let the player handle the loop dissolve.
3. **Start motion promptly.** Avoid an unexplained frozen plate before the first
   reactive movement. This is a visual-review rule, not an automated timing test.
4. **Use the stage.** Aim for the subject to occupy at least 60% of a 1280×720
   frame, with margins around 8% or less where appropriate. Do not shrink a diagram
   into an empty field merely to avoid layout decisions.
5. **Make type readable at embed size.** At 1280×720, use act titles of at least
   56 px, captions 22 px, readouts 20 px and kickers 16 px. Reserve 12 px micro-labels
   for deliberate backdrop detail, not explanatory content.
6. **Use editorial asymmetry.** Left-anchored headings and bottom-left captions
   leave room for the diagram. Avoid repeating the same centered title-card stack.
7. **Give the animation a progression.** A useful starting structure is hook
   (0–20%), mechanism (20–75%) and assembled payoff (75–100%). Adapt it to the idea;
   do not add a decorative effect merely to fill the final act.
8. **Choose a palette per work.** Derive the backdrop, surfaces, and accents
   from the scene's colorscheme. Use a backdrop filter where it can reveal useful content
   beneath it.

The [shared layout library](content/templates/layout.amx) supplies the
background, heading, and caption treatment for the technique lessons. Use
`Backdrop` for a static gradient and `FocusWash` when a subject needs local
separation. Keep any movement tied to an authored cue. Reserve shadows for
surfaces with a clear elevation, such as a raised metric card. Keep diagram
marks and small type sharp. Over a busy background, start with a stable
contrast treatment such as a caption plate. The [effects guide](../docs/effects.md)
describes optional fixed grain for backgrounds.

For a flat card moving across the canvas, the [paper module](content/templates/paper.amx)
provides `EdgeShadow`. Place it behind the face, centered on the lower edge,
and start it at zero opacity. Its `depth` sets the extent of the gradient band
from top to bottom. Schedule `lift_edge` alongside the move. The `distance`
sets how far the band emerges, and the `duration` covers both lift and landing.
The action restores the starting position and hides the band when it ends.

```amx
import "../templates/paper.amx"

#0s
  card: Group, at:(120,140) {
    edge: EdgeShadow, at:(0,40), width:140, opacity:0
    board: Rect((140, 80)), color:#e6e1d2
  }
#1s
  card.at = (320,90) [900ms, in_out]
  lift_edge(card.edge, duration:900ms)
```

Frame-time readouts can update text inside `always`; review them in both playback
and an offline storyboard.

## Pages

- Keep a dark ground with restrained radial washes and per-work accent color.
  Let live scenes carry the strongest contrast.
- Use display typography for headings, sans for body and mono for timecodes,
  paths and data. Keep hierarchy stronger than decorative chrome.
- Give major players room. Pair a full-width or asymmetric stage with concise
  explanatory text; avoid wrapping every paragraph in another card.
- Use a readable authored frame as the poster. In the Showcase and Learn,
  clicking the poster starts live playback. Keep it visible until the first
  engine frame is ready. Showcase covers render static posters by default and
  reuse a single shared `<amx-player>` on hover (respecting
  `prefers-reduced-motion`) rather than opening one GPU context per card.
- When live playback fails (neither WebGPU nor WebGL2 is available), keep the
  poster visible with localized error guidance, Retry, and View source actions.
  Keep the AMX source and Playground links available during recovery.
- Provide scrubbing where timing matters. Parameter sliders should expose a small
  number of meaningful build-time variables with authored defaults.

`data-vars` and `setVars()` rebuild through the existing variable mechanism,
with debouncing and playback-position preservation. They do not introduce a
second expression language. See [the player API](README.md#live-figure-editors)
for promise, cancellation and error behavior.

## Content ownership

Current work and lesson metadata lives in `web/app/src/lib/content.ts`; technique
metadata lives in `techniques.ts`; homepage films, micro-scenes, and small
examples live in `home-films.ts`; the Playground scene catalog lives in
`scene-catalog.ts`; and documentation feature specimens are indexed in
`catalog.ts`. Canonical published AMX and media live under `web/content/`. Update
the Astro templates and their content metadata when changing a public
demonstration.

Keep developer probes under `web/dev/`, outside showcase navigation. Shared
modules at `web/content/templates/` supply reusable components for site scenes,
while standalone examples import built-in `std/*` modules rather than copying
site templates.

## Verification

`web/tools/site/site-rest-check.py` selects canonical `web/content/scenes/` directly,
not the retired HTML. It is a manual GPU check, not proof from a static build.
The historical thresholds below are heuristics, not a measure of artistic quality:

- Scenes marked `// house-style: <note>` require a resting coverage ratio of
  at least 0.80 and at least 5% whole-frame ink at time zero.
- Legacy scenes retain the 0.35 resting threshold until they are revised and
  opt in. The stricter threshold is not yet universal.
- Exemptions must be explained in the scene source. Whole-frame coverage cannot
  detect every disappearing label, overlap or clipped actor.

Before accepting a new or rewritten scene:

```sh
animatix check path/to/scene.amx
animatix audit path/to/scene.amx
animatix storyboard path/to/scene.amx
cargo xtask baseline path/to/scene.amx
```

Inspect the storyboard and relevant frames yourself. Then run the applicable
content, site-scene and web gates from `tools/ci/ci.sh gates` in their listed
shells. See [web verification](README.md#verification-and-inspection-tools) and
[contributing](../docs/contributing.md). A build or smoke-test pass does not
establish visual quality or cross-platform rendering parity.
