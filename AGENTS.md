# Agent Guide for Animatix

Animatix is a Rust workspace for a layout-first animation DSL (`.amx`). Pipeline: parse `.amx` → build `Timeline` → evaluate per-frame → render via Vello/WGPU.

## Map

- `crates/animatix-core`: shared capability and effect contracts, the built-in **property descriptor table**, icon glyphs, `RenderError`, and the built-in catalog under `animatix_core::builtins`. The crate has no engine or parser dependencies.
- `crates/animatix-syntax`: parser, AST, module system, diagnostics, formatter, and property/type layer. Contract tables derive from `animatix_core::builtins`.
- `crates/animatix-text`: direct `ttf-parser`/`rustybuzz` text shaping, pure-Rust OpenType `MATH` layout (`Fira Math`), and the lightweight zero-regex `Code` syntax highlighter. Native builds embed fonts via `bundled-fonts`, and web packages load the `web/fonts` pack.
- `crates/animatix`: engine — timeline ECS world/stores, build/evaluate, `BehaviorDef` family systems, composition, frame vocabulary.
- `crates/animatix-render`: GPU presentation above the engine — Vello/wgpu core, filter backend, offscreen frames, transitions, export encoders. One-way: public engine API only.
- `crates/animatix-cli`, `crates/animatix-gui`: CLI and eframe/egui workbench (source editor, preview, read-only inspector).
- `crates/animatix-analyzer`, `crates/animatix-lsp`: language intelligence and its LSP wrapper; update the analyzer when syntax changes.
- `crates/animatix-web`: wasm32 playback and source preparation with `SourcesOnly` module reuse. The SDK uses Vello GPU and prefers WebGPU with WebGL2 fallback. The site provides a source editor at `/playground/`. See `web/README.md` for SDK and site entry points.
- `crates/animatix-i18n`: Fluent localization catalogs and lookup helpers.
- `crates/animatix-narration`: narration transcription, alignment, subtitle, and audio-mix pipeline.
- `crates/eparts`: themed egui widgets.
- `tools/xtask`: workspace automation (`cargo xtask baseline` and maintenance helpers).
- `web/tools/`: site/SDK build, smoke, benchmark, and helper crates/scripts.
- `crates/animatix-syntax/src/token/`: the single lossless tokenizer (parser input, LSP tokens, GUI highlighting).
- `docs`: `roadmap.md` is remaining work only, `docs/ecs.md` is normative ECS + structure contract; historical rationale lives in git history. `web/content/scenes/` holds the public examples. Keep focused regression fixtures beside their tests. Human review and temporary experiments run through the harness.

## Key Docs

- `docs/spec.md` — language surface; `docs/primitives.md` and `docs/properties.md` are the quick reference tables.
- `docs/architecture.md` — pipeline and crate layering; `docs/ecs.md` — timeline storage, component checklist, structure gate.
- `docs/effects.md` — effect chain contract.
- `docs/contributing.md` — workflows, project structure, LSP, error model, release details; `docs/performance_evaluation.md` — measurement method.
- `docs/roadmap.md` — what is left (historical rationale lives in git history).

## Authoring skills

For a topic or script, start with [animatix-explainer](.agents/skills/animatix-explainer/SKILL.md). For a settled scene brief, start with [animatix-scene](.agents/skills/animatix-scene/SKILL.md). For an importable object or a component handoff, start with [animatix-component](.agents/skills/animatix-component/SKILL.md). Open the entry that matches the requested deliverable and follow its handoffs as needed.

## Workflow

0. **Background tasks need no polling.** The harness notifies on completion; a `while pgrep -f '<pattern>'` loop self-matches and never exits. If a bound is truly needed, exclude self (`pgrep -f 'cargo bench' | grep -vx "$$"`).
1. Read the relevant docs before changing (`spec.md`, `architecture.md`, `ecs.md`, etc.).
2. **Follow the three-tier PR gate discipline** (see `docs/contributing.md` for shell boundaries):
   - **Tier 1 — Fast hooks & preflight (zero-Nix, mandatory before every commit/push):** enable once per clone via `git config core.hooksPath tools/git-hooks` (runs path-scoped staged `< 3s` `pre-commit` checks on exact staged blobs plus full `tools/ci/preflight.sh` on `git push`), or run `tools/ci/preflight.sh` directly. Preflight runs all `shell=none` gates (`structure`, `doc-links`, `ci-policy-tests`, `content-sync`, `workflows`), checks `rustfmt --edition 2024 --check` on changed `.rs` files, runs fast Node unit/controller checks when `web/` changed, and flags generated-doc checks when property/projection files change.
   - **Tier 2 — Touched-crate verification (before opening or updating a PR):** run `cargo test --locked -p <crate> --lib` (plus affected integration harnesses) and `cargo clippy --locked -p <crate> --tests -- -D warnings`. Inside `nix develop`, run `tools/ci/ci.sh gate fmt lint check test`. When changing property descriptors, bindings, or projection metadata, also run `cargo xtask sync-docs --check`.
   - **Tier 3 — Rebase and merge discipline:** before opening a PR or pushing after `main` moves, rebase onto `origin/main` and re-run `tools/ci/preflight.sh` so merge skew cannot silently trip `structure` or `doc-links` in CI.
