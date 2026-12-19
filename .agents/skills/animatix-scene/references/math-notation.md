# Math notation

`Math` parses pure AsciiMath (plus `@term{...}` and `color(...)`). `Text("...")` paints literal Unicode, so AsciiMath operators inside `Text` appear as characters instead of a formula. The `$$ ... $$` shorthand is also `Math`.

| Wrong (LaTeX habit) | Right (AsciiMath) |
| --- | --- |
| `\frac{a}{b}` | `frac(a, b)` or `(a)/(b)` |
| `\lim_{h \to 0}` or `lim_{h->0}` | `lim_(h->0)` |
| `x^{n+1}` / `a_{i+1}` | `x^(n+1)` / `a_(i+1)` |
| `\to` / `\rightarrow` / `\implies` | `->` / `=>` |
| `\sqrt{x}` / `\sqrt[n]{x}` | `sqrt(x)` / `root(n)(x)` |
| `\cdot` / `\times` / `\infty` / `\approx` | `cdot` / `xx` / `oo` / `~~` |
| `\mathbf{x}` / `\mathbb{R}` / `\text{limit}` | `bf(x)` / `bb(R)` / `text(limit)` or `"limit "` |
| `\alpha` / `\Delta` / `\theta` | `alpha` / `Delta` / `theta` |
| `\left( ... \right)` | `( ... )`, `[ ... ]`, or `{: ... :}` |

Drop LaTeX backslashes. A bare `{...}` is a visible group: `lim_{h->0}` paints braces, while `lim_(h->0)` makes the limit subscript. Parentheses group script and fraction arguments without painting. Use invisible grouping `{: ... :}` when grouping must not add delimiters.

The only intended `{...}` syntax in `Math` is `@term{...}`. Term names are unique, non-nested, and targetable:

```animatix
eq: Math, text: "f'(x) = @limit{lim_(h->0)} frac(f(x + h) - f(x), h)",
  at: (450, 260), font_size: 44
#0.8s
highlight(target: eq, term: "limit", color: with_alpha(theme.color.accent, 0.28), blend: "normal") [500ms]
#2.0s
unhighlight(target: eq, term: "limit") [300ms]
```

- **Dark-theme contrast:** for `highlight(target: eq, term: "...")`, pass a translucent color (`with_alpha(theme.color.accent, 0.28)`) with `blend: "normal"`. Avoid opaque colors with `blend: "screen"` (or the default `"difference"`), which bleach or invert white formula text.
- **Whole-box vs. term highlight:** setting `highlight_opacity` directly on a `Math` actor paints a backdrop box over the **entire formula bounding box**, not an individual `@term`. Clear a term highlight with `unhighlight(target: eq, term: "...")`.

Without the term wrapper, the complete formula is:

```animatix
eq: Math, text: "f'(x) = lim_(h->0) frac(f(x + h) - f(x), h)"
```

A rejected formula stops the build with `Math '<label>' at <time>s: <parser detail>`, commonly including `unclosed '{'` or `missing base before '_' or '^'`. LaTeX-looking input can also parse as stray `\`, command letters and braces, producing a visually wrong formula with no build error; check the rendered paint, not only audit status.
