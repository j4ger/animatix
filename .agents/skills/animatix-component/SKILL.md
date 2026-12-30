---
name: animatix-component
description: Build or revise an importable AMX object for scene authors, including its public controls, a working caller and visual checks. Use for a reusable object brief or an object handed off by a scene author.
metadata:
  version: "0.5.0"
---

# Animatix component

Build one reusable object and prove it from a caller. For a handoff, take the approved beat, sizes, interactions, anchors and art direction. Before building a new component from scratch, check whether built-in `std/layout`, `std/diagram`, `std/media`, or `std/fx` already covers the need (via `lookup_spec(topic: "components")` when MCP is connected or `animatix spec std/layout` / `animatix spec components` in CLI-only mode; use `animatix eject std/<module>` to customize locally).

## Interface
Design from the caller's cue. Order positional parameters so essential values come first and optional defaults follow, e.g. `SequenceTile(value, extent)`. Keep named bindings and defaults working. Export commonly animated child properties with `pub self.<child>.<prop> [as <alias>]`. Declare `pub default self.<child>.<prop> [as <alias>]` only for the primary mutable value, so callers can write `caption = "..."` or `tile[0] = "9"`. Optional child elements can be rendered conditionally inside a component body with `if param != "" { ... }`.

Use bare enum roles (`role: roles::body`, `roles::eyebrow`, `roles::title`, `roles::note`, `roles::metric`, `roles::formula`) and `theme.color.*` tokens rather than quoted strings or hardcoded RGB values.

Expose the initial pose, meaningful dimensions, actions and named attachment anchors. Define geometry from a common origin and apply placement and scale consistently to moving parts and anchors. Name a model attachment by job (`gauge.tip.center`); keep the host face internal. Explain each configurable value.

```animatix
// stage_card.amx
pub component StageCard(title: Str, extent: Vec2 = (220, 96), fill: Color = theme.color.surface) {
  pub default self.heading.text as title
  pub self.frame.stroke as border
  frame: Rect, size: extent, corner_radius: theme.radius, color: fill,
    stroke: with_alpha(theme.color.ink_secondary, 0.35), stroke_width: 2
  heading: Text, text: title, role: roles::body, color: theme.color.ink
}

// caller.amx
import "./stage_card.amx"
#0s
a: StageCard("Ingest"), at: (320, 360)
b: StageCard("Decode"), at: (660, 360)
link: Arrow(a.right + (8, 0), b.left - (8, 0)), stroke: theme.color.accent
#1s
a = "Parsed"
a.border = theme.color.accent [0.3s]
```

## Interaction and attachment
For every action, state the valid start state, visible result and timing. Expose progress or duration when a caller may retime it; the scene owns cues, camera, narration and surrounding actors. At a handoff anchor, the caller attaches in the same space and rechecks during motion.

- **Use built-in instance anchors first:** prefer `inst.left`, `inst.right`, `inst.top`, `inst.bottom` (and offsets like `inst.right + (8, 0)`) instead of redundantly exporting `pub self.frame.left as ...`.
- **Avoid non-zero child `opacity`:** setting an explicit non-zero `opacity` (e.g. `opacity: 0.3`) on a child inside a component can bleed through while the parent component is hidden before `#0s`; use `with_alpha(color, 0.3)` on the paint color instead.

## Verify from a minimal caller
If the workspace already has a caller/demo importing this component, reuse and verify against it directly instead of creating a redundant scratch caller; otherwise write the smallest runnable caller that exercises each public control, import and anchor.
- **MCP path (default when connected):** Write/edit both files with `replace_scene` / `apply_patch` (passing `expected_sha256` on follow-up edits in `studio_live` mode — use `target_source_sha256` when `check_scene` ran with `entry_path`), verify via `check_scene(path: "<component.amx>", entry_path: "<caller.amx>", include_layout: true)`, and visually inspect with `inspect_visual(path: "<caller.amx>", mode: "storyboard")` plus a full-res `frame` check (`include_layout: true`) on the active state.
- **CLI-only fallback (or when `--run-dir` rollback snapshots / `crops/` are needed):** Run `animatix check <caller.amx>` and `animatix audit <caller.amx> --format brief --run-dir <dir>` and inspect evidence at planned sizes.

For a mechanism, check that its construction invariant holds and its action makes the promised visible change. For multiple instances, change one beside a stationary copy. For an external attachment, move the object and inspect the connection.

Return the import path, invocation, action contract and attachment contract to the caller. If the caller would have to guess an internal coordinate, fix the interface and rerun the caller. For shared layout and `std/*` conventions, call `lookup_spec(topic: "components")` when MCP is connected (or run `animatix spec components` in CLI-only mode).
