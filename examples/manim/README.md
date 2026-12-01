# Manim examples in AMX

These six standalone AMX scenes recreate examples from Manim Community and
3Blue1Brown’s ManimGL. The comparison pairs frames from the upstream Python
scenes with native Animatix renders. Times are measured from each scene’s start.

![Six pairs of frames comparing the upstream animations on the left with their AMX adaptations on the right](comparison.webp)

| AMX scene | Upstream Python | What to look for |
| --- | --- | --- |
| [Sine curve and unit circle](community/sine-curve-unit-circle.amx) | [SineCurveUnitCircle](https://github.com/ManimCommunity/manim/blob/637c86fd63af247eee6adde55fb9280a8e2ac422/docs/source/examples.rst#L762) | The circle, moving point and growing sine trace share a phase. At the final hold the AMX trace reaches the analytic endpoint. The reference freezes its last frame update, about four pixels earlier horizontally at 960 × 540. |
| [Warp a square](community/warp-square.amx) | [WarpSquare](https://github.com/ManimCommunity/manim/blob/637c86fd63af247eee6adde55fb9280a8e2ac422/example_scenes/basic.py#L87) | The complex exponential deforms all four edges. Transporting the Bézier handles preserves the inward bend. Across six sampled frames, the maximum distance from either outline to the nearest pixel on the other outline was 1.42 pixels at 960 × 540. |
| [Follow a sine curve](community/moving-camera-on-graph.amx) | [MovingCameraOnGraph](https://github.com/ManimCommunity/manim/blob/637c86fd63af247eee6adde55fb9280a8e2ac422/manim/scene/moving_camera_scene.py#L48) | A ring marks the first zero before the 2× zoom. The camera follows the curve to the other zero and restores the overview. The AMX shot extends the four-second original to twelve seconds so the viewer can compare the rising and falling crossings. |
| [Rotate about three axes](community/rotating-different-axis.amx) | [RotatingDifferentAxis](https://github.com/ManimCommunity/manim/blob/637c86fd63af247eee6adde55fb9280a8e2ac422/manim/animation/rotation.py#L68) | The arrow stays on the same cube face through three world-axis half-turns. The orthographic cube has flatter highlights and slightly different foreshortening. Across six sampled frames, its silhouette bounds differed by at most six pixels at 960 × 540. |
| [Transform a graph](original/graph-example.amx) | [GraphExample](https://github.com/3b1b/manim/blob/fafa083a4fb274bba9cabde0b6e2f50ba6da0622/example_scenes.py#L425) | Sine changes into a ramp, a disconnected step and a parabola. The red point follows the parabola from x = 2 to 4 to −2. AMX interpolates functions and crossfades matching colored curves. Its first label gives the plotted amplitude, 2 sin(x). |
| [Live numbers in an equation](original/tex-and-numbers.amx) | [TexAndNumbersExample](https://github.com/3b1b/manim/blob/fafa083a4fb274bba9cabde0b6e2f50ba6da0622/example_scenes.py#L503) | The displayed value follows the squared radius, from 4.00 to 1.00 and back. The two named exponents change to 4, and the original circle remains as a reference around the quartic. This version uses staggered color emphasis and adds a 1.3-second final hold. |

## Run a comparison

From the repository root, open an AMX file in Studio or render a still, a
storyboard, or the whole animation. Video export requires a video-enabled CLI.

```sh
animatix-gui examples/manim/community/moving-camera-on-graph.amx
animatix image examples/manim/community/moving-camera-on-graph.amx --time 3.3 -o close-up.png
animatix storyboard examples/manim/original/graph-example.amx --times 3,5.5,7.5,14,18 -o graphs.png
animatix video examples/manim/community/rotating-different-axis.amx --fps 30 -o rotations.mp4
```

The Python links pin the source revisions. The Community references use Cairo.
The ManimGL references use its headless renderer and built-in basic LaTeX
preamble. Upstream MIT notices accompany the adaptations.
[Community license](community/LICENSE.community) · [Community upstream license](community/LICENSE) · [ManimGL license](original/LICENSE)

## What these ports exposed

- **Plot bounds during a camera move.** In the camera example, remove `size: plot_size` from the `PlotCurve` and render at 3.3 seconds. The visible arc disappears while its axes and endpoint remain. The path uses the host graph’s dimensions, but the visibility check uses the child’s nominal bounds. Sharing the size explicitly preserves the arc here. Deriving conservative bounds from the plotted geometry and its composed transform would remove that authoring requirement.
- **Animated plot colors.** A parametric curve declared blue accepts `graph.curve.stroke = hex_color("FFFF00") [1s]`. A render after that transition still shows blue. The graph example uses matching colored curves with animated opacity. Making procedural strokes read the animated paint would let one actor handle this transition.
- **Pointwise deformation.** In the square example the author must write out how a non-linear map acts on each Bézier handle. A vector-path operation that transports both anchors and handles would make other deformations available without rebuilding each shape as parametric curves.
- **3D projection and transparency.** The cube example uses nested rotation pivots, separately drawn translucent faces and explicit axis ticks. A focal-distance camera and depth-sorted translucent faces would address the visible differences when the marked face rotates behind the cube.
