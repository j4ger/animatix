# Acceptance for fragile claims

## Lock the expectation before rendering
Record only checks that could change your decision. Use the approved card or an independent model, not the draft or its handoff.

- **Discrete change:** record event ID, model trigger, exact readout location, and what the last old and first new delivered frames should show. Check the cue, readout, and unchanged participant separately. Verify the next frame if a stale state could appear.
- **State that must hold:** endpoints don't prove the interval. Check the risky interior; for a short critical interval, sweep every delivered frame. Check an actual overlapping or closest-pass pose for continuous motion. Verify plotted quantities against the painted scale as well as labels.
- **Viewer inference:** give a fresh viewer only the rendered clip or ordered frames and a neutral question. Keep this plan, the brief, and the scene cards with the author. Record their answer before comparing it with the expectation. If the picture is responsible for the inference, hide only external captions/narration for this diagnostic; keep on-diagram labels. A reader unable to answer isn't evidence of a different state. Recheck normal delivery.

## Verify exact frames
For a boundary test, use the built-in frame verifier:

```text
animatix audit <scene.amx> --verify-frames <plan.json> --run-dir <dir> --brief
```

Write the plan as JSON. `fps` must be a string rational such as `"30000/1001"`; a plain integer string such as `"60"` is also accepted. `checks` must be non-empty. `frames` is a comma-separated list of zero-based frame numbers and inclusive ranges such as `"0, 5-10"`. `expect` is the frozen human-readable expected state and must be non-empty. Optional `additional_inputs` lists extra files the scene depends on, relative to the scene; absolute paths and `..` traversal are rejected.

```json
{
  "fps": "30000/1001",
  "checks": [
    {"frames": "59", "expect": "Clock gray; register reads 0; Ready mint"},
    {"frames": "60-62", "expect": "Clock mint; register reads 17; Ready mint"}
  ],
  "additional_inputs": ["assets/dial.amx"]
}
```

`expect` records the review expectation; it is not an automatic semantic pixel comparison. The verifier plans exact rational frame times, captures each selected frame under `<run-dir>/round-N/verify-frames/`, and writes a receipt binding the plan, scene, imported modules, listed inputs and PNG bytes. It fails on missing, stale, edited or corrupt evidence. Open the captured frames and judge their content at delivery size.

For an ordinary move, render directly. For a boundary test, use the delivery frame rate and the time of the event. In this constant-rate example, frame zero starts at 0 s and the new state starts at 2 s. At 30000/1001 fps, the first frame starting at or after the cue is frame 60 (round 2 × fps up). Inspect frame 59 for the old state and frames 60–62 for the new state and its hold. For an encoded delivery with variable frame durations, use its actual frame timestamps.

## Decide and keep the last passing revision
Open the actual frames at delivery size and record observed states. A content mismatch at the right time calls for a content fix; change timing only when the evidence proves a timing mismatch. For continuous time, confirm required subframe thresholds separately from delivered samples. Re-render the same witnesses into a new folder after the edit. Recheck after the last visual edit and retain the earlier passing scene if a later change breaks a verified claim.

## Measured audit blind spots
- **Audit green, visual/narrative red:** a connector arrow crossing text, an unchanged indicator color, or parseable but wrong AsciiMath still passes CPU audit. Inspect rendered paint directly; see `math-notation.md` for symbol checks.
- **Resting frame clean, transition midpoint dirty:** a cross-dissolve can smear headlines or anchors even when both endpoint frames look clean. Verify `t_mid`; see `transition-overlap.md`.
- **3D depth and transient piercing:** z-fighting and swept-arm piercing can occur away from the resting beat without triggering flat 2D bounds findings. Check fixed risky poses; see `3d-depth-and-clearance.md`.
- **Font/weight fidelity:** missing bold faces or substituted weights flatten hierarchy without a build error. Compare the actual rendered typography at delivery size.
