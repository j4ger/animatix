# Exploratory Extension Experiments: Offline HTML and Vertical Skills (2026-12-10)

This page records WP-4: two post-benchmark experiments that test extension
directions without changing production Rust crates or expanding the public CLI.
The first bundles the web player into one offline HTML file. The second asks
whether vertical companion skills or an `animatix skill install` command would
improve authoring outcomes beyond the measured baselines.

All measurements below came from commands run in this worktree at base
`b735d26109045ddbd73c50f2426985dada1f0e86`. The exploratory scripts and
browser artifacts lived only under `/tmp/animatix-html-exp/` and were removed
after measurement. No production file is changed by this experiment.

## Decision summary

| Area | Verdict | Reason |
| --- | --- | --- |
| Offline single-file HTML delivery | **Defer** | The core mechanism works on `file://` and loopback HTTP with WebGPU and WebGL2, but a useful product needs font subsetting, a size budget, fixed-time fidelity checks, asset and licensing coverage, and a working native-storyboard comparison. |
| Vertical companion skill packages | **Defer separate packages; Adopt targeted reference cards and engine/audit fixes** | The existing 18-file skill tree already routes by scene type. The measured failures are semantic narrative and visual defects, not missing entry points. Deepen the existing on-demand references and fix the most repeated audit gaps first. |
| `animatix skill install` | **Drop for this cycle** | The packaged-skill E2E already proved that copying the 18-file tree works out of repo. A ninth public command expands the frozen surface and does not address authoring quality. |
| Actionable hint for `actor.opacity-never-positive` | **Adopt** | It is the one non-actionable rule among 12 surfaced repair findings and directly explains the 66.67% actionability result. |
| A traced rerun of the 54,739-token run | **Adopt** | The baseline records only the token total. The brief-versus-receipt explanation is a strong inference, not a measured command trace. |

## Measured environment

- Nix `2.35.6`, Linux `7.3.7-xanmod1`, Chromium `146.0.7680.164`.
- The web build ran with `nix develop .#web-ci --command tools/ci/ci.sh gate
  web-build` and passed. The native CLI built with
  `nix develop --command cargo build --bin animatix` and passed.
- The SDK manifest reports build ID
  `eeabb55c47d578e77fde2506f3ad2f21baa604f9144c267cac54f95206d5e890`,
  source commit `b735d26109045ddbd73c50f2426985dada1f0e86`,
  `source_dirty: false`, and render backends `webgpu` and `webgl2`.
- The browser harness used the repository's `web-smoke-launch.mjs` launcher:
  Xvfb, `--headless=new`, SwiftShader WebGPU flags, and a fresh Chromium
  profile per run.
- The SDK size report read the generated runtime manifest. It reported primary
  Wasm `8,847,189` bytes raw and `3,404,457` bytes gzip; font gzip `2,740,964`
  bytes; total SDK `16,571,088` bytes, all below their current budgets.

## Experiment 1: Offline single-file HTML delivery

### Runtime inventory

The generated runtime contains one entry JavaScript file, one Wasm module, one
player script, and a 12-face font pack. The base64 columns show the cost of
putting each asset directly in an HTML data payload.

| Component | Raw bytes | Gzip bytes | Base64 of raw | Base64 of gzip |
| --- | ---: | ---: | ---: | ---: |
| `amx-player.js` | 94,448 | 28,431 | 125,932 | 37,908 |
| `animatix_web.<build_id>.js` | 74,058 | 19,303 | 98,744 | 25,740 |
| `animatix_web_bg.<build_id>.wasm` | 8,847,189 | 3,404,457 | 11,796,252 | 4,539,276 |

The font pack has 12 faces totaling `4,467,744` raw bytes and `2,740,964`
gzip bytes. The generated font directory including licenses and its README is
`2,770,839` bytes.

