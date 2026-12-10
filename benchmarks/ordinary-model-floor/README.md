# Ordinary Model Floor

This harness measures whether an ordinary authoring model can produce a usable
Animatix scene on the first pass. It packages the authoring skills away from the
development checkout, gives each model the same five tasks, evaluates every
result against three independent gates, and aggregates the runs into a
reproducible baseline.

The harness deliberately does not manufacture results. Real Codex and Hydrogen
authoring sessions are run by the coordinator after this wiring lands.

## What is measured

`firstPassUsable` is true only when all three gates explicitly pass:

| Gate | Passing condition |
|---|---|
| `narrative_gate` | Narrative JSON status is `passed` and every required checklist element is individually verified as `passed`. |
| `audit_deep_gate` | Deep audit JSON has `schema_version == 5`, `passed == true`, `failed_stage == null`, `tier == "deep"`, `summary.errors == 0`, `summary.warnings == 0`, `gpu_unavailable == false`, and a non-empty `storyboard.png`. |
| `visual_review_gate` | An independent visual-review JSON explicitly reports `"status": "passed"`. |

A missing or unreviewed visual verdict is recorded as `skipped` and can never
make a run usable. A skipped narrative document behaves the same way. A build
that merely exits zero is not evidence of a usable scene.

## Requirements

- Python 3.9 or newer, standard library only.
- An `animatix` binary that implements the schema-v5 deep-audit brief interface:

  ```text
  animatix audit SCENE --tier deep --brief --run-dir DIR --format json --fail-on never
  ```

  The JSON must include `schema_version`, `passed`, `failed_stage`, `tier`,
  `gpu_unavailable`, `summary`, `round`, `storyboard`, `anchors`, and `target`.
  A binary that only emits the older schema is reported as `audit_unavailable`;
  it cannot accidentally pass this benchmark.
- A GPU-backed renderer for a meaningful deep audit. If the audit reports
  `gpu_unavailable`, the deep gate fails even with zero errors.

## Layout

- [`harness.py`](harness.py) implements `package`, `prepare-prompts`,
  `evaluate`, and `aggregate`.
- [`tasks/`](tasks/) holds the five machine-readable task specs.
- [`TASKS.md`](TASKS.md) is the human-readable task and checklist reference.
- [`test_harness.py`](test_harness.py) covers isolation, gate enforcement, and
  aggregation.

## Package the skills

```bash
python3 benchmarks/ordinary-model-floor/harness.py package \
  --out /tmp/omf-package \
  --bin target/release/animatix
```

The package contains `skills/` copied from `.agents/skills/`, the optional
binary at `bin/animatix`, and `manifest.json` with the file list, file count,
and aggregate SHA-256. Every copied text file is sanitized:

- repository-relative references are copied into `skills/_reference/` and
  rewritten to point inside the package;
- sibling skill references remain inside `skills/`;
- escape attempts are replaced with `#packaged-reference-unavailable`;
- absolute Linux, macOS, and Windows workspace paths are rejected.

The package is verified with a zero-leak scan before the manifest is written.
Choose a destination outside the repository.

## Prepare isolated prompts

```bash
python3 benchmarks/ordinary-model-floor/harness.py prepare-prompts \
  --package-dir /tmp/omf-package \
  --work-root /tmp/omf-work \
  --model codex-local
```

This creates `/tmp/omf-work/<model>/<task_id>/PROMPT.md` and `task.json` for all
five tasks. Each prompt names only the package and its own workspace, repeats
the task brief and required elements, and requires `out.amx` plus `out.png`.
Hand the prompt directory to the model runner; do not let it read the
development checkout.

## Evaluate a run

```bash
python3 benchmarks/ordinary-model-floor/harness.py evaluate \
  --task 01_flow_2d \
  --model codex-local \
  --scene /tmp/omf-work/codex-local/01_flow_2d/out.amx \
  --out /tmp/omf-results/codex-local/01_flow_2d.json \
  --animatix /tmp/omf-package/bin/animatix \
  --run-dir /tmp/omf-evidence/codex-local/01_flow_2d \
  --narrative-json /tmp/omf-reviews/codex-local/01_flow_2d.narrative.json \
  --visual-json /tmp/omf-reviews/codex-local/01_flow_2d.visual.json \
  --rounds 1 \
  --tokens 14500
```

