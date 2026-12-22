# Typed colors & built-in themes

## Built-in themes & appearances

Set a scene-wide theme (built-in or custom from `animatix.toml` / `themes/*.toml`) and polarity in `config { theme: "<name>", appearance: <mode> }` (or override at render/audit time with `--theme <name> --appearance <mode>`):

<!-- BEGIN GENERATED: builtin-themes -->
- **Themes (`theme`):** `studio`, `paper`, `chalk`, `blueprint`
- **Appearances (`appearance`):** `dark`, `light`, `auto`
<!-- END GENERATED: builtin-themes -->

| Theme | Default appearance | Surface & character | Best fit |
| --- | --- | --- | --- |
| `studio` | `dark` | Deep slate dark, crisp cyan & violet accents (light variant: crisp cool white) | Dark web explainers, launch videos, slides, math/architecture breakdowns |
| `paper` | `light` | Warm cream paper, terracotta & teal accents (dark variant: warm charcoal) | Light-background blog posts, technical articles, printed/PDF notes |
| `chalk` | `dark` | Slate-green chalkboard, warm chalk & amber accents | Classroom/lecture-style explainers and derivations |
| `blueprint` | `dark` | Cobalt drafting ground, cyan & amber accents | Engineering schematics, system diagrams, CAD/hardware walkthroughs |

Optional **brand accent overrides** (Track C `config` keys): set `accent: #hex` and/or `accent_2: #hex` inside `config { ... }` once available in your build to re-tint `theme.color.accent` and `theme.color.accent_2` across all `std/*` components without replacing the full theme.

## The 16 `theme.color.*` tokens

Every built-in theme defines the same 16 semantic color tokens (polarity flips automatically with `appearance: light | dark`):

| Group | Tokens | Usage |
| --- | --- | --- |
| Surfaces | `theme.color.bg`, `theme.color.surface`, `theme.color.surface_raised`, `theme.color.surface_glass`, `theme.color.scrim` | Scene floor, base cards, elevated cards, translucent caption bars, drop shadows/vignettes |
| Ink | `theme.color.ink`, `theme.color.ink_secondary`, `theme.color.ink_muted` | Primary headings/body, secondary labels, subtle ticks/hints |
| Lines | `theme.color.line`, `theme.color.line_subtle` | Visible borders/dividers and hairline card borders |
| Accents | `theme.color.accent`, `theme.color.accent_2` | Primary and secondary distinct series/highlight hues |
| Semantic | `theme.color.info`, `theme.color.ok`, `theme.color.warn`, `theme.color.danger` | Status badges, deltas, checks, alerts |

Note: `theme.color.accent` and `theme.color.info` are both cool blue/cyan hues in `studio`. To distinguish two competing series or states, pair `theme.color.accent` with `theme.color.accent_2`, `theme.color.ok`, `theme.color.warn`, or `theme.color.danger`.

## Color syntax

Use `Color` values only where a color is expected. These are the accepted forms:

- Fixed custom color: hex literals `#ff2d55` (RGB) and `#ff2d5580` (RGBA, alpha last), or 3-digit shorthand `#f55`, case-insensitive. (Legacy `hex_color("ff2d55")` remains supported for compatibility.) Never wrap a hex color literal in quotes: `"#f55"` is a `Str`, not a `Color`.
- Computed color: `rgb(1, (80 + 20 * sin(t)) / 255, 90 / 255)`, or `rgba(..., 0.5)`. Every channel is 0–1, including alpha. Divide byte RGB values by 255 to map 0–255 to 0–1. If an expression can overshoot, use `clamp(x, 0, 1)` explicitly.
- Palette tokens: use `theme.color.*` tokens above (never legacy `surface.*` or `text.*` dot-paths). Use bare `auto` for automatic palette assignment where supported, not `"auto"`.
- Migrate color properties, assignments, typed component arguments, gradient stops, and color function inputs. Do not turn unrelated strings into colors; a plain quoted string is not a `Color`.

Run the [example](../assets/typed-colors.amx). Check the actual painted values, not only whether it builds.
