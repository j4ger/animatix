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
| `SequenceTile` and `Counter` | Quickstart insertion and stable sort share tile geometry. Stable sort and the shear showcase use the native counter with the metric role. |
| `SignalLane` | The wave-addition showcase stacks both inputs and their sum on the same scale. The carriage film draws its pressure plots in its own film template. |
| `Panel` and `CaptionPlate` | The maintenance notice and native starters use layout-backed panels. The shear diagram frames its live readout, and the anchoring and reveal lessons attach plates to labels. |
| `Row`, `Grid`, `tabulate`, and `stagger_each` | The stagger technique and metric starter generate their cast from one collection. Containers own the spacing, and the same generated actor references drive the entrance. |
| `Backdrop` and `FocusWash` | The sorting scenes use stationary backdrops. The shear example lets one wash follow the authored shear value. Native starters use the static backdrop and the metric brief adds a wash behind the cards. |

Six introductory syntax lessons use the style and colorscheme directly so
their source continues to show the construct being taught. The two
single-purpose rhythm sketches keep their authored geometry, controls, and
typography.

## Homepage films and sketches

The homepage hero opens on `camera-lens` (24 s) with a 4-film switcher
(`camera-lens`, `double-pendulum`, `three-shadows`, and `wagon-wheel`), rendered
live via `<amx-player>` behind a static poster until the first engine frame is
ready. Visitors who prefer reduced motion start paused on the poster with a play
button. For localized films (`wagon-wheel` and `rain-umbrella`), both the live
scene's Fluent catalog and its poster follow the page language. Each film's
detail page offers live `<amx-player>` playback and the AMX project.