| Face | Raw bytes | Gzip bytes |
| --- | ---: | ---: |
| `OpenSans-Regular.ttf` | 217,360 | 113,932 |
| `OpenSans-Bold.ttf` | 224,592 | 116,595 |
| `OpenSans-Italic.ttf` | 212,896 | 111,866 |
| `OpenSans-BoldItalic.ttf` | 213,292 | 111,764 |
| `OpenSans-Variable.ttf` | 532,636 | 346,148 |
| `OpenSans-Italic-Variable.ttf` | 583,992 | 390,521 |
| `NotoSansSC-Common.ttf` | 1,124,920 | 728,122 |
| `FiraMath-Regular.otf` | 179,840 | 119,448 |
| `DejaVuSansMono.ttf` | 340,712 | 201,835 |
| `DejaVuSansMono-Bold.ttf` | 331,992 | 199,402 |
| `DejaVuSansMono-Oblique.ttf` | 251,932 | 149,989 |
| `DejaVuSansMono-BoldOblique.ttf` | 253,580 | 151,342 |

The manifest fallbacks are Open Sans Regular, Noto Sans SC, and Fira Math. The
Web SDK deliberately ships all runtime capabilities in one Wasm module, so the
Wasm payload dominates every bundle variant.

### Prototype bundler

The prototype embedded the scene source, `amx-player.js`, the versioned entry
JavaScript, the Wasm module, and a reduced runtime manifest. It installed a
fetch shim for a sentinel manifest URL and the inlined Wasm and font URLs,
converted the entry JavaScript and the player script to Blob URLs before
dynamic import, and passed the scene source as a Blob URL to `<amx-player>`.
The raw variants used direct base64. The gzip variants base64-encoded gzip
bytes and decoded them in the page with
`new Blob(bytes).stream().pipeThrough(new DecompressionStream("gzip"))`.

The scene was `benchmarks/repair-rounds/scenes/01_flow_pipeline.amx`. Font
variant A embedded no faces, B embedded only `OpenSans-Regular.ttf` as the
single fallback, and C embedded all 12 faces. Both HTML columns below are
plain HTML files containing base64. The gzip column means the embedded assets
were gzip-compressed before base64; the HTML itself was not gzip-encoded.

| Variant | Font content | HTML, raw assets | HTML, gzip assets | Gzip-payload increase over A |
| --- | --- | ---: | ---: | ---: |
| A | none | 12,028,798 | 4,806,236 | - |
| B | Open Sans Regular | 12,320,033 | 4,959,567 | 153,331 |
| C | all 12 faces | 18,054,984 | 8,530,050 | 3,723,814 |

Even the smallest gzip-payload bundle is 4.96 MB, and the full-font bundle is
8.53 MB. A raw-Wasm bundle starts above 12 MB because the base64 Wasm alone is
11.80 MB.

### Browser loading and rendering

The bundles were opened from `file://` and from a loopback
`http://127.0.0.1` server. The `file://` case exercised the fetch shim,
`DecompressionStream("gzip")`, Blob module import, `WebAssembly` compilation
and instantiation, and rendering without an HTTP server. The loopback case
also rendered. Forcing WebGL2 through the player's backend query parameter
rendered successfully with the same bundle.

Variant A failed before rendering in both raw and gzip runs, exactly at the
missing font:

```text
Scene error: Text compilation failed: Failed to load font 'Open Sans' (weight=700, style=normal) for fast path
```

Variant B rendered because the font matcher accepted the single regular face
for the scene's bold requests; that is a substitute, not a correct bold face.
Variant C rendered with the full face set. Canvas bounds were 741 by 417 CSS
pixels, the screenshot including the stage padding was 780 by 441 pixels, and
the canvas area was 308,997 pixels. The B and C screenshots contained
36,133-37,485 non-dominant pixels, so the canvases were visibly nonblank rather
than an empty background.

The timing table is in milliseconds from the page's `performance.now()` origin.
`Wasm fetch` is the interval observed by the fetch shim; its span is in
parentheses. `compileStreaming` and `instantiate` are per-call durations.
`amxready` is the player's scene-ready event, not a browser paint timestamp.
The final column is the probe's first observation after two
`requestAnimationFrame` callbacks; it is an observation upper bound and not a
Paint Timing API entry.

| Bundle / transport / backend | DOMContentLoaded | load | Wasm fetch window (span) | compileStreaming | instantiate | amxready | two-RAF observation |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| B gzip / `file://` / WebGPU | 83.1 | 84.1 | 123.8-197.4 (73.6) | 20.6 | 2.4 | 784.6 | 786.7 |
| C gzip / `file://` / WebGPU | 132.2 | 133.5 | 187.1-260.8 (73.7) | 22.1 | 2.3 | 838.0 | 1,475.3 |
| B gzip / `file://` / WebGL2 | 87.4 | 88.8 | 131.9-223.1 (91.2) | 26.0 | 2.8 | 940.5 | 949.0 |
| B gzip / HTTP / WebGPU | 89.7 | 90.5 | 129.0-200.9 (71.9) | 21.0 | 2.2 | 796.5 | 1,422.9 |

