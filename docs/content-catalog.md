# Example sources

Public scenes live in [`web/content/scenes/`](../web/content/scenes/), and
documentation feature specimens live in
[`web/content/catalog/`](../web/content/catalog/). The homepage, showcase,
lessons, techniques and Playground use `web/content/scenes/`, while `/docs/catalog/`
draws from `web/content/catalog/` (indexed by
[`web/app/src/lib/catalog.ts`](../web/app/src/lib/catalog.ts)). The
[repository index](../examples/README.md) opens the public scenes with native
tools. Compose each entry around one teaching goal or a complete explanation.

The [homepage selection](../web/app/src/lib/home-films.ts) lists nine films,
four interactive micro-scenes, and six small examples. Both `wagon-wheel` and
`rain-umbrella` (along with `sideways-circle`) have `en` and `zh-Hans` Fluent
catalogs under [`web/content/scenes/locales/`](../web/content/scenes/locales/).
Three films (`torn-ticket`, `quiet-carriage`, and `piston-stroke`) import their
illustrations from [the film templates](../web/content/templates/films/). The
[preview manifest](../web/content/preview-manifest.json) records source and
poster still integrity (not MP4 video exports) across `works`, `stills`, and
`films`.

The [Playground catalog](../web/app/src/lib/scene-catalog.ts) also includes the
Showcase works, Learn lessons, techniques and standalone studies, alongside the
documentation feature specimens in
[`web/content/catalog/`](../web/content/catalog/) (indexed by
[`web/app/src/lib/catalog.ts`](../web/app/src/lib/catalog.ts)). Quickstart
uses insertion sort. The noise-cancellation journey uses the same source as
the carriage film. Learn and the homepage share the anchoring sketch.
The site build checks that each language offers every public entry exactly
once at the root and at the project subpath. Keep imported modules and
localization resources inside `web/content/` so both web and native tools
can resolve paths from the same entry.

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
