# Authoring and reviewing camera moves

Choose the shot by what the camera should keep in frame. The same scene camera works on shapes, text, graphs and containers. The [parcel and dock example](../examples/reference/camera-reframe.amx) follows a corner of a moving rectangle, then widens to include its destination. Change its `canvas_size` from `(360, 640)` to `(640, 360)` to try both orientations with the same cues.

| Shot | Write | What the camera does |
| --- | --- | --- |
| Pan, push in, pull back, roll | `camera.at`, `camera.zoom`, `camera.rotation` | Animate one or more axes. Pan is a screen translation in pixels. Zoom is a multiplier and rotation is in radians, both about the scene center. |
| Reframe once | `camera.focus = card [800ms, padding: 40]` | Fit the actor’s layout bounds sampled at the start of the cue. Declare a simultaneous rotation first so focus can account for the final angle. |
| Follow a moving detail | `camera.follow = parcel.top_right [2s]` | Track the named point after actor motion. Set a normalized anchor to place it in the composition. An `Anchor` exposes `.center`. |
| Keep several subjects visible | `camera.frame = {parcel, dock} [2s, padding: 28, max_zoom: 1.7]` | Fit the live union of two or more distinct actors on full-speed layers. Padding is in viewport pixels and the zoom cap is a multiplier. Defaults are 40 px and 2×. |
| Add depth or a fixed caption | `parallax: 0.5` or `camera_follow: false` on a root | The root and its descendants share the layer response. A fixed root stays in viewport coordinates. Use a moving layer for the subject of a follow. |
| Add handheld drift | Assign `camera.at` inside `always` | A time-based noise signal adds pan to a point-follow. Tune its amplitude in screen pixels. |
| Orbit a model | `bench.view = ortho(azimuth_deg:75, pitch_deg:20) [1s]` | Animate the local orthographic view of a `Space3D`. The scene camera can then frame the entire model alongside 2D content. |
| Continue across scenes | `persist(target: camera)` | Carry the authored pan, zoom and rotation into the next scene. Follow and group constraints belong to the scene that declared them. |

## Ease a reversal or composition change

Three controls affect different parts of a shot. Start with the one that corresponds to the motion you can see.

- **A sharp turn during tracking** — set `smooth: 450ms` on `follow` or `frame`. The tracking solver samples a window of neighboring poses. A longer window rounds a broader turn, and a point can travel farther from its anchor. Group framing reserves space for nearby poses and includes the current bounds. The same playhead time gives the same result after a seek. The default is direct tracking (`0ms`).
- **A sudden lock or release** — set `ramp: 0.15, ease: ease_in_out`. The fraction applies to **each end**. In a two-second shot, 0.15 gives 300 ms at each end. The allowed range is 0–0.5 and the default is 0. A group’s requested margin applies at full strength.
- **A change of framing within a shot** — set `anchor_to` or `lead_to` with an `ease` curve. The interpolation spans the shot. A standalone pan, zoom, rotation or model view change takes its own duration and easing.

```animatix
camera.follow = parcel.top_right [2s, anchor: (0.38, 0.58), anchor_to: (0.52, 0.46),
  lead: (0, 0), lead_to: (0.06 * scene_width, 0), smooth: 450ms, ramp: 0.15, ease: ease_in_out]
```

`anchor` is measured from the top left of the viewport, defaults to `(0.5, 0.5)` and accepts 0–1 on each axis. `lead` sets nonnegative pixel limits for directional look-ahead and defaults to zero. To keep a similar composition across formats, derive pixel limits from `scene_width` or `scene_height` and safe margins from the shorter side. Both focus and group shots evaluate padding expressions. Choose padding smaller than half that side. On canvases 80 px or narrower on the short side, the default margin shrinks to leave one usable pixel.

Follow and frame shots have a positive duration and share one track per scene. An interval includes its start and excludes its end. Two shots may meet at the same time. For a continuous lock, match their boundary parameters and use zero ramp at that handoff (the ramp setting applies at both ends). For a return to a wide shot, give the lock an exit ramp and set the underlying zoom to the intended wide value.

## Inspect a scene

Use the CLI for review. Generate a contact sheet to see the overall composition, then request an interactive storyboard when a reversal or shot boundary needs a closer look. Both commands use the same scene and rendering engine.

```bash
animatix storyboard examples/reference/camera-reframe.amx -o sheet.png
animatix storyboard examples/reference/camera-reframe.amx --mode interactive --fps 20 -o review.html
```

Use `measure` for machine-readable coordinates, `audit --evidence` for annotated findings, and `baseline` to compare against saved reference frames.

```bash
animatix audit examples/reference/camera-reframe.amx --format facts --tier fast --at 0.25,1,2,2.75
```

`target.camera_shots` lists compiled constraints in global time order, including start and end in milliseconds, resolved targets, ramp, smoothing and easing. Per-frame `camera_follow_anchor`, `camera_follow_aim` and `camera_follow_actual` are viewport pixel coordinates. The aim includes lead, smoothing displacement and authored layer pan. Compare the actual point with the **aim** to check the lock. During entry or exit a gap is expected. A missing point, a group shot or a blended transition has no single point reading.

Open the HTML locally. Select a shot, scrub or step with the arrow keys. Space plays, **G** toggles composition guides, and **I** opens the inspector. A follow shot shows the current anchor, expected lock and projected actor point. A group shot shows its safe margin and zoom cap. Use the loop button to replay the selected interval. The source button highlights a declaration when the compiled cue refers to a line in the input file.

The self-contained HTML embeds the source, camera measurements and one lossless PNG per distinct sampled frame. It opens offline in a browser. The default is 20 fps. Choose a lower review fps for a longer scene or a higher fps to inspect a short ramp. The selector lists follow and frame shots by scene in a composition. During a blended transition the player displays the rendered blend and hides the guides. Plain pan, zoom and rotation tracks can be played and scrubbed as a whole.

See the [scene camera reference](spec.md#scene-camera), [orthographic model spaces](spec.md#orthographic-model-spaces) and [camera carry rules](spec.md#camera-carry) for full syntax. The [graph follow](../examples/comparisons/manim/community/moving-camera-on-graph.amx) combines directional lead with drift. The [unit-circle scene](../examples/comparisons/manim/community/sine-curve-unit-circle.amx) follows the changing extent of three actors.
