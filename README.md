<p align="center">
  <img src="logo.svg" width="80" height="80" alt="Animatix">
</p>
<h1 align="center">Animatix</h1>
<p align="center"><strong>Scenes in code. Stories in motion.</strong></p>
<p align="center">A declarative language for explanatory animations, built in Rust.</p>
<p align="center">
  <a href="https://amx.j4ger.dev/showcase/"><strong>See it in motion ↗</strong></a>
  &nbsp; · &nbsp;
  <a href="https://amx.j4ger.dev/learn/">Language tour</a>
  &nbsp; · &nbsp;
  <a href="docs/README.md">Documentation</a>
</p>

<p align="center">
  <a href="https://amx.j4ger.dev/showcase/ripple-and-cascade/">
    <img src="web/content/posters/ripple-and-cascade.png" width="800" alt="A pulse travels outward across a grid of tiles.">
  </a>
  <br>
  <sub>Ripple and Cascade. <a href="https://amx.j4ger.dev/showcase/ripple-and-cascade/">Play it live →</a></sub>
</p>

## A scene in a few lines

Describe the scene, then say what changes and when.

```animatix
config { colorscheme: "editorial-dark", canvas_size: (1280, 720) }

title: Text, text: "ANIMATIX", font_size: 96, color: text.primary, anchor: scene.center
accent: Rect, size: (60, 3), color: accent.primary, anchor: scene.center, offset: (0, -80)

#0.5s
fade_in(target: title, duration: 1s, ease: ease_out)
fade_in(target: accent, duration: 800ms)
accent.size = (640, 3) [800ms, ease: ease_out]
```

## Examples

Watch a bicycle wheel appear to reverse as the camera slows, then open the AMX to follow the rider, shutter and two exposures. The homepage also has four companion films and six sketches you can change and replay. [Watch the films](https://amx.j4ger.dev/) · [Browse the example sources](examples/README.md#home-films)

Use `Space3D` to animate an orthographic view of a model. The signal lamp example combines solid geometry with editable 2D artwork on its faces. [Watch the demo](docs/assets/space3d-orbit.mp4) · [Read the AMX source](web/content/scenes/space3d.amx)

Plot a 3D curve with `PlotCurve` or use `SurfacePlot` to draw a height field. The helix and saddle examples show how plots share depth with other objects as the camera moves. [Helix video](docs/assets/spatial-plot.mp4) · [Saddle video](docs/assets/spatial-surface.mp4) · [Runnable examples](examples/README.md#3d-plotting)

## Try it locally

See [GitHub Releases](https://github.com/j4ger/animatix/releases) for available builds. The nightly workflow packages a Linux x86-64 development snapshot. For runtime dependencies and portability, see [Downloaded builds](docs/contributing.md#downloaded-builds). Use the Nix shell below to build from source.

Start with a narrated explainer, a math explainer, or a metric brief. Animatix Studio, the native workbench, and `animatix init` offer the same templates. [First project instructions](docs/contributing.md#start-from-a-built-in-template)

<details>
<summary><strong>Build from source with Nix</strong></summary>

With [Nix](https://nixos.org/download/) and flakes enabled, open the first tutorial scene:

```sh
git clone https://github.com/j4ger/animatix.git
cd animatix
nix develop
cargo run --bin animatix-gui -- web/content/scenes/first-move.amx
```

For CLI rendering, video export, and other build setups, see the [development guide](docs/contributing.md).

</details>

## AI-assisted authoring (preview)

Codex finds the [project skills](.agents/skills/) when opened in this repository.
Use `$animatix-explainer` to draft and storyboard a complete explanation.
`$animatix-scene` produces an approved scene and can hand a reusable object to
`$animatix-component`, then import the result. Start directly with
`$animatix-component` when the requested deliverable is the object itself.
The explainer stops for separate approval of the text and of the storyboard
before production.

Start with the normal [visual checks](docs/audit.md). For a fragile timing claim,
the optional frame-evidence helper plans frames with Python 3. Capture and
verification use Pillow to decode the PNGs. Capture also requires a compatible
renderer adapter supplied by the caller.
For a frame-boundary claim, verify the resulting frames at the delivery rate
against the actual renderer or decoded export. A CLI still sampled by seconds
is a preview, not proof of what appears in the final video.

---

[Contributing](CONTRIBUTING.md) · [MIT license](LICENSE)
