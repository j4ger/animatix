# Transition overlap

At rest, Scene A and Scene B can both look clean while a cross-dissolve smears two titles, labels or anchors through each other. Each endpoint contributes partial opacity at the blend's center, so doubled text becomes ghosted and a duplicated mark becomes a false second state. Inspect the midpoint explicitly: `t_mid = scene_b_start + transition_duration / 2`.

## Verified multi-scene & transition syntax

Use `# SceneName` chapters with `play NextScene [fade, 600ms]` (or `wipe_left`, `slide_left`, `cut`). Declare `Backdrop` first inside each chapter's `#0s`, fade outgoing titles out before the dissolve starts, and reveal incoming titles after `t_mid` so the midpoint stays crisp:

```amx
import "std/fx"
config { theme: "studio", appearance: dark, canvas: (1280, 720) }

# SceneA
config { duration: 4.5 }
#0s
  bg_a: Backdrop("dot_grid"), opacity: 0.2
  title_a: Text("Chapter 1"), at: (640, 88), font_size: 38, color: theme.color.ink, opacity: 0
#0.2s
  reveal_in(title_a) [0.5s, out]
#3.6s
  // Clear outgoing headline before the 600ms dissolve begins
  title_a.opacity = 0 [0.35s, out]
play SceneB [fade, 600ms]

# SceneB
config { duration: 4.5 }
#0s
  bg_b: Backdrop("dot_grid"), opacity: 0.2
  title_b: Text("Chapter 2"), at: (640, 88), font_size: 38, color: theme.color.ink, opacity: 0
#0.4s
  // Reveal incoming headline after t_mid (300ms) so headlines never ghost
  reveal_in(title_b) [0.5s, out]
```

## Cross-dissolve checklist

1. **Headlines and outgoing clutter.** Fade outgoing Scene A titles, subtitles and non-persisted panels to `opacity: 0` slightly before the dissolve starts, or hold/fade in Scene B's new titles after the dissolve midpoint (`t_mid`). Pushing Scene B's title into a corner avoids a `transition.overlap` bounds collision but does not fix visual clutter: at `t_mid` it still creates half-opacity dual-scene ghosting and an off-balance resting frame. A duplicate centered headline doubles at the midpoint.
2. **Shared anchors and crosshairs.** Either `persist` a single named anchor actor from Scene A into Scene B and animate it smoothly without fading it out, or keep Scene A's and Scene B's identical anchor at full opacity (`opacity: 1`) at the exact same coordinates through the overlap so opacity never dips mid-dissolve. Never rely on transient coincident markers, recreated labels or crosshairs blending invisibly.
3. **Midpoint verification.** Open the transition tiles from `animatix storyboard film.amx --mode cuts --scene <SceneA> -o storyboard.png`, or inspect `t_mid` directly via MCP `inspect_visual(mode: "frame", time_sec: <t_mid>, max_width: 1920)` (CLI: `animatix render film.amx --at <t_mid>s -o mid.png`). Inspect the exact `t_mid` frame, an immediately post-dissolve settled frame (`t_post`), and the final rest frame. Look for `transition.overlap` findings; a clean resting frame and a green audit do not cover the dissolve itself.