3. **`tools/ci/ci.sh` is the single definition of green.** Every CI check is a named gate there, CI's matrix comes from it, and `release.yml` uses the same list. Add a gate, never a raw cargo command in workflow YAML (`workflows` fails that). `tools/ci/ci.sh gates` lists every gate **and its required shell**; enter each shell from a clean environment (`env -i` if a dev shell is already loaded, because devshells prepend to PATH). Never commit with a failing gate.
4. **An embedded scene owes a resting composition.** `autoplay loop` cycles are `duration` + `hold`, so an outro may animate parameters but may not erase the cast: the held frame is what the page shows. `--policy site` and resting composition are still checked by `web/tools/site/site-rest-check.py`. Author scenes with visual review as the primary judgment:
   - `animatix audit <file> --format brief --run-dir <dir>`: primary agent review loop (writes `storyboard.png`, bounded `anchors`, `crops/`, and `next_action`). Add `--candidates` to include Info-level candidates (e.g. `Space3D` solid penetration / coplanar depth); add `--evidence <dir>` for standalone per-finding cropped/annotated images.
   - `animatix storyboard <file>`: standalone visual check for cues, overlaps/clipping, and resting frame. Add `--interactive` to scrub camera motion with guides in a standalone HTML storyboard.
   - `animatix audit <file> --delta <baseline_json>`: focuses review on new changes (tags findings with `baseline_state: "new" | "unchanged"` and evaluates `--fail-on` against new findings only).
   - `cargo xtask baseline <file>`: guards regression.
   - `animatix check <file>`: assists iteration; `animatix spec [query...]` queries/searches the 8 binary-embedded DSL specs (`--list [topic]`, `--full`, `--filter <q>`).
   - Zero-warning gate: `tools/ci/ci.sh gate scene-audit` enforces zero errors and warnings on the public scene corpus.
5. Update docs for user-visible behavior. `docs/roadmap.md` is remaining work only; `docs/releases/` files named `vX.Y.Z.md` contain human-edited, finalized release notes; `git-cliff` may produce a draft for review. `CHANGELOG.md` is an optional overview. Keep detailed post-mortems in PR descriptions and commit messages rather than accumulating archive docs.
6. Ask on unclear design choices and call out design flaws you notice.
7. Stage only the intended changes and use ordinary `git commit`. Conventional Commits are recommended, not required; choose a useful scope when appropriate.
8. Review and edit release notes for readers, rather than copying the commit log verbatim.
9. Release only with an explicitly chosen version and tag on clean `main`. Preparing files does not authorize committing, tagging or publishing; never infer a version bump from commit messages. Details: `docs/contributing.md`.

## Common Pitfalls

- **GUI/tooling drift**: `cargo check -p animatix` does not compile the GUI, analyzer, or LSP; use `cargo check --workspace --all-targets`.
- **Timeline data is ECS data**: per-entity state belongs in a `World` component store keyed by `EntityId` — never a new label-keyed `Timeline` map or aggregate per-actor struct. `ActorCaps`/`BehaviorId` are stored components and dispatch goes through `BehaviorDef` family systems. `docs/ecs.md` is normative: follow its "Adding a Component" checklist, update snapshot helpers in the same change, route writes through `Timeline`/`EntityMut` so the frame cache is invalidated, and never reintroduce a string-keyed frame-path fallback.
- **Follow the structure gate and hot-file rule**: `tools/ci/ci.sh gate structure` enforces `docs/ecs.md` §7: hard ceilings of production files <= 1500 lines, tests <= 2000, production functions <= 250, tests <= 300, plus non-blocking soft watermarks at 1200 (production) and 1400 (tests). **Never append new tests to a test file already over 1200 lines** — convert it to a `<module>/tests/` directory (`mod.rs` declaration-only <= 100 lines, shared fixtures in `helpers.rs`, domain submodules of ~300–600 lines). Over-limit functions are frozen in `tools/quality/function-size-allowlist.tsv`; split the function, delete its row, and never add or raise one.
- **Evaluation paths**: build-time expressions (`evaluate_expr`) and frame-time modifier/plot closures both use the unified IR VM (`compile_expr` → `evaluate_compiled_expr`, leaves shared via `eval_shared`). A new expression *semantic* follows the checklist in `docs/contributing.md`.
- **Workspace-wide cargo needs the dev shell (ALSA)**: `animatix-gui` → `rodio` → `cpal` → `alsa-sys` probes ALSA via `pkg-config`; outside `nix develop` any `--workspace` command dies there. It is a missing system library, not a code fault — do not edit `Cargo.toml` or set `PKG_CONFIG_PATH`. A GUI-free single-crate run passing is not workspace evidence.
- **"Hidden by default" is position-dependent**: an actor declared **before the first keyframe** with no explicit `opacity` is seeded `opacity: 0` until an entrance (`fade_in`, `wipe_in`, `draw_in`, `reveal_in`) or explicit `opacity` reveals it; one declared *inside* a keyframe is visible at once. A pixel/`debug_readback` sample taken before the entrance measures an empty stage: run `animatix check` (a `never-revealed` warning means nothing lifts it) and sample at/after the reveal. An explicit `opacity: 0` is a seed any entrance lifts to 1.0; other authored opacities are where it settles.
- **Layering is one-way**: `animatix-render` depends on `animatix`, never the reverse. The seam is `FilterBackend` in `animatix::timeline`; the engine's renderer module holds only frame vocabulary. `animatix-render` is a **dev-dependency** for export-path examples — do not use its types in engine unit tests, or Cargo builds the engine twice and the types stop unifying.

