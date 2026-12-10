# Repair-rounds benchmark

Deterministic defect injection and pure-rule repair baseline for the Animatix
deep audit. The suite starts from six clean, self-contained `.amx` scenes,
injects one or more high-frequency defect classes with plain string transforms,
and then measures how far deterministic repair rules can get using **only** the
JSON emitted by:

```sh
animatix audit <scene> --tier deep --brief --anchors 50 --run-dir <tmp>
```

There are no model calls, no network access, and no third-party Python
packages. `run.py` uses the Python 3 standard library only.

## Layout

- `scenes/` — six valid scenes (`01_flow_pipeline`, `02_metric_cards`,
  `03_math_steps`, `04_data_chart`, `05_callout_card`, `06_timeline_beats`)
  that each pass a deep audit with zero errors and zero warnings.
- `run.py` — deterministic injectors, brief parser, mechanical repair rules,
  metrics, baseline writer, and repeatability verifier.
- `test_run.py` — stdlib `unittest` coverage for injection determinism,
  normalization, repair helpers, metric math, mocked-audit repeatability, and
  a real-binary scene validation that runs when the binary is built.
- `baseline.json` / `BASELINE.md` — generated baseline, committed so changes
  to audit output or repair rules show up as reviewable diffs.

## Reproduction

Build the CLI and run the suite from the repository root:

```sh
nix develop --command cargo build --bin animatix
nix develop --command python3 benchmarks/repair-rounds/run.py \
  --animatix ./target/debug/animatix --write-baseline --verify-repeatability
nix develop --command python3 -m unittest discover \
  -s benchmarks/repair-rounds -p 'test_*.py'
```

`--verify-repeatability` runs the entire suite twice in separate
`tempfile.TemporaryDirectory()` roots and requires the generated baseline to be
byte-for-byte identical. Without `--write-baseline` the script measures but
leaves the committed baseline untouched. With no `--animatix` argument the
script uses `target/debug/animatix` and then falls back to `PATH`.

Deep audits need the development shell because they render frames on the GPU.

## Defect classes and cases

The injector covers the nine required classes across twelve cases:

| Class | Cases |
| --- | --- |
| `syntax.error` | `syntax_error_01` |
| `prop.undefined` | `prop_undefined_01`, `prop_undefined_05` |
| `build.never-revealed` | `never_revealed_03` |
| `text.overflow` | `text_overflow_02`, `text_overflow_04` |
| `actor.clipped` | `actor_clipped_01`, `actor_clipped_05` |
| `text.occluded` | `text_occluded_03` |
| `overlap.undeclared` | `overlap_undeclared_03` |
| `frame.blank` | `frame_blank_04` |
| `actor.opacity-never-positive` | `opacity_never_positive_06` |

Every injected scene is written under a temporary directory together with its
`--run-dir` output. Nothing is written inside the repository while the benchmark
runs.

## Repair loop

Each case gets at most three audit rounds. Round 1 records exposure, anchors,
suppressed findings, summary counts, and the brief payload size. Repair rules
consume structured `fix` hints where they exist:

- `add_reveal` inserts the brief-provided reveal snippet at the first keyframe.
- `resize_or_wrap` raises `text_max_width` to the reported minimum.
- `reposition` moves a clipped actor inward along the reported clipped edges.
- `reposition_or_zorder` inserts the brief-provided waiver marker for
  `text.occluded`.
- `separate_or_waive` applies the reported overlap offset. The offset is
  amplified by a fixed factor because the raw hint separates the reported pair
  but can leave a small residual overlap for tall shapes.
- `check_visibility` removes explicit `opacity: 0` seeds for `frame.blank`.

Build-stage findings (`syntax.error` and unknown properties) carry no structured
`fix` object. They are repaired from the stable diagnostic message and counted
as message-derived repairs, separately from structured-fix actionability.

A round that increases blocking findings over the best previous round is rolled
back to `best_round.source_snapshot`, and the rollback is recorded in the case.

## Metrics

`baseline.json` stores only deterministic values. Run directories, receipts,
storyboards, and snapshot paths are normalized to `<tmp>` before measurement.
`brief_bytes` is the normalized brief JSON size and estimated tokens use
`ceil(normalized stdout bytes / 4)`.

- `first_round_exposure_rate` — cases whose first audit exposed an error,
  warning, or build failure.
- `late_discovery_rate` — among cases with a blocking round,
  the fraction where a new blocking code first appeared in round 2 or later.
- `rule_actionability_rate` — actionable structured fixes consumed in round 1
  divided by round-1 findings matching the injected defect class.
- `convergence_rate` — cases whose final audit passed with no relevant finding.
- `mean_convergence_rounds` — mean rounds among converged cases.
- `observable_token_cost` — total and per-case brief bytes and estimated tokens.

`BASELINE.md` renders the same numbers plus a per-case table and an explicit
list of non-converged cases.

## Known non-convergence

`opacity_never_positive_06` is intentionally not repairable. A deep audit
reports `actor.opacity-never-positive` warnings but supplies no actionable
`fix` for them, so the deterministic rule set cannot lift the actor's opacity
without guessing. The baseline records this case as failed with
`blocking findings remained after mechanical rules`; that honest result is part
of the measurement, not a benchmark bug.
