# Example sources

Public scenes live in [`web/content/scenes/`](../web/content/scenes/), and
documentation reference specimens live in
[`web/content/catalog/`](../web/content/catalog/). The
[unified Gallery](../web/app/src/lib/gallery.ts) is the single source of truth
for complete public works across the homepage, Showcase (`/showcase/`), and
Playground, while `/docs/catalog/` draws from `web/content/catalog/` (indexed by
[`web/app/src/lib/catalog.ts`](../web/app/src/lib/catalog.ts)). The
[repository index](../examples/README.md) opens public scenes with native
tools.

The [unified Gallery](../web/app/src/lib/gallery.ts) organizes all 18 curated
works (9 explainer films, 5 motion studies, and 4 interactive labs) into four
domain groups (`physics`, `math`, `spatial`, and `interactive`). The homepage
Hero stage reads the four `featured: true` flagship films (`camera-lens`,
`double-pendulum`, `three-shadows`, and `wagon-wheel`) directly from the same
list rather than maintaining a separate flagship catalog. Both `wagon-wheel`
and `rain-umbrella` (along with `sideways-circle`) have `en` and `zh-Hans`
Fluent catalogs under
[`web/content/scenes/locales/`](../web/content/scenes/locales/). Three films
(`torn-ticket`, `quiet-carriage`, and `piston-stroke`) import their
illustrations from [the film templates](../web/content/templates/films/). The
[preview manifest](../web/content/preview-manifest.json) records source and
poster still integrity (not MP4 video exports) across `works`, `stills`, and
`films`.

The [Playground catalog](../web/app/src/lib/scene-catalog.ts) reuses the same
four Gallery domain groups alongside the six linear Learn lessons and four
Technique recipes. Quickstart uses insertion sort. The noise-cancellation
journey uses the same source as the carriage film. The site build checks that
each language offers every public entry exactly once at the root and at the
project subpath. Keep imported modules and localization resources inside
`web/content/` so both web and native tools can resolve paths from the same
entry.

Put regression inputs near their assertions and keep benchmark inputs under
the owning workload. Preserve a benchmark's scene, assets, and IDs across
moves. The narrated starter's media lives with the starter and ships inside
the native binaries. The former public and native collections are available
at [the pre-migration revision](https://github.com/j4ger/animatix/tree/fb1aee420f42e86e08f95f3e8e223394d9955056).
The [former Epicycles walkthrough](https://github.com/j4ger/animatix/tree/fb1aee420f42e86e08f95f3e8e223394d9955056/web/demos/epicycles)
has no public entry. Its imported harmonic function, Graph stroke reveal and
chapter transition are exercised by the
[SDK composition fixture](../crates/animatix-web/tests/fixtures/amx/composition/curve-handoff.amx).

Use `python3 tools/content/content-catalog.py --check` to inspect the tracked
source inventory. The report includes source hashes, import edges and literal
references. It does not replace the SDK import and asset preparation tests.

## Demo architecture and expansion rules

To scale cleanly as new primitives, effects, and components land, every
example follows a simple **two-layer model** (plus automated tests):

1. **Layer 1 — Inline Reference examples (`docs/`, `web/content/catalog/`)**:
   Single-primitive, single-effect, and single-property demonstrations belong
   inline on their Reference documentation page (rendered with `<amx-player>`
   or grouped in `web/content/catalog/`). Adding a new primitive, filter, or
   property **never** adds a standalone file to the Gallery or Playground menu.
2. **Layer 2 — Unified Gallery (`web/app/src/lib/gallery.ts`, `web/content/scenes/`)**:
   Standalone `.amx` demos are reserved for complete, self-contained
   multi-feature scenes and interactive studies organized by **domain**
   (`Physics & mechanics`, `Math & algorithms`, `3D & motion design`, and
   `Interactive labs`). Flagship homepage picks are simply entries marked
   `featured: true`—not a separate list. Linear Learn lessons stay separate as
   tutorials.
3. **Tests stay out of demos (`crates/*/tests/`, `cargo xtask baseline`)**:
   Edge cases, stress tests, and visual regressions live in the Rust test
   suite and visual baselines, never in `examples/` or the Gallery. Standalone
   files in `examples/` are reserved for CLI or native parity references and
   are validated in CI by `tools/quality/check_examples.sh`.
