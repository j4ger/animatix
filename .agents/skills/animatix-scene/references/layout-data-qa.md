# Layout, data and display QA

## Layout & anchors
- Start from a layout component (`assets/layout-kit.amx`) only when it removes work (e.g., math or metric starter). Keep local imports with the scene, use roles and theme tokens, and never hand a template control of causal geometry.
- Use `above`/`below`/`left_of`/`right_of` + `gap` for adjacent sibling labels, or bind endpoints to actor anchors (`child.right`) in parent/scene space; verify connections during motion, not only at rest.
- Components with `pub default` (and primitives with a primary `value_prop`, e.g. `Text`, `Counter`, `Image`) accept direct assignment (`caption = "Next"`, `tiles[0] = "9"`).

## Figure-kit character budgets (1280×720)
Applies to scenes using the figure kit (`crates/animatix/tests/fixtures/amx/lib/figure.amx`: `FigHead`, `Band`, `InfoCard`). If text wraps or `animatix audit` reports `text.overflow`, **cut words** — never shrink the font or hand-nudge `text_max_width`.

| Template | Field | Size | Budget & rules |
| --- | --- | --- | --- |
| `FigHead` | `kicker` | 18 px caps | ≤ 52 chars, 1 line, UPPERCASE (`FIG NN · SECTION NAME`) |
| `FigHead` | `title` | 56 px bold | ≤ 30 chars, 1 line (may rise 58–64, never < 56); state a question or claim, not implementation |
| `Band` | `label` | 16 px caps | ≤ 56 chars, 1 line, UPPERCASE (`SECTION NAME · qualifier`); shares left edge with content |
| `Band` | slot content | ≥ 16 px chips | Row width ≤ `width` (default 1088); shared chip `width`/`height` for even rhythm |
| `InfoCard` | `title` | 20 px semibold | ≤ 16 chars at `width: 200` (scale `width` with text; inner padding `width − 36`) |
| `InfoCard` | `sub` | 16 px muted | ≤ 24 chars at `width: 200`; one fact per card |

- **Whole-figure cap:** 1 `FigHead`, ≤ 2 `Band`s, ≤ 2 `InfoCard`s per 1280×720 figure.
- **Captions (`stage.Caption`):** ≤ 55 chars, 1 line, one idea per act, ≤ 3 captions total (hook / mechanism / payoff).
- **Text floor & separation:** nothing below 16 px except deliberate grid micro-labels (≥ 12 px, `theme.color.ink_muted`); never duplicate adjacent article prose.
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
- Position value `Text` labels (`text_anchor: "center"`) from those same `let` constants via `graph.map(bar_x(i), value + offset, space: "scene")` — never guess `x = 1, 2, 3, 4`.
- Give `y_domain` at least 20–25% headroom above the highest bar so value labels clear top borders and painted `y_ticks` lines (`y + offset` off tick lines). Leave `>= 32` px card padding above axis titles and `>= 36` px below the baseline for category labels + takeaway caption.

## Visual & display checks
- **Reverse the comparison:** when editable inputs can reverse a comparison, render the held frame at delivery size with `--set INPUT=VALUE` for a reversed case (and a tie if possible). Verify both values, which item the caption names, and that the reference stays fixed.
- **Identity in grayscale:** when color identifies a series or state, render the telling moment at displayed width:
  `animatix render <scene.amx> -o <frame.png> --time <seconds> --width <pixels> --grayscale`
  Verify you can trace series past crossings and distinguish before/after states; if not, add non-color cues (line style, marker, or adjacent status label) and recheck in grayscale and color.
- **Display width & compare:** pass `--display-width <px>` to `audit` (e.g. `--display-width 360` for a 360 px column). For before/after comparisons, run `animatix storyboard <after.amx> --compare <before.amx>` at delivery scale at times where the change should be visible; exported frames still decide whether marks and labels agree.
