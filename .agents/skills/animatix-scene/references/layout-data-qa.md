# Layout, data and display QA

## Layout & anchors
- Start from the built-in standard library (`import "std/layout"`, `"std/diagram"`, `"std/media"`, `"std/fx"`, `"std/mech"`) whenever it removes work. Use `roles::*` bare enums and `theme.color.*` tokens, and never hand a template control of causal geometry.
- Use `at: target.port` (with optional `anchor` and `offset`) for adjacent sibling labels, or bind endpoints to actor/named `Anchor` ports (`child.right`) in parent/scene space; verify connections during motion, not only at rest.
- Components with `pub default` (and primitives with a primary `value_prop`, e.g. `Text`, `Counter`, `Image`) accept direct assignment (`caption = "Next"`, `tiles[0] = "9"`).
- Prefer named content slots where supported: `Mask` accepts `@clip { ... }` alongside default masked children, and `Callout` / `Brace` accept `@label { ... }` for rich label actors.

## Standard-library character budgets (`std/layout` + `std/diagram` + `std/media`)
Applies to scenes using `Frame` (`std/layout`), `CalloutCard` / `Node` (`std/diagram`), and `SubtitleBar` (`std/media`). Sizes scale proportionally with `unit() = min(w, h) / 720` (table below shows `1280×720` budgets; scale char widths proportionally for `960×540`). If text wraps unexpectedly or `animatix audit` reports `text.overflow`, **cut words** — never shrink fonts below `fit_min_size` or hand-nudge `max_width`.

| Component | Field | Role / floor | Budget & rules |
| --- | --- | --- | --- |
| `Frame` | `eyebrow` | `roles::eyebrow` | ≤ 48 chars, 1 line, UPPERCASE (`FIG NN · SECTION NAME`) |
| `Frame` | `title` | `roles::title` (`fit_min_size: 30 * unit()`) | ≤ 36 chars ideal (wraps to max 2 lines); state a question or claim |
| `Node` | `label` | `roles::body` (`fit_min_size: 16 * unit()`) | ≤ 18 chars at `width: 210 * u()`, max 2 lines |
| `Node` | `sublabel` | `roles::note` (`fit_min_size: 13 * unit()`) | ≤ 24 chars at `width: 210 * u()`, 1 line |
| `CalloutCard` | `title` | `roles::eyebrow` | ≤ 28 chars, 1 line |
| `CalloutCard` | `body` | `roles::body` (`fit_min_size: 15 * unit()`) | ≤ 90 chars at `width: 320 * u()`, max 4 lines |
| `SubtitleBar` | `text` | `roles::body` (`fit_min_size: 18 * unit()`) | ≤ 65 chars per cue, max 2 lines; one idea per beat |

- **Text floor & separation:** nothing below `16 px` at `720p` except deliberate grid/node micro-labels (`≥ 12 px`, `theme.color.ink_muted`); never duplicate adjacent article prose.
- **Gate:** `animatix check` + `animatix audit` must report zero `text.overflow`.

## Data & state synchronization
- Author values once. Use indexed actors for repeated series and `scan` for cumulative totals.
- Broadcast keyframe assignments with `arr[*].opacity = 1 [0.4s]` or `arr[0..=3].scale = 0.95` (inclusive `..=`; `always` still takes one index).
- Use a timed variable track (`total += value [0.4s]`) when a readout and history share one interpolated state, and `fade_in({a, b}) [0.5s]` for multi-actor entrances.
- Advance labels, marks, and history from the same state when they depict the same event; independently timed series can follow their own events. Size layout-managed dynamic labels for their longest value.
- **Discrete vs continuous:** use a shared piecewise state and explicit geometry where a discrete cut is required; a bare later `at` write or `[0s]` alone can interpolate before that marker. `BarChart` uses its own dataset path — verify actual frames around discrete changes.

## Charts (`BarChart` & `Graph`)
- `BarChart` accepts `data: {(key, value), ...}` or `zip(labels, values)`. A timed `chart.data` assignment interpolates heights by key; captions follow dataset order.
- A standalone `BarChart` scales from its largest positive value; inside a linear `Graph`, it uses the graph's `x_domain` / `y_domain`. Fix `y_domain` across states and keep `max_value: "auto"`.
- Check the zero baseline, signed bar tips, and `PlotCurve` paths against the painted ticks — not only labels.
- **Exact bar centers & value labels:** `show_labels: true` draws category labels under the baseline, not numeric values above bars. Inside a `Graph` with `x_domain: (x0, x1)`, `bar_width: w`, `gap: g`, bar `i` (0-indexed) sits at `x_center(i) = x0 + g + i * (w + g) + w / 2`. Set `x1 - x0 = n * w + (n + 1) * g` (e.g., 4 bars with `w: 0.5, g: 0.5` → `x_domain: (0, 4.5)`, centers `0.75, 1.75, 2.75, 3.75`).
- Position value `Text` labels (`anchor: center`, or `baseline` / `baseline_left` / `baseline_right` when aligning mixed-size text on a shared baseline) from those same `let` constants via `graph.map(bar_x(i), value + offset, space: "scene")` — never guess `x = 1, 2, 3, 4`.
- Give `y_domain` at least 20–25% headroom above the highest bar so value labels clear top borders and painted `y_ticks` lines (`y + offset` off tick lines). Leave `>= 32` px card padding above axis titles and `>= 36` px below the baseline for category labels + takeaway caption.

## Visual & display checks
- **Reverse the comparison:** when editable inputs can reverse a comparison, render the held frame at delivery size with `--set INPUT=VALUE` for a reversed case (and a tie if possible). Verify both values, which item the caption names, and that the reference stays fixed.
- **Identity in grayscale:** when color identifies a series or state, render the telling moment at displayed width:
  `animatix render <scene.amx> -o <frame.png> --at <seconds> --width <pixels> --grayscale`
  Verify you can trace series past crossings and distinguish before/after states; if not, add non-color cues (line style, marker, or adjacent status label) and recheck in grayscale and color.
- **Display width & compare:** pass `--display-width <px>` to `audit` (e.g. `--display-width 360` for a 360 px column). For before/after comparisons, run `animatix storyboard <after.amx> --compare <before.amx>` at delivery scale at times where the change should be visible; exported frames still decide whether marks and labels agree.