Other successful runs produced `amxready` times of 884.8 ms for raw B on
`file://`, 946.0 ms for raw C on `file://`, and 865.9 ms for gzip C over
loopback HTTP. The two-RAF number rose to 1,475.3 ms on the C file run even
though `amxready` was 838.0 ms; the CDP sampling delay after the event is
large enough that the final number must not be presented as time-to-first-paint.

A separate fixed-time check paused and seeked the B and C bundles to scene time
3.0 s before capture. The two 780-by-441 screenshots differed on 4,475 of
308,997 canvas pixels (1.45%) by more than 8 levels in one RGB channel, and
3,899 pixels (1.26%) by more than 32 levels; the maximum channel delta was 228.
That is evidence of a real fidelity gap from the one-face bundle. It is
consistent with bold text falling back to the regular face, but the probe
measured pixels, not glyph selection.

### Native storyboard comparison

The comparison against `animatix storyboard --interactive` could not be
completed. The command exited 1 before writing HTML:

```text
indirect-validation error: ComputePipeline(Internal("The selected version doesn't support Features(BUFFER_STORAGE | COMPUTE_SHADER | DYNAMIC_ARRAY_SIZE)"))
Error: Failed to create device on NVIDIA GeForce RTX 4060 Laptop GPU/PCIe/SSE2: Parent device is lost
```

An Xvfb/OpenGL attempt reproduced the device failure. A lavapipe attempt could
not load its Vulkan driver because the Nix environment mixed a newer LLVM with
an older glibc: `libm.so.6: version 'GLIBC_2.44' not found`, followed by
`vkCreateInstance: Found no drivers!`. No storyboard HTML size is reported
here because none was produced; inferring one from the template would be
fabricated evidence.

### Feature-trimming implications

The current web build is intentionally one unified Wasm module. Its feature
switches do not provide a scene-dependent slim bundle:

| Capability | Current switch | Implication for a single-file product |
| --- | --- | --- |
| Bundled fonts | `animatix-text` feature off for web; external font pack | The web player fetches the pack at runtime. A single file must decide which faces to embed; there is no tree-shaking of unneeded faces. |
| Image decoding | `animatix-web/image-decode` default-on | Disabling it removes `Image` support and would require a separate capability contract and tests. |
| SVG assets | `animatix-web/svg` default-on | Disabling it removes SVG asset loading and the SVG import path. |
| Raster encoding | `animatix-web/raster-encode` default-on | The player itself does not expose export, but the unified build still includes this capability. A playback-only build would need a deliberate second profile. |
| `Math`, `Code`, `Space3D` | No independent Cargo feature | They are compiled into the engine. Trimming any one needs new feature design, capability reporting, and regression coverage, not a command-line flag. |
| Perf tracing | Disabled in the web dependency graph via `default-features = false` | The Wasm build already avoids `std::time::Instant` paths; this is not the size lever. |

The full-font bundle is 8.53 MB with gzip assets. A useful English-only
bundle could be smaller, but only after font subsetting and a
bold/italic/Code coverage check; the single regular face is not enough for
faithful typography. A bundle that also supports CJK, Math, Code, images, and
SVG needs an explicit capability decision and a larger size budget.

### Verdict: Defer

Adopt would be premature, and Drop would discard a mechanism that already
works offline. Defer until these prerequisites are met:

1. Add font subsetting and a coverage test. At minimum, cover regular, bold,
   italic, a Math face, a monospace face, and a declared CJK policy. Measure the
   fixed-time pixel difference against the full pack.
2. Set a transfer-size budget and default to gzip-asset payloads. Decide
   whether 5 MB, 8.5 MB, or a scene-dependent range is acceptable, and record
   the browser decompression and memory cost.
3. Extend the bundler to images, SVG, Math, Code, and any supported video or
   audio asset. The experiment covered one English 2D scene only.
