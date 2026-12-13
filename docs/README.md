# Documentation

## Start here

- [Language tour](https://amx.j4ger.dev/learn/) — learn through animated examples.
- [Showcase](https://amx.j4ger.dev/showcase/) — play finished scenes live in the browser.
- [Examples](../examples/README.md) — run and adapt `.amx` files.
- [Desktop workbench](gui-workbench.md) — preview, review timing, and navigate to source.
- [Video clips](video.md) — trim, crop, annotate and mix local footage.
- [Narration](narration.md) — record, compare takes, and share a narrated scene.
- [Build and run](contributing.md) — native tools, Nix shells, and export setup.
- [Browser player](../web/README.md) — embed animations and build the website.

## Write animations

| Reference | Covers |
| --- | --- |
| [Language](spec.md) | Syntax, timing, expressions, imports, and composition |
| [Primitives](primitives.md) | Shapes, text, plots, audio, and containers |
| [Properties](properties.md) | Types, applicability, and animation support |
| [Camera moves](camera.md) | Compose, ease and review single-target, group and layered shots |
| [Orthographic model spaces](spec.md#orthographic-model-spaces) | 3D placement, camera moves, face slots, camera-facing labels, curves, and height fields |
| [Effects](effects.md) | Effect chains, parameters, and support regions |
| [Visual review](audit.md) | Storyboards, audit evidence, and regression checks |
| [Figure content](figure-content-spec.md) | Figure-kit templates and text budgets |

## Contribute

Start with the [contribution guide](../CONTRIBUTING.md). For implementation details:

- [Architecture](architecture.md) and [timeline ECS contract](ecs.md)
- [Primitive abstraction](primitive_abstraction.md)
- [Performance evaluation](performance_evaluation.md)
- [GUI design language](gui_design_language.md) and [application identity](branding.md)

## Plans and design notes

[Roadmap](roadmap.md) tracks remaining work. Completed work and historical evidence live in git history. See the design notes for proposals and implementation rationale.

- [AI-assisted animation review](ai_agent_animation_quality.md)
- [Multi-part series](series_construction.md)
- [Scene statistics](scene_stats.md)
- [Orthographic model design and measurements](space3d-design.md)