Alongside the nine films, the homepage includes an interactive Code Lab with
four 5-second micro-scenes (`micro-physics`, `micro-section`, `micro-optics`,
and `micro-formula`, each exposing two live sliders) and six small sketches
sharing one editor, opened by selecting a cover.
After a successful edit, use **Replay edit** beside the source to watch from the start.
Try moving the ripple origin to a corner or extending the route draw to eight seconds.
Both timelines include the complete motion. The counter keeps its fps suffix attached
when a new target adds a digit.
In `sunlight-travel.amx`, change Earth’s orbit from 1.000 to 0.500 AU.
The ray ends at half the distance, and Earth and its readout turn gold before Venus.
The one-way light time drops from 8.3 to 4.2 minutes. The sketch uses approximate orbital semimajor axes
and 499 light-seconds per AU. [JPL planetary elements](https://ssd.jpl.nasa.gov/planets/approx_pos.html)

| Film | Runtime | Visual acceptance |
|---|---:|---|
| Camera lens (`camera-lens.amx`) | 24 s | Opens the homepage hero on a 1280 × 720 stage, tracing rays through a focusing lens element and shifting focal distance cleanly across cues. |
| Double pendulum (`double-pendulum.amx`) | 12 s | Launches two near-identical double pendulums on a 1280 × 720 stage so their trajectories track together initially and then diverge chaotically. |
| Two-source wave field (`sci-color-field.amx`) | 16 s | Renders a 1280 × 720 two-source wave interference field with scientific colormap shading and clear constructive/destructive bands. |
| Wagon wheel (`wagon-wheel.amx`) | 25 s | Localized (`en`/`zh-Hans`). In the opening, the title holds still as the front wheel advances against the distant hills. The orange valve grows briefly before the camera moves in. At 5.4 s the axle settles at (235, 270) on the 800 × 450 canvas. Compare the last riding frame with the first shutter frame at 7 s: the axle and tire size match, while the valve continues rotating. The final two exposures stay on the mat while arrows trace the actual spoke and the nearest apparent match. Both language catalogs share the same camera cues. |
| Rain and umbrella (`rain-umbrella.amx`) | 20 s | Localized (`en`/`zh-Hans`). On a 1280 × 720 stage, composes vertical rainfall with horizontal running velocity to show why tilting the umbrella forward aligns with the apparent rain vector. |
| Three views (`three-shadows.amx`) | 16.5 s | The solid eases forward as the proof cards file into the header. Each orthographic turn settles before its card brightens and its silhouette appears. The closing caption waits for the return to the oblique view. |
| Torn ticket (`torn-ticket.amx`) | 17 s | Between scans the camera pushes in on the small tear while the reader stays fixed, then returns to its original framing. Six lost modules depart 60 ms apart and land in their codeword slots. The checks light before the repair verdict. Decode frames at 0, 3.3 and 13.5 s: the first two yield `ADMIT ONE` and the last yields no result. Set `second_tear` to `small_tear` to repeat the successful scan. Other positions display “Untested tear.” |
| Quiet carriage (`quiet-carriage.amx`) | 16 s | Follow the marked ear cup into the closer view. The camera settles at the wide-shot microphone position before the leader draws to the output trace. The wave comparison holds still, with reflections confined to the opening and ending. At `speaker_level = 0.5` the output retains half the original amplitude. |
| Piston stroke (`piston-stroke.amx`) | 16 s | The camera turns toward the cut face and moves closer as the housing opens. Hold that view for the first exposed stroke, then return to the original side-by-side framing before the travel gauge appears. At `stroke_mm = 21`, the slider travels 21 mm and the caption and gauge report the same distance. |

The public AMX files live in `scenes/`. Three films (`torn-ticket`,
`quiet-carriage`, and `piston-stroke`) import their illustrations from
`templates/films/`; `wagon-wheel` and `rain-umbrella` ship `en` and `zh-Hans`
Fluent catalogs under `scenes/locales/`. All nine films render live in
`<amx-player>` with static native-rendered posters under `web/content/posters/`.

## Works

| Source | Duration | Build-time controls | Visual argument |
|---|---:|---|---|
| `scenes/move-the-basis.amx` | 24 s | none | A horizontal shear changes shape and direction while preserving area against a fixed reference. |
| `scenes/make-room.amx` | 24 s | none | Stable insertion sort preserves the order of equal keys while shifting a sorted prefix. |
| `scenes/ripple-and-cascade.amx` | 20 s | `start_pattern=0` or `1` | Compare two ways to stagger a pulse through the same 8 × 6 grid. |
| `scenes/when-waves-meet.amx` | 28 s | `phase_degrees=0`, `90`, `180` | Reveal A and B, add their heights at one x position, reveal the full sum, then change the phase. |
| `scenes/words-keep-time.amx` | 20 s | none | Turn a maintenance announcement into a notice with distinct fields for impact, timing and what still works. |

### Ripple and Cascade

The seed holds until 1.7 s. Array reveal starts at 2 s, with a 25 ms per-index offset. The first pulse starts at 5.5 s plus distance delay. At 10 s only the delay metric changes; pulses at 11 and 16 s demonstrate it. The final state holds at 19–20 s.

`start_pattern = 0` starts with a ripple from the center. `start_pattern = 1`
starts with a diagonal cascade. Both orders switch at 10 s, and the caption names
the active pattern. The selector edits that binding in the AMX draft. The grid
and the build-time loop that installs its `always` bindings share an interval
with exclusive end `columns * rows`.

### Waves

A enters at 0.2 s, B at 2.5 s. Single-point addition appears at 5.5 s; the complete sum enters at 8.5 s. The phase and amplitude values replace the addition at 11 s. Initial phase holds until 12 s, moves by +180° at 12–18 s, holds until 21 s, moves to +360° at 21–26 s, then holds through 28 s.

- A(x)=sin(x); B(x)=sin(x+phase); the output is exactly A(x)+B(x).
- All three plots use the same domain and range. The `Col` supplies their spacing. The sample points derive their scale from the shared plot height and range.
- Phase, amplitude, sample-point values and curves derive from the same analytic phase. Amplitude is `2*abs(cos(phase/2))`.
- Continuous numeric strings update immediately, without repeatedly starting a whole-string morph.
- Initial phase 180° starts cancelled, reinforces midway and ends cancelled. No caption hardcodes the default narrative.

### Maintenance notice

The original announcement is visible from the first frame. At 4 s it moves left. At 4.4 s the second panel fades in its surface and first field. The time window and available features follow at 8 and 12 s. Both panels hold through 20 s. `Panel` owns the surface and the layout of each column. The three generated fields reuse the strings in the original announcement.

## Introductory lessons

| Source | Duration | Single purpose |
|---|---:|---|
| `scenes/first-move.amx` | 3 s | Declare a dot; animate `at` with a `#` marker |
| `scenes/compose.amx` | 4 s | Group transformation and Row alignment |
| `scenes/repeat.amx` | 5 s | Generated array in a Grid |
| `scenes/values.amx` | 6 s | Stateless `always` from absolute time |
| `scenes/timing.amx` | 6 s | Explicit absolute timeline markers |
| `scenes/finish.amx` | 5 s | Complete silent scene with a held poster frame |

Lessons are intentionally minimal, not duplicated work scenes. Lesson 06 can demonstrate `animatix render image finish.amx --time 5 -o poster.png`. Video requires a CLI built with the `video` feature.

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

## Earlier acceptance record

The earlier insertion-sort homepage and six lessons previously passed native CLI check and actually viewed storyboards. Hero 0/7 s full-resolution PNGs were pixel-identical. Lesson samples: first-move 0/0.5/1.25/2/3; compose 0/1/1.5/3/4; repeat 0/1/2/3/5; values 0/1.5/3/4.5/6; timing 0/1.5/2.5/3.5/6; finish 0/1/1.5/2.5/5.

The three refined works passed native CLI check, including One Rule preset 1 and Waves initial phases 90°/180° (unused-label hints only). The final Waves annotation renders negative additions with parentheses.

Actual rendered samples inspected:
- One Rule: default recording sampled at 1 fps; preset 1 storyboard at 0/3/6.5/12/17/20 s. Both switch the actual delay metric, then settle.
- Waves: phases 0°/90°/180°, each at 7/13.5/17.5/19/21.5/28 s. Curves, phase, resultant amplitude and semantic state agree. An earlier crossfade that superimposed labels was rejected and replaced by fade-through.
- The earlier Words study was reviewed at 0/3/7/11/15.5/20 s. Maintenance notice replaces that study at the same URL.

All three complete recordings were exported and their encoded frames sampled at 1 fps for visual inspection. ffprobe confirms 1280×720, 24 fps, exact 480/672/480 frames and 20/28/20 s. Posters are native full-resolution frames at 6.5/15/20 s; manifest hashes identify the final sources, posters and recordings. This is complete export plus sampled visual review, not a claim of watching every frame in real time. Native QA does not establish browser WebGPU playback or audio acceptance.

## Voiceover remains separate

The repository has a narration example, word-level JSON, an Edge-TTS helper, and `Audio`/speech-anchor/`Captions` support. This investigation did not establish asset-specific provenance for that existing voice, and its script does not match Words. A voiced edition needs an approved script/voice and provenance, actual audio plus word timings, speech-anchor choreography, listening/sync review, and browser audio scheduling/autoplay/seek acceptance. A synthesized metronome is not a substitute for narration.

## Completion-pass stories

- `move-the-basis.amx` (24 s): the keyframes animate the second basis vector.
  The grid, sample point, parallelogram and readout derive from its endpoint.
  A `Counter` rolls the two decimal places as the shear changes.
  The unit area is preserved; lengths and angles change.
  No public parameter is advertised: the authored tour deliberately compares
  zero, positive and negative shear on one fixed scale.
- `make-room.amx` (24 s): stable insertion sort on `[4, 2a, 5, 2b, 3]`. Counters
  count eight key comparisons and five rightward moves, excluding key placement.
  Each `Counter` rolls once alongside its comparison highlight or card shift.
  Explicit keyframe events pair each decision with its caption. `SequenceTile`
  moves the face and digit together, the slot and prefix share one spacing
  value, and a `Col` lays out the counters.
- `technique-reveal/focus/stagger/labels.amx`: four short, single-intent sources
  linked from Learn. Unlike works, techniques do not need a separate story arc.
