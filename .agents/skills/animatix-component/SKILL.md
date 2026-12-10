---
name: animatix-component
description: Build or revise an importable AMX object for scene authors, including its public controls, a working caller and visual checks. Use for a reusable object brief or an object handed off by a scene author.
metadata:
  version: "0.2.0"
---

# Animatix component

Build one reusable object and prove it from a caller. For a handoff, take the approved beat, sizes, interactions, anchors and art direction.

## Interface
Design from the caller's cue. Order positional parameters so essential values come first and optional defaults follow, e.g. `SequenceTile(value, extent)`. Keep named bindings and defaults working. Export commonly animated child properties with `pub self.<child>.<prop> [as <alias>]`. Declare `pub default self.<child>.<prop> [as <alias>]` only for the primary mutable value, so callers can write `caption = "..."` or `tile[0] = "9"`.

Expose the initial pose, meaningful dimensions, actions and named attachment anchors. Define geometry from a common origin and apply placement and scale consistently to moving parts and anchors. Name a model attachment by job (`gauge.tip.center`); keep the host face internal. Explain each configurable value.

## Interaction and attachment
For every action, state the valid start state, visible result and timing. Expose progress or duration when a caller may retime it; the scene owns cues, camera, narration and surrounding actors. At a handoff anchor, the caller attaches in the same space and rechecks during motion.

## Verify from a minimal caller
Write the smallest runnable caller that exercises each public control, import and anchor. Verify the build with `animatix check <caller.amx>`, then run `animatix audit <caller.amx> --brief --run-dir <dir>` and inspect evidence at planned sizes. For a mechanism, check that its construction invariant holds and its action makes the promised visible change. For multiple instances, change one beside a stationary copy. For an external attachment, move the object and inspect the connection.

Return the import path, invocation, action contract and attachment contract to the caller. If the caller would have to guess an internal coordinate, fix the interface and rerun the caller. For shared layout conventions, read `../animatix-scene/references/components-cheatsheet.md`; every path here stays inside `.agents/skills/`.
