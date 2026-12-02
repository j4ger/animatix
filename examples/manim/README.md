# Manim examples in AMX

These six AMX scenes recreate examples from Manim Community and
3Blue1Brown’s ManimGL. The comparison pairs frames from the upstream Python
scenes with native Animatix renders. Each timestamp is measured from that scene’s start.
The ManimGL graph comparison pairs its video frame at 4.27 s with AMX at 4.33 s.
ManimGL advances the animation by one frame interval before it writes each frame.
Across eleven frames of the sine-to-ReLU transition, matching that clock reduced
the median vertical difference near the right tip from 28.1 to 1.4 pixels at 640 × 360.
[Upstream frame clock](https://github.com/3b1b/manim/blob/fafa083a4fb274bba9cabde0b6e2f50ba6da0622/manimlib/scene/scene.py#L452-L464)

![Six pairs of frames comparing the upstream animations on the left with their AMX adaptations on the right](comparison.webp)

| AMX scene | Upstream Python | What to look for |
| --- | --- | --- |
| [Sine curve and unit circle](community/sine-curve-unit-circle.amx) | [SineCurveUnitCircle](https://github.com/ManimCommunity/manim/blob/637c86fd63af247eee6adde55fb9280a8e2ac422/docs/source/examples.rst#L762) | The circle, moving point and growing sine trace share a phase. At the final hold the AMX trace reaches the analytic endpoint. The reference freezes its last frame update, about two pixels earlier horizontally at 960 × 540. |
| [Warp a square](community/warp-square.amx) | [WarpSquare](https://github.com/ManimCommunity/manim/blob/637c86fd63af247eee6adde55fb9280a8e2ac422/example_scenes/basic.py#L87) | The complex exponential deforms all four edges. Transporting the Bézier handles preserves the inward bend. Across 24 sampled frames, the maximum distance from either outline to the nearest pixel on the other outline was 1 pixel at 960 × 540. |
| [Follow a sine curve](community/moving-camera-on-graph.amx) | [MovingCameraOnGraph](https://github.com/ManimCommunity/manim/blob/637c86fd63af247eee6adde55fb9280a8e2ac422/manim/scene/moving_camera_scene.py#L48) | A ring marks the first zero before the 2× zoom. The camera pans to 3π, where a second ring marks its arrival, then restores the overview. The AMX shot extends the four-second original to twelve seconds so the viewer can compare the rising and falling crossings. |
| [Rotate about three axes](community/rotating-different-axis.amx) | [RotatingDifferentAxis](https://github.com/ManimCommunity/manim/blob/637c86fd63af247eee6adde55fb9280a8e2ac422/manim/animation/rotation.py#L68) | The arrow stays on the same cube face through three world-axis half-turns. The orthographic cube has flatter highlights and slightly different foreshortening. Across six sampled frames, its silhouette bounds differed by at most six pixels at 960 × 540. |
| [Transform a graph](original/graph-example.amx) | [GraphExample](https://github.com/3b1b/manim/blob/fafa083a4fb274bba9cabde0b6e2f50ba6da0622/example_scenes.py#L425) | Sine changes into a ramp, a disconnected step and a parabola. The red point follows the parabola from x = 2 to 4 to −2. Each branch interpolates its function and stroke together. The label follows the changing graph. Its first label gives the plotted amplitude, 2 sin(x). |
| [Live numbers in an equation](original/tex-and-numbers.amx) | [TexAndNumbersExample](https://github.com/3b1b/manim/blob/fafa083a4fb274bba9cabde0b6e2f50ba6da0622/example_scenes.py#L503) | The displayed value follows the squared radius, from 4.00 to 1.00 and back. Each red outline follows its named exponent through the formula layout. The live value of p follows the symmetric curve `\|x\|ᵖ + \|y\|ᵖ = 4` as p moves from 2 to 4. The original circle stays visible around the quartic during the final hold. |

## Run a comparison

From the repository root, open an AMX file in Studio or render a still, a
storyboard, or the whole animation. Video export requires a video-enabled CLI.

```sh
animatix-gui examples/manim/community/moving-camera-on-graph.amx
animatix image examples/manim/community/moving-camera-on-graph.amx --time 3.3 -o close-up.png
animatix storyboard examples/manim/original/graph-example.amx --times 3,5.5,7.5,14,18 -o graphs.png
animatix video examples/manim/community/rotating-different-axis.amx --fps 30 --hold 0 -o rotations.mp4
```

The Python links pin the source revisions. The Community references use Cairo.
The ManimGL references use its headless renderer and built-in basic LaTeX
preamble. Upstream MIT notices accompany the adaptations.
[Community license](community/LICENSE.community) · [Community upstream license](community/LICENSE) · [ManimGL license](original/LICENSE)

## What these ports exposed

- **Camera close-ups.** A nested `PlotCurve` uses the host graph’s coordinates. The camera example specifies the graph’s size once. Across all 180 frames of the pan and zoom, some of the sine curve remains visible.
- **Plot paint during a morph.** In the graph example, each branch accepts simultaneous timed `func` and `stroke` assignments. Scrubbing backward restores the earlier paint and shape.
- **Growing traces.** The unit-circle example keeps its sampling domain fixed and clamps the parameter at the moving tip. This keeps already-drawn ink stable as the trace grows.
- **Reviewing continuous motion.** Run `animatix storyboard` on the square or the unit circle to see the opening, intermediate shapes and final hold. Supply `--times` to compare exact beats with the reference. For a video with the authored duration, use `--hold 0`.
- **Pointwise deformation.** The square now has one closed `Path`. Its `path_map` callback expresses the complex exponential in local coordinates and transports the Bézier handles along with each endpoint. [Open-path example and mapping semantics](../../docs/primitives.md#mapping-points-and-tangents)
- **3D projection and transparency.** The cube example uses nested rotation pivots, separately drawn translucent faces, and a shared [planar arrow](../../web/content/templates/spatial-arrow.amx) for its axes and face marker. A focal-distance camera and depth-sorted translucent faces would address the visible differences when the marked face rotates behind the cube.
