# Manim examples in AMX

These seven AMX scenes recreate examples from Manim Community and
3Blue1Brown’s ManimGL. The comparison pairs frames from the upstream Python
scenes with native Animatix renders. Each timestamp is measured from that scene’s start.

![Frames comparing the upstream animations on the left with their AMX adaptations on the right](comparison.webp)

| AMX scene | Upstream Python | What to look for |
| --- | --- | --- |
| [Sine curve and unit circle](community/sine-curve-unit-circle.amx) | [SineCurveUnitCircle](https://github.com/ManimCommunity/manim/blob/637c86fd63af247eee6adde55fb9280a8e2ac422/docs/source/examples.rst#L762) | The circle, moving point and growing sine trace share a phase. At the final hold the AMX trace reaches the analytic endpoint. The reference freezes its last frame update, about two pixels earlier horizontally at 960 × 540. |
| [Warp a square](community/warp-square.amx) | [WarpSquare](https://github.com/ManimCommunity/manim/blob/637c86fd63af247eee6adde55fb9280a8e2ac422/example_scenes/basic.py#L87) | The complex exponential deforms all four edges. Transporting the Bézier handles preserves the inward bend. Across 24 sampled frames, the maximum distance from either outline to the nearest pixel on the other outline was 1 pixel at 960 × 540. |
| [Follow a sine curve](community/moving-camera-on-graph.amx) | [MovingCameraOnGraph](https://github.com/ManimCommunity/manim/blob/637c86fd63af247eee6adde55fb9280a8e2ac422/manim/scene/moving_camera_scene.py#L48) | A ring marks the first zero before the 2× zoom. The camera pans to 3π, where a second ring marks its arrival, then restores the overview. The AMX shot extends the four-second original to twelve seconds so the viewer can compare the rising and falling crossings. |
| [Rotate about three axes](community/rotating-different-axis.amx) | [RotatingDifferentAxis](https://github.com/ManimCommunity/manim/blob/637c86fd63af247eee6adde55fb9280a8e2ac422/manim/animation/rotation.py#L68) | The arrow stays on the same cube face through three world-axis half-turns. The axes and cube share a perspective camera. The rear arrow is tinted by the glass surfaces in front of it, while Cairo paints the gold arrow over the cube. |
| [Live numbers in an equation](original/tex-and-numbers.amx) | [TexAndNumbersExample](https://github.com/3b1b/manim/blob/fafa083a4fb274bba9cabde0b6e2f50ba6da0622/example_scenes.py#L503) | The displayed value follows the squared radius, from 4.00 to 1.00 and back. Each red outline follows its named exponent through the formula layout. The live value of p follows the symmetric curve `\|x\|ᵖ + \|y\|ᵖ = 4` as p moves from 2 to 4. The original circle stays visible around the quartic during the final hold. |
| [Streamlines vector field](community/streamlines-field.amx) | [StreamLines](https://docs.manim.community/en/stable/reference/manim.mobject.vector_field.StreamLines.html) | Sixty integral streamlines trace `v(x, y) = (sin(x/2) − cos(y/2), sin(x/2))` across a glowing dark canvas. Instead of per-frame particle simulation, `dash_offset` advects the flow continuously as a pure function of `t` with `Bloom` post-processing. |
| [Term-tracked equation derivation](community/equation-derivation.amx) | [TransformMatchingTex](https://docs.manim.community/en/stable/reference/manim.animation.transform_matching_parts.TransformMatchingTex.html) | Four algebraic steps transition from `x² + y² = z²` to `a² + b² = c²`, isolate `a² = c² − b²`, and factor into `a² = (c − b)(c + b)`. Named `@term{...}` spans let timed `eq.text` transitions glide matching terms cleanly and `highlight`/`unhighlight` frame active variables with zero external LaTeX toolchain. |

## Run a comparison

From the repository root, open an AMX file in Studio or render a still, a
storyboard, or the whole animation. Video export requires a video-enabled CLI.

```sh
animatix-gui examples/comparisons/manim/community/moving-camera-on-graph.amx
animatix render examples/comparisons/manim/community/moving-camera-on-graph.amx --at 3.3s -o close-up.png
animatix render examples/comparisons/manim/community/rotating-different-axis.amx --fps 30 --hold 0 -o rotations.mp4
```

The Python links pin the source revisions. The Community references use Cairo.
The ManimGL references use its headless renderer and built-in basic LaTeX
preamble. Upstream MIT notices accompany the adaptations.
[Community license](community/LICENSE.community) · [Community upstream license](community/LICENSE) · [ManimGL license](original/LICENSE)

## What these ports exposed

- **Camera close-ups.** A nested `PlotCurve` uses the host graph’s coordinates. The camera example specifies the graph’s size once. Across all 180 frames of the pan and zoom, some of the sine curve remains visible.
- **Growing traces.** The unit-circle example keeps its sampling domain fixed and clamps the parameter at the moving tip. This keeps already-drawn ink stable as the trace grows.
- **Reviewing continuous motion.** Run `animatix storyboard` on the square or the unit circle to see the opening, intermediate shapes and final hold. Supply `--at` to compare exact beats with the reference. For a video with the authored duration, use `--hold 0`.
- **Pointwise deformation.** The square now has one closed `Path`. Its `path_map` callback expresses the complex exponential in local coordinates and transports the Bézier handles along with each endpoint. [Open-path example and mapping semantics](../../../docs/primitives.md#mapping-points-and-tangents)
- **3D projection and transparency.** Nested Groups compose the world-axis rotations. A single transparent Box3D supplies all cube surfaces. The axes and marker define an inline `PlanarArrow3D` (also available as an importable [planar arrow](../../lib/spatial-arrow.amx)).
- **Stateless flow & native math.** `streamlines-field.amx` uses flat `for idx` loops with `dash_offset` advection so scrubbing to any timestamp is O(1) and deterministic, while `equation-derivation.amx` tracks named `@term{...}` spans directly in the built-in Rust math layout engine without installing TeX Live.