## Optional Features: Video Export

Default native CLI and GUI builds support MP4, WebM, MOV, PNG, WebP, and GIF out of the box by invoking `ffmpeg` and `ffprobe` as CLI sidecars — no FFmpeg C headers, `rsmpeg`, or `--features video` flag are required at build time (`nix develop` provides `ffmpeg` on `PATH`, or install a managed sidecar via `animatix doctor --install`):

```bash
cargo build -p animatix-cli -p animatix-gui
cargo run -p animatix-cli -- render web/content/scenes/first-move.amx --fps 30 -o demo.mp4
cargo run -p animatix-cli -- render web/content/scenes/first-move.amx --fps 15 -o demo.gif
```

Native CLI/GUI keep rendering, text, image decoding, and SVG enabled by default; `animatix-web` compiles one unified Wasm module (`animatix_web_bg.<build_id>.wasm`) with all runtime capabilities (`Text`, `Math`, `Code`, `Image`, `Svg`, `raster-encode`) and loads the external font pack (`web/fonts`) on demand (`FeatureMask::RICH_TEXT` bit 0 remains reserved/unused). Real feature switches are `image-decode` and `svg` on `animatix`, `raster-encode` on `animatix-render`, `theme-json` and `dev-screenshots` on `animatix-gui`, plus `perf-tracing` (default-on), `bundled-fonts` (native default; off in web packages), and `serde`. Without `ffmpeg`/`ffprobe`, PNG/WebP/GIF still export; MP4/WebM/MOV require the FFmpeg CLI sidecar.

## Adding or Changing a Property

`animatix-core::property::PROPERTY_DESCRIPTORS` is the single declaration (name, `Applicable` — including `Applicable::PrimitiveOwned` for actor-exclusive properties — value kind, `doc_group`, and exceptional `AuthoredTypeHint`; typed lookups use `PropKey<T>`). Three things must line up, or tests fail:

1. `animatix-syntax::schema::raw_property_types()` — the derived type-system view, index-aligned (`property_types_line_up_with_descriptors`).
2. `animatix::timeline::property_registry::BINDINGS` — engine binding (plan-slot `ValueType`, flags, storage field, default, read source), joined into `PROPERTY_REGISTRY` by name (`every_binding_has_a_descriptor`, `value_kinds_agree_with_descriptors`); an unbound descriptor must appear in `UNBOUND_DESCRIPTORS` with a reason.
3. The frame-time read path and its `ANIMATED` flag (`frame_consumed_properties_are_flagged_animated`).

`PropertyId` is the descriptor row index and serialized plans store it: **append rows, never reorder or remove** (`property_id_order_is_pinned`).

## Analyzer & LSP Rules

Keep `animatix-analyzer` single-source, I/O-free, and aligned with the compiler (enforced by `tools/quality/analyzer-guardrails.py` in `gate structure`):

