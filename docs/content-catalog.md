# Example sources & content architecture

All public, tutorial, reference, and comparison `.amx` sources live under the
single repository root [`examples/`](../examples/), indexed by
[`examples/manifest.json`](../examples/manifest.json).

## Directory layout

| Directory | Role |
|---|---|
| `examples/showcase/` | Complete multi-feature films, curated works, and spatial/motion studies (including `wagon-wheel/` sub-modules and `locales/`) |
| `examples/labs/` | Interactive parameter labs (`micro-physics`, `micro-formula`, `micro-section`, `micro-optics`) |
| `examples/learn/` | Linear onboarding lessons (`first-move`–`finish`), technique recipes, quickstart (`insertion-sort`), and starter sketches |
| `examples/reference/` | Single-feature documentation catalog specimens and native CLI/3D/expression reference scenes |
| `examples/comparisons/manim/` | Manim Community & ManimGL parity adaptations |
| `examples/lib/` | Shared importable scene modules (`layout.amx`, `paper.amx`, `stage.amx`, `ui.amx`, `spatial-arrow.amx`, `films/`) |
| `examples/assets/` | Example-only binary assets (`mesh-assets/`) |
| `web/content/` | Generated website artifacts only (`posters/`, `journey/`, `preview-manifest.json`) — zero hand-authored `.amx` files |

## Single source of truth & site publication

- **`examples/manifest.json`** declares every example's `id`, `kind`, `entry`,
  `public_scene` / `catalog` flags, `locales`, and tunable `params`. The web app
  (`web/app/src/lib/scene-source.ts`, `web/app/src/lib/overrides.ts`) reads from
  this manifest directly.
- **Stable public URLs**: During site assembly (`web/tools/site/site-artifact.sh`),
  public scenes, catalog specimens, and `examples/lib/` are projected into
  `_site/content/{scenes,catalog,lib}` alongside `web/content/{posters,journey,preview-manifest.json}`,
  keeping `/content/scenes/<id>.amx` and `/content/catalog/<file>` URLs stable.
- **Engine test isolation**: Unit tests under `crates/` must never read or hardcode
  files from `examples/` or `web/content/`. Test fixtures live inside
  `crates/*/tests/fixtures/`. Only the four directory-level corpus scanners
  (`broken_corpus.rs`, `public_scenes_invariants.rs`, `roundtrip_examples.rs`,
  `formatter_preservation.rs`) traverse `examples/` as a whole.

## Validation commands

```bash
python3 tools/content/check-scene-imports.py
python3 tools/content/content-catalog.py --check
bash tools/content/content-sync.sh
bash tools/quality/check_examples.sh
```
