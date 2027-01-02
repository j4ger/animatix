# Scene contracts and verification

Public scenes share the presentation library at `templates/layout.amx`.
Scenes place their own actors and own their timings. When a source imports the
library, the website fetches that module for playback and includes the module
in the downloaded AMX. Native `animatix init` projects import built-in `std/*`
modules (such as `std/layout`) without copying `layout.amx`, and users can run
`animatix eject std/<module>` for a local copy.

Page titles and long explanations belong in the DOM. The canvas carries the
labels and captions that let the viewer follow the animation. Showcase works
use 1280×720 stages and semantic colorscheme values.

| Reusable layout | First uses |
|---|---|
| `Backdrop`, `ChapterHeader`, and `SceneCaption` | Focus, anchoring, reveal, and stagger compose the same quiet backdrop, heading, and takeaway treatment. |
| `SequenceTile` and `Counter` | Quickstart insertion and sorting lessons share tile geometry and native metric counters. |
| `SignalLane` | Quiet carriage and multi-channel signal lessons stack aligned plots on a shared scale. |
| `Panel` and `CaptionPlate` | The maintenance notice and native starters use layout-backed panels; anchoring and reveal lessons attach plates to labels. |
| `Row`, `Grid`, `tabulate`, and `stagger_each` | The stagger technique and metric starter generate their cast from one collection. Containers own the spacing, and the same generated actor references drive the entrance. |
| `Backdrop` and `FocusWash` | The sorting scenes use stationary backdrops. Native starters use the static backdrop and the metric brief adds a wash behind the cards. |

Six introductory syntax lessons use the style and colorscheme directly so
their source continues to show the construct being taught. The single-purpose
rhythm and learn sketches keep their authored geometry, controls, and
typography.

## Homepage films and sketches

The homepage hero opens on `watch-escapement` (20 s) with a 4-film switcher
(`watch-escapement`, `pin-tumbler-lock`, `phased-array`, and `bezier-casteljau`), rendered
live via `<amx-player>` behind a static poster until the first engine frame is
ready. Visitors who prefer reduced motion start paused on the poster with a play
button. Each film's detail page offers live `<amx-player>` playback and the AMX project.