- **Rule placement**: built-in properties/primitives/callables/spatial roles belong in `animatix-core` (extensions bridge via `ExtensionManifest`, never by depending on `animatix`); compiler-relevant static/type checks belong in `animatix-syntax` (`semantic_diagnostics` / `typecheck`); editor-only intelligence (completions, hover, quick-fixes, rename) belongs in `animatix-analyzer`.
- **Single diagnostic exit & typed codes**: emit analyzer diagnostic codes via `AnalyzerDiagnosticCode` (never raw `code: Some("...")` literals), and run parse-error line noise suppression and `LintConfig` filtering once through `diagnostics::filter_diagnostics` at the end of `queries.rs::compute_diagnostics`.
- **Completer containment**: keep `TokenKind` backward scanning inside `completer/context.rs` (and existing `spatial.rs`/`api.rs` helpers); candidate providers (`callables.rs`, `properties.rs`, `values.rs`, `snippets.rs`) consume `&CompletionContext` only.
- **Cross-file sync & regressions**: resolve workspace imports via `ModuleGraph::file_imports` (token fallback only on syntax errors, never raw line slicing), mutate `Backend::cached_workspace` in place in `animatix-lsp`, and add a minimal `crates/animatix-analyzer/tests/broken_corpus/` golden fixture whenever fixing parser-recovery or diagnostic bugs.

## Code Rules

- Every `#[allow(dead_code)]` needs an inline justification; remove truly dead code unless a concrete forward-looking reason exists.
- Never commit with `cargo check --workspace` errors; document pre-existing unrelated errors in the commit message.
- **`#[allow(unreachable_code)]` is banned.** It only appears when an early `return` made the rest dead — remove the return or delete the dead path.
- **Hot-path changes need a benchmark.** Per-frame render, scene-evaluation, or export-loop changes ship with `tools/quality/perf-bench.sh compare` output in the commit message. That compare is manual evidence, not a PR gate; when the 1-minute load exceeds `PERF_MAX_LOAD_RATIO × nproc` it exits 2 — fix the environment and rerun rather than loosening the threshold.
- **Debug instrumentation is additive or it does not land.** Probes must be env-gated (`ANIMATIX_DUMP_FRAMES`, `ANIMATIX_PROBE`) and must never change what the default build renders/encodes or how many threads it uses. Gating output is not enough: `std::time::Instant::now()` traps on `wasm32-unknown-unknown`, so an unconditional timer panics the web player — use `probe::timing_probe()` and treat a new `Instant::now()` in a wasm-reachable crate as a bug.
- **Pinned dependencies carry their reason.** Every git/rev pin names what it protects against and what would lift it and includes a boundary test where feasible. Renderer integration coverage lives in `crates/animatix-render/tests/integration.rs`.
- Keep maintenance scoped to the code and interfaces affected by the change. Before adding a helper, mapping, validator, or test fixture, look for the existing owner. Reuse it when callers need the same semantics.
- Extend the nearest regression test that can detect the fault. Cover another public entry point when it can fail independently. See [Test fixtures and structure](docs/contributing.md#test-fixtures-and-structure).
- Use names and assertions to express local behavior. Keep units, invariants, and platform constraints beside the code that needs them. Record cross-module design decisions in the relevant guide. Keep task-specific cleanup notes and evidence with the change.

### Never Silently Drop Values

- Property value drops log `tracing::warn!` or a comment; expression drops log `tracing::debug!` or a comment.
- Prefer `evaluate_expr` / `evaluate_expr_with_lookup_diagnostic` over matching `Expr` directly.
- Log an unrecognized or wrong-type value before skipping it, then keep the diagnostic path intact:

  ```rust
  match evaluate_expr_with_lookup_diagnostic(&prop.value, env, diagnostics, &subject) {
      Some(Value::Vec2([min, max])) => x_domain = [min, max],
      Some(v) => tracing::warn!("{}: 'x_domain' expects a (min, max) tuple, got {:?}", subject, v),
      None => {} // eval error already reported as a diagnostic
  }
  ```

- Intentional catch-all arms carry a comment, e.g. `_ => {} // Non-plot properties are handled by the general actor pipeline.`

## Anti-Bloat Rules (反膨胀铁律)

- **No downstream defensive duplication**: validate or sanitize once at the boundary (parse, don't validate); never repeat `is_finite()`, `clamp()`, or fallback defaults in downstream internal functions that receive already-validated data.
- **No new hand-written AST recursive walkers**: reuse `animatix_syntax::visit` instead of writing ad-hoc `match` recursion over AST nodes.
- **No pre-1.0 legacy/v1/compat dual-track shims**: break cleanly and delete superseded paths rather than keeping parallel compatibility layers.
- **Net-negative LOC bias & zero CI/quality meta-tests**: refactors should reduce total LOC, and do not add unit/meta-test suites for `tools/` CI or quality scripts.

## Code Style

- Runtime paths return `Result`; `RenderError` lives in `animatix-core`, re-exported as `animatix::renderer::error`.
- Test code may use `.unwrap()` / `.expect()`.
- Use `tracing` (`info!`, `debug!`, `warn!`, `error!`), not `println!`.
