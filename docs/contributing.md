# Development guide

For contribution scope and review expectations, start with [Contributing](../CONTRIBUTING.md).

## Build and run

The supported Linux development environment is pinned in `flake.lock`. With
[Nix](https://nixos.org/download/) and flakes enabled:

```sh
git clone https://github.com/j4ger/animatix.git
cd animatix
nix develop
cargo build --workspace
cargo run --bin animatix-gui -- web/content/scenes/first-move.amx
```

The default shell provides Rust, graphics/audio dependencies, FFmpeg, and `git-cliff`. Workspace builds need ALSA on Linux (for GUI
audio playback); a missing ALSA or FFmpeg `pkg-config` result usually means the
dev shell is not active. Optional `direnv` users can add `use flake` to a local
`.envrc` and run `direnv allow`.

```sh
cargo run --bin animatix -- check web/content/scenes/first-move.amx
cargo run --bin animatix -- storyboard web/content/scenes/first-move.amx -o storyboard.png
cargo run --bin animatix -- render web/content/scenes/first-move.amx --time 1.5 -o frame.png
cargo run --bin animatix -- render web/content/scenes/first-move.amx -o demo.gif
```

### Downloaded builds

[Releases](https://github.com/j4ger/animatix/releases) list the available artifacts.
For Linux x86-64, extract the archive ending in `-linux-gnu-video.tar.gz`
(`-source` is for rebuilding) and run `./bin/animatix doctor` or `./bin/animatix-gui`
directly — no Rust, Nix, or separate FFmpeg install is required. See the
[Linux packaging guide](../tools/release/native/linux/README.md) for host
graphics/audio requirements and `share/BUILD-METADATA.txt` inside the bundle for
its exact source commit.

### Start from a built-in template

| `animatix init --template` | Starting point |
|---|---|
| `minimal` (default) | A zero-import minimal scene demonstrating the core animation loop (`main.amx`) |
| `article` | An article companion layout with `article.md`, `shared/theme.amx`, `scenes/fig1_example.amx`, and `assets/` |
| `explainer` | A math and science explainer with an animated graph, formula, and responsive split layout (`main.amx`) |
| `code` | A synchronized code and state-diagram walkthrough (`main.amx`) |
| `narrated` | An 11-second project with bundled narration (`narration.mp3`, `narration.speech.json`) and synchronized captions (`main.amx`) |

Both `animatix init` and Studio's **New project…** menu create self-contained
projects that import built-in `std/*` modules (`std/layout`, `std/diagram`,
`std/media`, `std/fx`) directly instead of copying a local `layout.amx`. Legacy
template aliases (`math-explainer` → `explainer`, `metric-brief` /
`atmospheric-showcase` → `minimal`) remain accepted for compatibility.

Select a theme and appearance mode at init or render time with `--theme`
(`studio`, `paper`, `chalk`, `blueprint`) and `--appearance` (`dark`, `light`,
`auto`), and run `animatix eject` if you want to copy a `std/*` module into the
project for local customization:

```sh
animatix init --template explainer --theme blueprint --appearance light Lesson
animatix render image Lesson/main.amx --time 4 --theme paper --appearance dark -o frame.png
animatix storyboard Lesson/main.amx
animatix eject std/layout
```

Set `canvas: (720, 1280)` in `config` for portrait layouts (`explainer` reflows
into a stacked layout automatically) and verify framing with `storyboard`.

### Create a narrated project from a video-enabled package

From a folder outside the repository (on Windows, binaries have `.exe`):

```sh
animatix doctor
animatix init --template narrated "My Narrated Project"
animatix check "My Narrated Project/main.amx"
animatix-gui "My Narrated Project/main.amx"
animatix render video "My Narrated Project/main.amx" --hold 0 --output narrated.mp4
```

Keep `narration.mp3` and `narration.speech.json` beside `main.amx`
([recording and sharing](narration.md#record-in-the-native-workbench)). Run
`animatix-gui --doctor` to diagnose renderer, text shaping, FFmpeg sidecar
AAC/H.264 encoders, and preview audio output (a missing playback device does not
block export audio). Release builds verify extracted macOS and Windows ZIPs
against an 11-second narrated export ([native video proof](../tools/release/native/video-proof.sh)),
bundling pinned vcpkg `ffmpeg`/`ffprobe` sidecar binaries (static on macOS,
staged DLLs + static VC++ runtime on Windows).

### Video export

Default native CLI and GUI builds support MP4, WebM, MOV, PNG, WebP, and GIF
out of the box by invoking `ffmpeg` and `ffprobe` as CLI sidecars (no FFmpeg C
headers or `--features video` flag required at build time):

```sh
cargo build -p animatix-cli -p animatix-gui
cargo run -p animatix-cli -- render video web/content/scenes/first-move.amx --fps 30 --output demo.mp4
cargo run -p animatix-cli -- render gif web/content/scenes/first-move.amx --fps 15 --output demo.gif
```

### Incremental chapter export

Multi-scene compositions support incremental MP4 export (requires `ffmpeg` and
`ffprobe` on `PATH`):

```sh
animatix render video path/to/lesson.amx --incremental --output path/to/lesson.mp4
```

Verified chapter parts are cached under `.animatix-chapters/` (override with
`--cache-dir`; declare external inputs like host fonts with `--dependency PATH`).
Editing a scene rebuilds only affected chapters, neighboring transitions, and
carried-actor consumers, then muxes H.264 chapters with one continuous AAC audio
mix and scene navigation markers. Failed exports preserve the prior output.

## Repository files

Keep source, lockfiles, test inputs, and reviewed visual baselines in Git.
`web/tools/fixtures/` holds shared benchmark and text-parity inputs.
`cargo xtask baseline` stores user-created baselines under `snapshots/`. Put
temporary reports and render experiments under `target/` or harness temp dirs.

## Headless Linux rendering

`animatix render image`, `storyboard`, and `render video` prefer a hardware GPU
and fall back to Mesa lavapipe in `nix develop`. For a minimal runtime shell
without Rust or desktop tooling:

```sh
nix develop .#headless --command ./target/debug/animatix render image scene.amx -o preview.png
```

Use `animatix check` for non-rendering validation and `animatix doctor` for
GPU/encoder preflight. See the [Linux distribution guide](../tools/release/native/linux/README.md)
for portable packages.

## Validate a change

`tools/ci/ci.sh` owns all project gates and CI job matrices — add new checks
there instead of ad-hoc workflow commands.

```sh
tools/ci/preflight.sh                      # fast (<5s), zero-Nix local preflight
git config core.hooksPath .githooks        # optional: run preflight on every git push
tools/ci/ci.sh gates                       # gates and their required shells
tools/ci/ci.sh shell web-build             # shell for a particular gate (all web/wasm CI gates use .#web-ci)
tools/ci/ci.sh gate fmt lint check test    # inside the default dev shell
bash tools/docs/check-docs.sh              # standalone documentation checks
```

Run formatting and affected gates before committing; a single-crate check does
not cover GUI, analyzer, LSP, or wasm. `feature-contracts` verifies the minimal
engine compiles without optional features or GPU/retired deps and that default
CLI/GUI exclude `rsmpeg` (video uses the FFmpeg CLI sidecar). `default-native-build` links the default CLI and GUI.

| Change | Additional validation |
| --- | --- |
| Syntax or highlighting | Test shared tokenizer/parser ranges across GUI, web UTF-16 offsets, and LSP multiline tokens. |
| Runtime, layout or rendering | Render representative frames and review a storyboard; run render and example gates. |
| Public engine API, benches or examples | Run `lint` and `examples` alongside `check`. |
| Demo or site scene | Run `check`, `storyboard`, `audit`, and baselines; see [scene audit](audit.md). |
| Site playback or fallback UI | Run `site-build` and `web-site-smoke` (`SMOKE_DEPTH=deep` for shared page changes). |
| Hot path | Record `tools/quality/perf-bench.sh compare` evidence (manual, not a PR gate; see [performance evaluation](performance_evaluation.md)). |
| Documentation | `doc-links` runs `tools/docs/check-docs.sh`; `doc` validates Rustdoc and generated property tables. |

Public examples live in `web/content/scenes/` with Playground entries; keep
focused regression fixtures beside their tests and actionable gaps in
`docs/roadmap.md`. Embedded looping scenes must hold a useful final frame. See
[Web development & smoke contracts](../web/README.md) for SDK and site smoke journeys.

### CI selection and test execution

`tools/ci/ci.sh` plans selective PR runs from workspace path dependencies
(conservative: unknown inputs, manifests, lockfiles, and release/reusable calls
run the full matrix). Main pushes use selective mode only after an Actions API
proof finds a first-parent ancestor that passed the full matrix, classifying the
net diff from that ancestor; main always retains Web Build. `target/ci/plan.json`
and `target/ci/main-baseline.json` record plan decisions; set
`ANIMATIX_CI_SELECTION=shadow` to run the full matrix while logging selection.
Inspect a plan with `tools/ci/ci.sh plan --event pull_request --base <sha> --head <sha>`.
**Docs & Policy** (`doc-links`, `ci-policy-tests`, `structure`, `workflows`,
`content-sync`) runs with `shell=none` (no Nix or Rust restore).

The `test` gate builds the workspace once and runs Cargo/libtest harnesses
(engine and renderer serial; others up to 2 CPU workers with 1 libtest thread;
`ANIMATIX_REQUIRE_GPU=1` for renderer checks) plus workspace doctests, logging
inventories under `target/ci/workspace-tests/`. Engine integration suites live
as modules inside `tests/engine_contracts.rs` (`autotests = false`), sharing one
process-wide font database (e.g. `cargo test -p animatix --test engine_contracts ir_tests::test_name`).
One-off linker/Nextest/CI-topology experiments are retired (archived in git history).

### Property metadata and generated reference

`PROPERTY_DESCRIPTORS` declares `AuthoredTypeHint` only when the authoring type
differs from `PropertyValueKind`; syntax derives its types from those descriptors
and serialized `PropertyId` rows are append-only. Regenerate `docs/properties.md`
tables with `cargo xtask sync-docs --write` and
verify with `--check`.

### Interface catalogs

GUI embeds Fluent catalogs from `crates/animatix-i18n/locales`; Astro and the
standalone player share `web/embed/src/locales`. Use stable IDs, pass authored
names/timecodes/positions as values, and keep canonical English on compiler
diagnostics. `npm --prefix web/app test` (part of `site-build`) validates catalog
syntax and parity; `python3 tools/quality/localization-audit.py` scans for
unlocalized display literals.

| Surface | Translate at display | Preserve as source or detail |
| --- | --- | --- |
| Parser diagnostics | Expected/found wording, grammar labels, rule explanations | AMX tokens, authored names, coordinates, canonical CLI/LSP diagnostic |
| File and export | Action messages, format controls, progress and failure summaries | Paths, format names, numeric timecodes, backend/OS errors |
| Narration | Recording/history controls, alignment, binding instructions, worker summaries | Script text, voice IDs, subprocess stderr, provider responses |
| Site and standalone player | Navigation, controls, playback errors | AMX examples, URLs, SDK event data, unclassified legacy errors |

### Environment boundaries

Enter each shell from a clean terminal (not a nested dev shell or active direnv)
so `PATH` keeps the right Rust toolchain first:

| Environment | Purpose |
| --- | --- |
| `nix develop` | Native Linux gates and site assembly |
| `nix develop .#web-build` | Lighter local shell for manual `wasm32` / `wasm-opt` builds |
| `nix develop .#web-ci` | All web/wasm CI gates (`wasm-check`, `web-build`, Web SDK builds, and smoke/parity tests) |
| `nix develop .#dist-driver` | Docker Linux distribution build (requires host Docker daemon) |
| Native macOS/Windows toolchains | OS-specific eparts and distribution gates |

### Test fixtures and structure

Engine unit tests share `crate::test_support::build` (`build_output`,
`build_timeline`, `build_clean`); GUI store fixtures live in
`crate::app::test_support`. The `structure` gate enforces the
[normative ECS structure contract](ecs.md#7-structure-gate) — treat allowlists
as ratchets (split oversized code and delete its row, never raise limits).

- **Unit test directories:** keep single test files below the 1400-line soft
  watermark (and never append to a file over 1200 lines). Convert monolithic
  unit tests into `<module>/tests/mod.rs` (declaration-only, ≤ 100 lines) with
  shared fixtures in `helpers.rs` and domain-focused submodules (~300–600 lines
  each).
- **Integration test harnesses:** crates consolidate integration suites behind a
  single `autotests = false` harness in `Cargo.toml` (for example,
  `tests/engine_contracts.rs`) to avoid redundant link overhead and share
  process-wide font/runtime caches.

## Find the right code

See [Architecture](architecture.md) for crate boundaries and [ECS](ecs.md) for
runtime storage invariants.

| Area | Source |
| --- | --- |
| Core contracts and built-ins | `crates/animatix-core/src/` |
| CLI | `crates/animatix-cli/src/main.rs` |
| Parser, AST and typing | `crates/animatix-syntax/src/` |
| Text shaping, math and code highlighting | `crates/animatix-text/src/` |
| Build and evaluation | `crates/animatix/src/timeline/` |
| Rendering and encoders | `crates/animatix-render/src/` |
| GUI shell and panels | `crates/animatix-gui/src/app/` |
| Themed egui widgets | `crates/eparts/src/` |
| WebAssembly player bindings | `crates/animatix-web/src/` |
| Narration pipeline | `crates/animatix-narration/src/` |
| Localization catalogs | `crates/animatix-i18n/src/` |
| Language intelligence | `crates/animatix-analyzer/src/` |
| LSP adapter | `crates/animatix-lsp/src/` |
| Workspace automation (`xtask`) | `tools/xtask/src/` |

### GUI contract

The [GUI workbench](gui-workbench.md) is code-first: source edits rebuild the
scene, while preview selection, timeline review, and Inspector are read-only.
File watchers rebuild on changes to imports, media, transcripts, or fonts;
export verifies file versions directly and blocks stale builds. Keep source,
derived build state, and workspace view state separate.

### Analyzer and LSP

`animatix-analyzer` provides I/O-free language intelligence to GUI and LSP using
`parse_source_complete` (reuse its token stream rather than re-tokenizing).
Build the stdio server with `cargo build -p animatix-lsp` and point your
editor's LSP client at `target/debug/animatix-lsp` for `.amx` files.

When changing language syntax, built-ins, or diagnostics, check these four items:

1. **Metadata**: declare new built-in primitives, properties, or callables in `animatix-core` (sync tests in `animatix-analyzer` verify coverage).
2. **Semantics & types**: add compiler-relevant checks in `animatix-syntax` (`semantic_diagnostics` / `typecheck`), and register any new analyzer-only code in `AnalyzerDiagnosticCode`.
3. **Editor surface**: keep `TokenKind` context scanning inside `completer/context.rs` (`tools/quality/analyzer-guardrails.py` enforces this in `gate structure`) and update hover/completions as needed.
4. **Regression fixture**: when fixing parser-recovery or diagnostic noise bugs, add a minimal `.amx` + `.expected.json` pair under `crates/animatix-analyzer/tests/broken_corpus/`.

## Web distribution

The web player, unified Wasm bundle (`animatix_web_bg.<build_id>.wasm`), and
external font pack (`fonts/<face>.<sha>.gz` from `web/fonts`) ship together in
`web/runtime/` (absent from a clean checkout) with `runtime-manifest.json`.

```sh
nix develop .#web-ci --command tools/ci/ci.sh gate web-build web-sdk-integrity web-transactions
```

Always stage or ship the complete SDK package together. See
[Web development](../web/README.md) for SDK and site workflows.

## Commits and releases

Use ordinary `git commit` after staging only intended changes.
[Conventional Commits](https://www.conventionalcommits.org/) are recommended,
not required.

### Prepare a versioned release

Each versioned release uses a committed `docs/releases/<version>.md` file as its
canonical publication text. Write for users: changes, compatibility,
limitations, and any migration steps — do not dump a raw commit log. `CHANGELOG.md`,
if maintained, is an optional overview rather than the release source of truth.
Choose the version and tag explicitly on clean `main`; never infer a bump from
commit messages.

```sh
# 1. Optional git-cliff draft (inside nix develop; add --base-tag v<prev> if needed).
#    Does not choose a version, commit, tag, or publish.
python3 tools/release/release.py draft 0.1.0 --output /tmp/animatix-v0.1.0-draft.md
# 2. Review and rewrite for users, then save as docs/releases/v0.1.0.md.
# 3. Bump workspace version only if it differs from the chosen version:
tools/release/bump-version.sh 0.1.0
# 4. Run validation gates (including meta-version), then commit:
git add Cargo.toml Cargo.lock docs/releases/v0.1.0.md
git commit -m "Prepare release v0.1.0"
```

Without `--base-tag`, `draft` starts after the nearest reachable SemVer tag
(nightly and Cloudflare deployment tags are never release boundaries). After
reviewing the commit and obtaining authorization, tag and publish:

```sh
git tag -a v0.1.0 <exact-reviewed-commit> -F docs/releases/v0.1.0.md
python3 tools/release/release.py resolve v0.1.0
# Only when authorized:
git push origin main
git push origin v0.1.0
```

- **Tag & publish separation:** Pushing a tag runs the versioned release
  workflow. Manual dispatch builds an existing tag with `publish: false` by
  default. Publication runs `gh release create --verify-tag` only after
  verifying the remote tag; existing releases are never edited or overwritten
  (duplicate attempts fail).
- **Nightly & Native Video Proof:** The scheduled/manual nightly workflow
  replaces the rolling `nightly` Linux video prerelease (skipping unchanged
  `main`). Release runs full Windows and macOS video acceptance; run the
  **Native Video Proof** workflow on `main` with `ffmpeg_only: true` to warm
  vcpkg binary caches before tagging (verify cache hits with
  `require_ffmpeg_cache: true`).
- See the [Linux packaging guide](../tools/release/native/linux/README.md) for
  binary/source archive identity and rebuild steps.

## Engine change checklists

### Adding a new expression semantic

Every new expression form must be wired in **all** of these places (visitor
recursion and lowering parity are silent if missed):

1. **AST variant** — `crates/animatix-syntax/src/ast/` (`Expr` enum + `references_ident`).
2. **Parser** — `crates/animatix-syntax/src/parser/expr.rs`.
3. **Static typechecking** — `crates/animatix-syntax/src/typecheck/` (`expr.rs` + `typed_program.rs`).
4. **Arena HIR & lowering** — `crates/animatix/src/timeline/compiler/hir.rs` (`HirExpr`/`HirStmt`) and `crates/animatix/src/timeline/compiler/lower/` (`expr.rs`, `stmt.rs`, `builtins.rs`).
5. **HIR optimization passes** — `crates/animatix/src/timeline/compiler/opt/` (`mod.rs` substitution, `inline.rs`, `unroll.rs`, `fold.rs`, `cse.rs`).
6. **Dual-rail VM codegen & execution** — `crates/animatix/src/timeline/vm/` (`isa.rs`, `codegen.rs`, `exec_scalar.rs`, `exec_batch4.rs`, `exec_full.rs`).
7. **Round-trip & tests** — `crates/animatix/src/timeline/value_parser.rs` (`value_to_expr`) and VM/compiler unit tests (`crates/animatix/src/timeline/vm/tests.rs`).

Precedents: `LetChain` (13 touch points), `PropRef` (9), `MakeList` (7).

### Adding an ECS component

Follow the normative 7-step checklist in [ECS §6 Adding a component](ecs.md#6-adding-a-component)
(component type, `RequiredStore`/`ComponentStore` registration, `EntityRef`/`EntityMut`
accessors, removing old tables, snapshot/carry round-trip, tests, and doc updates).
Label-keyed resources instead of components must document why in `docs/ecs.md` §2.3.