Alongside the showcase films, the homepage includes an interactive Code Lab with
live micro-scenes exposing adjustable sliders and small sketches
sharing one editor, opened by selecting a cover.
After a successful edit, use **Replay edit** beside the source to watch from the start.
Try moving the ripple origin to a corner or extending the route draw to eight seconds.
Both timelines include the complete motion. The counter keeps its fps suffix attached
when a new target adds a digit.
In `sunlight-travel.amx`, change Earth’s orbit from 1.000 to 0.500 AU.
The ray ends at half the distance, and Earth and its readout turn gold before Venus.
The one-way light time drops from 8.3 to 4.2 minutes. The sketch uses approximate orbital semimajor axes
and 499 light-seconds per AU. [JPL planetary elements](https://ssd.jpl.nasa.gov/planets/approx_pos.html)

| Film | Runtime | Params | Visual focus |
|---|---:|---|---|
| Watch escapement (`watch-escapement.amx`) | 20 s | `freq` | Opens the homepage hero on a 1280 × 720 stage, showing the Swiss lever escapement impulse, locking, and balance-wheel oscillation. |
| Pin tumbler lock (`pin-tumbler-lock.amx`) | 20 s | `unlock_angle` | Inserts the key to align driver and key pins along the shear line before rotating the plug. |
| Phased array (`phased-array.amx`) | 20 s | none | Steers a constructive wavefront beam across an array of emitters by sweeping per-element phase offsets. |
| Casteljau Bézier (`bezier-casteljau.amx`) | 20 s | none | Evaluates a cubic Bézier curve recursively via linear interpolation hulls and tangent construction. |
| Double pendulum chaos (`double-pendulum-chaos.amx`) | 20 s | none | Launches near-identical double pendulums on a 1280 × 720 stage so their trajectories track together initially and then diverge chaotically. |
| Rolling shutter (`rolling-shutter.amx`) | 18 s | `readout_ms`, `rpm` | Scans a rotating propeller row by row to show how sensor readout duration warps apparent blade geometry. |
| OLED subpixels (`oled-subpixels.amx`) | 18 s | `red_pct`, `green_pct`, `blue_pct` | Zooms into RGB subpixel emitters and mixes per-channel intensities into perceived pixel color. |
| Self-attention (`self-attention.amx`) | 24 s | `temperature` | Computes query-key dot products, temperature-scaled softmax weights, and weighted value aggregation across tokens. |

The public AMX files live in `scenes/` (sourced from `examples/showcase/` and `examples/learn/`).
All eight flagship films render live in `<amx-player>` with static native-rendered posters under `web/content/posters/`.

## Works and learn studies

| Source | Duration | Build-time controls | Visual argument |
|---|---:|---|---|
| `scenes/ripple-and-cascade.amx` | 20 s | `start_pattern=0` or `1` | Compare two ways to stagger a pulse through the same 8 × 6 grid. |
| `scenes/words-keep-time.amx` | 7.45 s | none | Turn a maintenance announcement into a notice with distinct fields for impact, timing and what still works. |
| `examples/learn/quiet-carriage.amx` | 16 s | `speaker_level` | Active noise cancellation: follow the marked ear cup into the closer view and compare phase-inverted wave cancellation. |

### Ripple and Cascade

The seed holds until 1.7 s. Array reveal starts at 2 s, with a 25 ms per-index offset. The first pulse starts at 5.5 s plus distance delay. At 10 s only the delay metric changes; pulses at 11 and 16 s demonstrate it. The final state holds at 19–20 s.

`start_pattern = 0` starts with a ripple from the center. `start_pattern = 1`
starts with a diagonal cascade. Both orders switch at 10 s, and the caption names
the active pattern. The selector edits that binding in the AMX draft. The grid
and the build-time loop that installs its `always` bindings share an interval
with exclusive end `columns * rows`.

### Maintenance notice

The original announcement is visible from the first frame, then reorganizes into distinct fields for impact, timing, and available features. `Panel` owns the surface and the layout of each column, and the generated fields reuse the strings in the original announcement.

## Introductory lessons

| Source | Duration | Single purpose |
|---|---:|---|
| `scenes/first-move.amx` | 3 s | Declare a dot; animate `at` with a `#` marker |
| `scenes/compose.amx` | 4 s | Group transformation and Row alignment |
| `scenes/repeat.amx` | 5 s | Generated array in a Grid |
| `scenes/values.amx` | 6 s | Stateless `always` from absolute time |
| `scenes/timing.amx` | 6 s | Explicit absolute timeline markers |
| `scenes/finish.amx` | 5 s | Complete silent scene with a held poster frame |

Lessons are intentionally minimal, not duplicated work scenes. Lesson 06 can demonstrate `animatix render finish.amx --at 5s -o poster.png`. Video requires a CLI built with the `video` feature.

## Live playback and poster fallback

The films, works, lessons, and techniques render live from their published AMX
sources in `<amx-player>` (trying WebGPU first and falling back to WebGL2).
Detail pages display a static poster until the first engine frame is ready and
play on demand. When live graphics playback fails (neither WebGPU nor WebGL2 is
available), the player keeps the poster visible with localized guidance and
**Retry** / **View source** recovery actions.

Static `.webp` and `.png` poster stills live in `web/content/posters/`.
`preview-manifest.json` tracks source and poster still integrity (durations,
poster timestamps, artifact hashes, and shared layout dependencies) across
`works`, `stills`, and `films`, with no MP4 video recordings.

## Technique studies

- `technique-reveal/focus/stagger/labels.amx` (plus `technique-sketch`, `technique-text-path`, `technique-data-coords`, and `technique-mask`): short, single-intent sources linked from Learn. Unlike showcase films, techniques do not need a separate story arc.

## Voiceover remains separate

The repository has a narration example, word-level JSON, an Edge-TTS helper, and `Audio`/speech-anchor/`Captions` support. A voiced edition needs an approved script/voice and provenance, actual audio plus word timings, speech-anchor choreography, listening/sync review, and browser audio scheduling/autoplay/seek acceptance. A synthesized metronome is not a substitute for narration.