4. Embed license and third-party notices. The runtime pack carries font
   licenses, `LICENSE`, `THIRD-PARTY-NOTICES.txt`, and an SBOM; a distributable
   single file needs an explicit notice strategy.
5. Validate Blob-created module imports under a restrictive CSP and document
   the browser support matrix for `DecompressionStream` and offline module
   loading.
6. Complete the native `storyboard --interactive` size comparison on a working
   GPU host. The product decision should not be made from the web bundle alone.

If those prerequisites pass, the likely product shape is a tested exporter
that emits a gzip-payload HTML file, not a raw-base64 debug bundle.

## Experiment 2: Vertical companion skills and a skill installer

### What the committed baselines measured

The ordinary-model floor contains eight authoring runs across three models and
five task types. `firstPassUsable` requires the narrative gate, deep audit, and
an independent visual review to pass; a skipped review is not a pass. See
[the ordinary-model-floor baseline](../../benchmarks/ordinary-model-floor/BASELINE.md)
and [its task definitions](../../benchmarks/ordinary-model-floor/TASKS.md).

| Model | Runs | First-pass usable | Mean rounds | Tokens |
| --- | ---: | ---: | ---: | ---: |
| `codex-local` | 5 | 2 | 3.60 | 5,800 |
| `hydrogen-flash` | 2 | 2 | 2.50 | 1,260 |
| `hydrogen-flash-lite` | 1 | 0 | 3.00 | 54,739 |
| Total | 8 | 4 | 26 total rounds | 61,799 |

Task outcomes are sharply polarized: `01_flow_2d` passed 2 of 2, the same
count as `03_data_chart`; `02_math_derivation` passed 0 of 2,
`04_mechanism_3d` passed 0 of 1, and `05_multi_scene_transition` passed 0 of 1.
The deep audit passed all eight runs. The four failures are therefore not build
or structural-audit failures; they are `narrative_incomplete` and failed visual
reviews. This is the central result: a green audit is not evidence of a
visually or narratively usable scene.

The repair-rounds baseline contains 12 deterministic cases across nine defect
classes. See [the repair-rounds baseline](../../benchmarks/repair-rounds/BASELINE.md).
Its aggregate metrics were:

| Metric | Value |
| --- | ---: |
| Total cases | 12 |
| First-round exposure rate | 91.67% |
| Late discovery rate | 0.00% |
| Rule actionability rate | 66.67% |
| Message-derived repairs | 3 |
| Convergence rate | 91.67% |
| Mean convergence rounds | 2.0909 |
| Maximum rounds | 3 |
| Total brief bytes | 44,320 |
| Total estimated tokens | 12,029 |
| Mean brief bytes per case | 3,693.33 |
| Mean estimated tokens per case | 1,002.42 |

### Why the task clusters split the way they did

`01_flow_2d` and `03_data_chart` have bounded, enumerable visual contracts:
three labeled stages with directional connectors, or a chart with labeled axes
and values. The skill templates encode those shapes, and the review can check
their presence directly. Both models could satisfy the contract within the
round budget.

`02_math_derivation` failed both times. The recorded failures were AsciiMath
authoring errors: the `{h->0}` notation and raw LaTeX backslashes reached the
text layer instead of producing the intended limit expression. Animatix uses
AsciiMath and preserves backslashes in ordinary strings; a model that treats
the field as LaTeX can produce a syntactically accepted but visually wrong
formula. The existing math template and reference materials do not make the
LaTeX-versus-AsciiMath boundary prominent enough, and the engine does not
currently reject the most common LaTeX-looking commands or unbalanced brace
groups before rendering.

`04_mechanism_3d` failed on caption collision, wheel z-fighting, and a
stick/bucket piercing. These are depth and swept-geometry problems. The
existing geometry reference explains model axes, camera depth, and protected
marks, but a 3D scene needs a specific check for z separation, camera-mounted
captions, and parts that pass through each other during motion. A flat pixel
audit can notice some collisions but cannot reliably prove depth ordering or a
transient piercing.

`05_multi_scene_transition` failed on a cross-dissolve headline overlap and an
anchor crosshair overlap. The resting frame can look correct while the middle
of the timed overlap has both scenes' text or shared anchors in the same
place. The current audit checks the transition as a composition, not as a
bounds-intersection problem at the overlap midpoint.