`--run-dir` must be outside the repository. When omitted, a temporary evidence
directory is created. The evaluator runs the deep audit, then renders the
resting frame with the consolidated CLI render command:

```text
animatix render SCENE --time REST_TIME -o RUN_DIR/delivery.png
```

If rendering produces no file, delivery falls back to the audit storyboard and
records `delivery.source = "audit_storyboard_fallback"`. The fallback is
evidence for a visual reviewer, not a gate bypass.

The per-run JSON records the exact audit and render argv, exit codes, stdout
byte counts, input SHA-256 values, parsed audit fields, narrative and visual
documents, gate statuses, `firstPassUsable`, `failure_cluster`, delivery source
and hash, `rounds`, and `tokens`.

### Narrative JSON

```json
{
  "status": "passed",
  "checks": [
    {"id": "title", "status": "passed", "evidence": "Visible in the resting frame."},
    {"id": "stages_3", "status": "passed", "evidence": "Three labeled stages are present."}
  ]
}
```

Every required element ID from the task spec must appear with a passing status.
Omitting the file records the gate as `skipped`.

### Visual-review JSON

```json
{
  "status": "passed",
  "reviewer": "independent-reviewer",
  "notes": "The composition is legible and matches the brief at delivery size.",
  "image_sha256": "sha256 of the reviewed PNG"
}
```

Only `passed`, `failed`, or `skipped` are accepted. Omitting the file records
the gate as `skipped`. A skipped visual review keeps `firstPassUsable` false no
matter how strong the audit was.

### Failure clusters

Each run receives one deterministic cluster: `none`, `build_error`,
`static_defect`, `visual_defect_audit`, `deep_occlusion_or_ink`,
`gpu_unavailable`, `narrative_incomplete`, `visual_review_failed`,
`visual_review_skipped`, or `audit_unavailable`.

## Aggregate a baseline

```bash
python3 benchmarks/ordinary-model-floor/harness.py aggregate \
  --results-dir /tmp/omf-results \
  --out-json /tmp/omf-baseline.json \
  --out-md /tmp/BASELINE.md
```

The aggregator reads every `ordinary_model_floor.run` JSON below the results
directory. It rejects duplicate model/task pairs and any run whose declared
`firstPassUsable` disagrees with its gates. The output contains:

- a model matrix with `tasks_total`, `first_pass_usable`, `audit_deep_passed`,
  `narrative_passed`, `visual_passed`, `visual_skipped`, `mean_rounds`, and
  `total_tokens`;
- a failure-cluster breakdown with counts, models, and tasks;
- per-task detail that shows `passed`, `failed`, and `skipped` separately;
- deterministic JSON and Markdown for the same results directory.

## Example workflow

```bash
python3 benchmarks/ordinary-model-floor/harness.py package \
  --out /tmp/omf-package --bin target/release/animatix
python3 benchmarks/ordinary-model-floor/harness.py prepare-prompts \
  --package-dir /tmp/omf-package --work-root /tmp/omf-work --model codex-local
# Run the model on each PROMPT.md, then collect the narrative and visual verdicts.
python3 benchmarks/ordinary-model-floor/harness.py evaluate --task 01_flow_2d ...
python3 benchmarks/ordinary-model-floor/harness.py aggregate \
  --results-dir /tmp/omf-results --out-json /tmp/omf-baseline.json --out-md /tmp/BASELINE.md
```

## Tests

```bash
python3 -m unittest discover -s benchmarks/ordinary-model-floor -p 'test_*.py' -v
```

The suite exercises package isolation and manifest hashing, prompt isolation,
the hard gate rules (including skipped visual review and GPU unavailability),
failure clustering, end-to-end audit/render invocation, and deterministic
aggregation with explicit `skipped` handling.
