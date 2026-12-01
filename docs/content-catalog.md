# Example sources

Public scenes live in [`web/content/scenes/`](../web/content/scenes/). The
homepage, showcase, lessons, techniques and Playground use this source tree.
The [repository index](../examples/README.md) opens the same files with native
tools. Compose each entry around one teaching goal or a complete explanation.

The [homepage selection](../web/app/src/lib/home-films.ts) lists five films and
six editable sketches. The wheel uses one AMX entry with English and Simplified
Chinese Fluent resources. Its four companion films import their illustrations
from [the film templates](../web/content/templates/films/). The
[preview manifest](../web/content/preview-manifest.json) records the exports for
both wheel languages and the other films.

The [Playground catalog](../web/app/src/lib/scene-catalog.ts) also includes the
Showcase works, Learn lessons, techniques and standalone studies. Quickstart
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
