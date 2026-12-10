# Ordinary Model Floor Tasks

Five fixed authoring tasks exercise the scene skill end to end. Every task uses
the same contract: one `out.amx` scene, a 1280x720 canvas, a minimum duration,
and a resting PNG named `out.png`. The machine-readable specs live in
[`tasks/`](tasks/) and are the source of truth for prompts, checklists, and
delivery names.

Each prompt is self-contained and references only
`skills/animatix-scene/SKILL.md` and `bin/animatix` from the packaged skill
directory. Evaluation never trusts the prompt or a build message: the narrative
checklist, the deep audit, and an independent visual review must all pass
explicitly before `firstPassUsable` is true.

## 01_flow_2d

- **Spec:** [`tasks/01_flow_2d.json`](tasks/01_flow_2d.json)
- **Category:** `process_flow`
- **Canvas / minimum duration:** 1280x720, 7.0 s
- **Brief:** Explain a request pipeline or producer-queue-consumer process as a
  clean 2D staged flow. The scene needs a visible title, at least three distinct
  labeled stages, directional connectors, a staged reveal in causal order, and
  a settled final hold that is fully readable.
- **Required elements:** `title`, `stages_3`, `directional_connectors`,
  `staged_reveal`, `settled_hold`

## 02_math_derivation

- **Spec:** [`tasks/02_math_derivation.json`](tasks/02_math_derivation.json)
- **Category:** `mathematical_derivation`
- **Canvas / minimum duration:** 1280x720, 8.0 s
- **Brief:** Derive one correct algebraic or calculus result through at least
  two visible mathematical steps using Math notation. Transition the steps in a
  deliberate progression, then hold a short verbal or textual takeaway that
  states the result.
- **Required elements:** `formula_math`, `step_progression`, `verbal_takeaway`

## 03_data_chart

- **Spec:** [`tasks/03_data_chart.json`](tasks/03_data_chart.json)
- **Category:** `quantitative_chart`
- **Canvas / minimum duration:** 1280x720, 7.0 s
- **Brief:** Present a small, internally consistent quantitative dataset with a
  `BarChart`, `Graph`, or `PlotCurve`. Label the axes or categories, show the
  numeric values, reveal the marks on a common scale, and finish with a readable
  annotation stating the main takeaway.
- **Required elements:** `quantitative_chart`, `labeled_axes`, `labeled_values`,
  `takeaway_annotation`

## 04_mechanism_3d

- **Spec:** [`tasks/04_mechanism_3d.json`](tasks/04_mechanism_3d.json)
- **Category:** `spatial_mechanism`
- **Canvas / minimum duration:** 1280x720, 8.0 s
- **Brief:** Build a recognizable multi-part mechanical assembly inside
  `Space3D` with `view: perspective(...)`. Either an animated camera orbit or a
  coherent mechanism motion must reveal a meaningful spatial relationship, and
  the assembly must stay legible at its resting pose.
- **Required elements:** `perspective_space`, `multipart_assembly`,
  `camera_or_mechanism_motion`, `settled_assembly`

## 05_multi_scene_transition

- **Spec:** [`tasks/05_multi_scene_transition.json`](tasks/05_multi_scene_transition.json)
- **Category:** `multi_scene_composition`
- **Canvas / minimum duration:** 1280x720, 9.0 s
- **Brief:** Compose at least two named scenes, declaring the first as
  `# SceneA` and invoking the next with `play SceneB [transition, ...]`. Use a
  smooth transition and preserve a shared or continuous visual anchor. End on a
  complete, non-blank resting composition.
- **Required elements:** `named_scenes`, `transition`, `shared_anchor`,
  `resting_frame`

## Checklist semantics

The IDs above are the checklist keys used by `harness.py`. A narrative document
is accepted only when every required ID is present and explicitly verified:

```json
{
  "status": "passed",
  "checks": [
    {"id": "title", "status": "passed", "evidence": "Title reads ... in frame"}
  ]
}
```

A missing checklist entry, a `failed`/`skipped` check, or a `skipped` document
status fails the narrative gate. The visual-review document is separate and
must independently say `"status": "passed"`.