The common lesson is that the models can follow a template's structure but
miss semantic constraints that are not visible in the final resting frame.
That argues for engine and audit checks plus focused reference cards, not for
more top-level skill packages.

### The 54,739-token outlier

The `hydrogen-flash-lite` run used 54,739 tokens, 88.6% of the 61,799 tokens
across all eight ordinary-floor runs. It took three rounds and still failed.
The baseline records only the total; it does not retain a command trace, and
the per-run result files under `/tmp/omf-run/` are no longer present.

The strongest available inference is that the run read the full audit
`receipt.json` instead of consuming only `--brief` stdout. A receipt carries
the complete run record, anchors, candidates, paths, and round data; the
repair-rounds measurement shows that even normalized briefs range from 1,046
bytes (318 estimated tokens) to 19,110 bytes (4,864 estimated tokens) for
ordinary cases. A full receipt can be much larger than the brief, and reading
it repeatedly across three rounds is consistent with a two-order-of-magnitude
token jump. This is not proven attribution: the baseline has no per-run command
log.

A traced rerun should record every file read and every command's stdout and
stderr, then compare total tokens with a run that is explicitly told to use
only `--brief`. Until that exists, the correct claim is the measured total and
the likely mechanism, not a causal assertion.

### Repair actionability and the missing opacity fix

Eight of 12 surfaced findings had an actionable structured fix, for 66.67%.
The one non-converged case, `opacity_never_positive_06`, exposed
`actor.opacity-never-positive` in round 1, had zero actionable fixes, and
failed after one round. Its brief was 1,046 bytes (318 estimated tokens). The
engine rule `rule_opacity_never_positive` in
`crates/animatix-cli/src/review/rules/structural.rs` constructs the issue with
`fix_hint: None`; the rule detects the defect but does not tell the repair loop
which of the legal remedies to apply.

This is a high-leverage fix: add a structured hint that names either an
entrance (`fade_in`, `wipe_in`, `draw_in`, or `reveal_in`) or an explicit
opacity assignment, and add a regression case that consumes that hint. It would
not by itself guarantee convergence, but it would remove the only known
non-actionable finding class and make the 66.67% result meaningful rather than
an artifact of a missing `fix` object.

The `overlap_undeclared_03` case showed the opposite cost shape: 19,110 brief
bytes (4,864 estimated tokens) over three rounds, with candidate anchors
requested. The finding was actionable and converged. Candidate noise is not
free; the repair profile should request only the candidates needed by the
current rule rather than enabling them for every scene.

### What the packaged-skill acceptance run adds

The [packaged skill E2E acceptance](2026-12-skill-e2e-acceptance.md) put the
18-file skill tree outside the repository and ran the scene, component,
rollback, and repair-cap paths. Audit, `verify_frames`, rollback, and the
two-round cap worked. Visual review and blind review still split from audit:
`cache_flow.png` passed with notes about a blank opening, a
connector-before-reveal moment, a vertical mismatch, and a linear-path
narrative mismatch, while `caller.png` failed visual and blind review because
a connector crossed the `Synced` text and the inner status dot stayed green.
The audit did not catch the `caller` defects.

This supports keeping audit, narrative review, and visual/blind review as
separate gates. A skill package cannot replace a review that looks at the
actual paint.

### Vertical companion skills: Defer packages, adopt deeper references

The scene skill already routes by scene type and opens six references on
demand: components, geometry and clearance, layout and data QA, colors, engine
essentials, and the acceptance card. The failures above map to specific gaps in
those references, not to a missing top-level router:

- Add a math-notation card with the AsciiMath/LaTeX boundary, unbalanced-brace
  examples, a worked derivative or limit, and the exact diagnostic to expect
  for a rejected command.
- Add a 3D depth-and-clearance card with z-separation guidance, camera-mounted
  caption rules, a swept-volume checklist for moving parts, and a fixed-time
  inspection procedure for z-fighting.
- Add a transition-overlap card showing how to sample the middle of a
  cross-dissolve and check outgoing and incoming text, anchors, and crosshairs
  as intersecting bounds.
- Extend the acceptance card with the measured failure signatures: audit green
  but narrative red, resting frame clean but overlap midpoint dirty, and bold
  text substituted by a regular face.

