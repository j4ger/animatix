# Typed colors & built-in colorschemes

## Built-in colorschemes

Set a scene-wide palette in `config { colorscheme: "<name>" }` so tokens (`theme.color.accent`, `theme.color.surface`, `theme.color.ink`, `theme.color.line`, etc.) stay harmonious across an entire article or series:

| Colorscheme | Surface | Best fit |
| --- | --- | --- |
| `editorial-dark` | Deep slate-navy dark | Dark web explainers, videos, slides, math/architecture breakdowns (default for dark delivery) |
| `paper` | Warm off-white paper | Light-background blog posts, technical articles, printed/PDF notes (default for light articles) |
| `default-light` | Crisp neutral white | Clean documentation diagrams and high-contrast light UI embeds |
| `default-dark` | Neutral dark | General dark-mode technical diagrams |
| `vivid` | Saturated high-energy | High-contrast emphasis, short-form social clips, bold categorical charts |
| `neon-night` | Deep dark + glowing accents | Cyber/signal/hardware demos where luminous highlights lead |

## Color syntax

Use `Color` values only where a color is expected. These are the accepted forms:

- Fixed custom color: hex literals `#ff2d55` (RGB) and `#ff2d5580` (RGBA, alpha last), or 3-digit shorthand `#f55`, case-insensitive. (Legacy `hex_color("ff2d55")` remains supported for compatibility.) Never wrap a hex color literal in quotes: `"#f55"` is a `Str`, not a `Color`.
- Computed color: `rgb(1, (80 + 20 * sin(t)) / 255, 90 / 255)`, or `rgba(..., 0.5)`. Every channel is 0–1, including alpha. Divide byte RGB values by 255 to map 0–255 to 0–1. In the example, 80 is the green channel midpoint and 20 is its excursion in either direction. Choose both from the intended color range. If the expression can overshoot, use `clamp(x, 0, 1)` explicitly. No automatic byte mode.
- Palette tokens: use names such as `theme.color.accent`, `theme.color.ok`, `theme.color.ink`, `theme.color.surface`, or `theme.color.line`. Use bare `auto` for automatic palette assignment where supported, not `"auto"`.
- Migrate color properties, assignments, typed component arguments, gradient stops and color function inputs. Do not turn unrelated strings into colors; a plain quoted string or quoted color name is not a Color.

Run the [example](../assets/typed-colors.amx). Check the actual painted values, not only whether it builds.