Separate vertical skill packages should remain deferred. The same 18-file tree
already serves the ordinary-model floor and the out-of-repo E2E, and splitting
Math, 3D, and transitions into new packages would duplicate the router, create
drift between copies, and increase the context the model must load. The
measured failures cross skill boundaries: a 3D caption collision is both a
layout and a depth problem, and a transition overlap is both a scene
composition and an audit problem. Fixing those in the shared references and
engine is more likely to help than multiplying entry points.

The engine and audit fixes should come before a package split:

1. Math validation: diagnose LaTeX-looking commands and unbalanced braces,
   point to the AsciiMath spelling, and keep string-literal semantics intact.
   Add parser and render regression tests for the rejected and accepted forms.
2. Transition overlap audit: sample both sides of a timed overlap, compute text
   and anchor bounds, and report an intersection when the mid-transition frame
   obscures a headline or a shared anchor. Keep the rule opt-in for review if
   false positives are high.
3. 3D clearance audit: check depth separation and caption placement in model
   space where possible; use projected bounds for a swept-volume warning. A
   pixel-only rule is not enough to prove z-fighting.
4. Opacity repair hint: make `actor.opacity-never-positive` actionable as
   described above.

Success should be measured with the same ordinary-floor tasks and repair
baseline: higher `firstPassUsable`, higher rule actionability, no regression in
first-round exposure or convergence, and no token growth. A reference card is
only justified if those measures move; a separate package is justified only if
the shared references measurably fail.

### `animatix skill install`: Drop for this cycle

The current public CLI has eight commands: `init`, `doctor`, `fmt`, `check`,
`audit`, `storyboard`, `render`, and `narration`. Adding `skill install` would
make it nine and would require help text, completions, documentation, policy
tests, and a release story for the packaged tree.

The E2E already demonstrated the low-tech alternative: copy the 18-file
`.agents/skills/` tree and the binary into an isolated directory; the copied
tree matched the repository byte for byte and the scene and component
workflows ran. That is enough for agent harnesses today. Document the copy or
tarball workflow instead of adding a command. If installation later proves to
be a real failure point, a separate `animatix-skill` binary or a release
installer keeps the eight-command authoring surface intact.

## Follow-up order

1. Add the opacity repair hint and its regression case; rerun repair-rounds.
2. Add Math brace/LaTeX validation and transition-overlap audit rules behind
   tests; rerun the ordinary-model floor with a trace-enabled harness.
3. Add the three reference cards and update the acceptance card; measure
   whether the same models improve without changing the task set.
4. Build a font-subset and asset-inclusive offline bundler only after the
   product owner accepts a transfer-size and fidelity budget.
5. Retry the native `storyboard --interactive` comparison on a host whose GPU
   stack can create the device; record its HTML size and first-frame behavior
   in a follow-up note.

## Limitations

- The browser timings are local single-run observations under SwiftShader and
  Xvfb, not a distribution or mobile measurement. `amxready` is not a paint
  timestamp, and the two-RAF samples are too noisy to call first paint.
- The single-file prototype exercised one English 2D scene. It did not prove
  Math, CJK, Code, image, SVG, video, or audio embedding.
- The native storyboard comparison is unavailable because the GPU device could
  not be created. No HTML size is inferred.
- The ordinary-floor baseline has no per-run command trace, so the 54,739-token
  cause is an inference. The repair baseline records normalized brief costs,
  not a full receipt size distribution.
- The proposed Math, transition, and 3D rules were not implemented in this
  experiment; they are recommendations with concrete test targets, not claims
  of existing behavior.

## Reproduction commands

The prototype scripts were intentionally removed. The measured commands were:

```sh
nix develop .#web-ci --command tools/ci/ci.sh gate web-build
nix develop --command cargo build --bin animatix
node web/tools/test/web-size-report.mjs
./target/debug/animatix storyboard benchmarks/repair-rounds/scenes/01_flow_pipeline.amx --interactive
```

The bundler and browser probe were temporary files under
`/tmp/animatix-html-exp/`; they built the six size variants and ran Chromium
with `file://` and loopback HTTP, WebGPU and forced WebGL2. The temporary
directory was deleted before the documentation commit, so the measured numbers
above are the durable evidence.
