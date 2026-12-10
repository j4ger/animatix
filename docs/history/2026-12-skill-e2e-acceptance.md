# Packaged Skill E2E Acceptance: Out-of-Repo Scene, Component, Rollback, and Repair Cap (2026-12-10)

This page records WP-2B: building the packaged `.agents/skills/` tree outside the
repository, running the `animatix-scene` and `animatix-component` workflows with
only isolated inputs, and exercising audit run rounds, `verify_frames`,
`best_round` rollback, and the two-round repair cap.

The walkthrough used the packaged skills and a copied `animatix` binary from
`j4ger/skill-e2e-verify` at base `d12c958a`. The visual and blind-review status
fields stay separate below: neither review is claimed as complete. The three
blind-review PNGs are staged for the coordinator's clean-context review.

## Status matrix

| Area | Status | Evidence |
| --- | --- | --- |
| `audit` | passed | Scene visual and deep audits: `schema_version: 5`, `passed: true`, `errors: 0`, `warnings: 0`, `gpu_unavailable: false`. Component visual audit: `passed: true`, `errors: 0`, `warnings: 0`. |
| `verify_frames` | passed | `status: passed`, five frames at `30000/1001` fps; receipt and per-frame SHA-256 values written. |
| `rollback_and_cap` | passed | Rollback restored source hash `8f8287...` in round 3 with zero errors and warnings; a persistent `text.overflow` on `label` was tracked identically in rounds 1 and 2, then stopped at the two-round cap. |
| `visual_review` | partial_fail | Coordinator visually inspected all 3 staged PNGs: `cache_flow.png` and `cache_flow_storyboard.png` passed with minor polish notes; `caller.png` failed (connector arrow slashes through `Synced` text and inner status dot remained green). |
| `blind_review` | partial_fail | Zero-context `research` subagent (`c2e64153-8788-4d35-93ca-4294f805b089`) inspected ONLY the 3 staged PNGs with no `.amx`/script context: `cache_flow` concept and text read verbatim (`passed with notes`); `caller.png` failed for severe arrow-across-`Synced` overlap and dot-color inconsistency. |

## Environment and isolated package layout

Host: `Linux 7.3.7-xanmod1 x86_64`. Nix `2.35.6`. Worktree:
`/home/j4ger/orca/workspaces/animatix/skill-e2e-verify`, branch
`j4ger/skill-e2e-verify`. The branch started one commit behind the task base,
so it was fast-forwarded:

```bash
git merge --ff-only d12c958a
# d12c958a docs(skills): make agent skills self-contained
```

Build and package:

```bash
nix develop --command cargo build --bin animatix
mkdir -p /tmp/animatix-skill-e2e-run/{bin,skills,scene,component,rollback,cap}
cp target/debug/animatix /tmp/animatix-skill-e2e-run/bin/animatix
cp -R .agents/skills/. /tmp/animatix-skill-e2e-run/skills/
```

The build exited 0. The packaged tree was copied next. The copied binary reports
`animatix-cli 0.1.0` and has SHA-256:

```text
1f9fcbecf9d0feb8b8d04fe184f4454dab8f761bb04d1f3d0d3f5d09eb1a85ba  /tmp/animatix-skill-e2e-run/bin/animatix
```

The packaged skills tree contains 18 files, exactly matching `.agents/skills/`.
A relative-path plus file-content aggregate was computed with:

```bash
(cd /tmp/animatix-skill-e2e-run/skills && \
  find . -type f -print0 | sort -z | xargs -0 sha256sum | sha256sum)
```

Result:

```text
527356fea83054d61f0c9d87c80530f7ab157f9047c0729904d521bd3a29ed61
```

`diff -rq .agents/skills /tmp/animatix-skill-e2e-run/skills` produced no output.
The isolated layout is:

```text
/tmp/animatix-skill-e2e-run/
  bin/animatix        copied CLI
  skills/             copied .agents/skills tree
  scene/              cache_flow walkthrough
  component/          status_badge walkthrough
  rollback/           best_round rollback
  cap/                two-round repair cap
```

`nix develop` cannot discover a flake from `/tmp`, so each GPU-backed command
was launched from the worktree but changed directory before running the copied
binary:

```bash
nix develop --command bash -c \
  'cd /tmp/animatix-skill-e2e-run/<case> && \
   env PATH="/tmp/animatix-skill-e2e-run/bin:$PATH" animatix <args>'
```

The dev shell is only the launcher. Each command's working directory, scene
input, imported component, and binary resolve under `/tmp/animatix-skill-e2e-run`.
The component audit's `imports_sha256` contains only
`/tmp/animatix-skill-e2e-run/component/status_badge.amx`; the scene audits have
an empty `imports_sha256`.

## Walkthrough 1: standalone scene

### Authored input

The scene was authored from the packaged
`skills/animatix-scene/assets/templates/flow-2d.amx`. Source SHA-256:
`8f8287320f98b35142bfb0767c257f21794f20689ddc87dbce41824b4c1867c2`.

```animatix
config { canvas: (960, 540), colorscheme: "editorial-dark", duration: 5 }

component Step(label: Str, tone: Color) {
  plate: Rect((208, 92)), color: surface.primary, stroke: tone, stroke_width: 2, corner_radius: 14
  name: Text(label), font_size: 25, color: text.primary
}

#0s
title: Text("Request → Cache → Response"), at: (480, 72), font_size: 38, color: text.primary
subtitle: Text("A three-stage cache lookup path"), at: (480, 116), font_size: 20,
  color: text.secondary
flow: Row, at: (480, 292), gap: 90 {
  request: Step("1  Request", accent.info), opacity: 0
  check: Step("2  Cache Check", accent.primary), opacity: 0
  response: Step("3  Response", accent.success), opacity: 0
}
to_design: Arrow, from: (300, 292), to: (370, 292), stroke: text.muted, stroke_width: 3, opacity: 0
to_ship: Arrow, from: (590, 292), to: (660, 292), stroke: text.muted, stroke_width: 3, opacity: 0
note: Text("A cache miss continues upstream; a hit returns immediately."), at: (480, 438),
  font_size: 19, color: text.secondary, opacity: 0

fade_in(title) [350ms]
fade_in(subtitle) [350ms, delay: 120ms]
#0.5s
fade_in(request) [350ms]
#1.0s
fade_in(to_design) [300ms]
#1.25s
fade_in(check) [350ms]
#1.9s
fade_in(to_ship) [300ms]
#2.15s
fade_in(response) [350ms]
#2.9s
fade_in(note) [400ms]
```

### Default visual audit, round 1

```bash
cd /tmp/animatix-skill-e2e-run/scene
animatix audit cache_flow.amx --brief --run-dir runs/scene
```

Exit code: 0. Brief JSON excerpt:

```json
{
  "schema_version": 5,
  "kind": "audit.brief",
  "tier": "visual",
  "requested_tier": "visual",
  "round": 1,
  "passed": true,
  "gpu_unavailable": false,
  "source_sha256": "8f8287320f98b35142bfb0767c257f21794f20689ddc87dbce41824b4c1867c2",
  "summary": {
    "candidates": 21,
    "errors": 0,
    "infos": 21,
    "skipped": 5,
    "suppressed": 0,
    "waived": 0,
    "warnings": 0
  },
  "best_round": {
    "errors": 0,
    "round": 1,
    "source_snapshot": "runs/scene/round-1/source_snapshot",
    "warnings": 0
  },
  "storyboard": "runs/scene/round-1/storyboard.png"
}
```

`runs/scene/round-1/receipt.json` records `run.round: 1`, matching
`source_sha256`, and `run.best_round.round: 1`. The round directory contains
`receipt.json`, `source_snapshot/cache_flow.amx`, and `storyboard.png`.

### Deep audit, round 2

```bash
animatix audit cache_flow.amx --tier deep --brief --run-dir runs/scene
```

Exit code: 0. Brief JSON excerpt:

```json
{
  "schema_version": 5,
  "tier": "deep",
  "requested_tier": "deep",
  "round": 2,
  "passed": true,
  "gpu_unavailable": false,
  "source_sha256": "8f8287320f98b35142bfb0767c257f21794f20689ddc87dbce41824b4c1867c2",
  "summary": {
    "candidates": 21,
    "errors": 0,
    "infos": 21,
    "skipped": 1,
    "suppressed": 0,
    "waived": 0,
    "warnings": 0
  },
  "best_round": {
    "errors": 0,
    "round": 1,
    "source_snapshot": "runs/scene/round-1/source_snapshot",
    "warnings": 0
  },
  "storyboard": "runs/scene/round-2/storyboard.png"
}
```

`pipeline.deep_probe_renders` was 11 and `coverage.complete` was true.
`runs/scene/round-1/` was preserved: its receipt still reports `run.round: 1`,
`run.run_dir: runs/scene`, and `source_sha256: H1`. `runs/scene/round-2/` has its
own receipt (`run.round: 2`), snapshot, and storyboard. All three round
storyboards hash identically:
`6c5e273436a782f72810004db6b95aa23df7a6755e0a48b5630c524ecdda1e0c`.

### Frame verification, round 3

`frames-plan.json` was authored with an exact rational frame rate and five
checks:

```json
{
  "fps": "30000/1001",
  "checks": [
    {"frames": "0", "expect": "Dark stage; title and subtitle begin their entrance"},
    {"frames": "15", "expect": "Request card visible; first directional arrow begins after it"},
    {"frames": "45", "expect": "Request and cache-check visible; first arrow complete and second arrow not yet begun"},
    {"frames": "75", "expect": "All three stages and both arrows visible; explanatory note not yet revealed"},
    {"frames": "105", "expect": "All three stages, both arrows, title, subtitle and explanatory note visible"}
  ]
}
```

Plan SHA-256:
`1661ff3b95e7ef57f8df6518d25731049bb3c883f6fb5057c65600a7b198488d`.

```bash
animatix audit cache_flow.amx --verify-frames frames-plan.json \
  --run-dir runs/scene --brief
```

Exit code: 0. Brief JSON excerpt:

```json
{
  "schema_version": 5,
  "round": 3,
  "passed": true,
  "gpu_unavailable": false,
  "source_sha256": "8f8287320f98b35142bfb0767c257f21794f20689ddc87dbce41824b4c1867c2",
  "verify_frames": {
    "status": "passed",
    "error": null,
    "fps": "30000/1001",
    "frame_count": 5,
    "output_dir": "runs/scene/round-3/verify-frames",
    "plan_sha256": "1661ff3b95e7ef57f8df6518d25731049bb3c883f6fb5057c65600a7b198488d",
    "receipt_path": "runs/scene/round-3/verify-frames/receipt.json"
  }
}
```

The receipt (`schema_version: 1`) records these exact frames, rational times,
sample seconds, and hashes:

| Frame | Exact seconds | Sample seconds | SHA-256 |
| --- | --- | --- | --- |
| 0 | `0/1` | 0.0 | `8fcb340bc90827eaaba413465fdf41065f07d050f218b6da0d7a8ace2ba1d555` |
| 15 | `1001/2000` | 0.5005 | `019cd6984e100aa585e6007c83616618452bda1515ff78e535387690b3beb06f` |
| 45 | `3003/2000` | 1.5015 | `0c787c0b1f5ea566d9ec328352e7fd13289428d455f9346f78bbddbfb84eceaf` |
| 75 | `1001/400` | 2.5025 | `0c16ea70b10e9dfa7bb852126e44e654c0bea8eba0d4745d6e516cd8d597b63d` |
| 105 | `7007/2000` | 3.5035 | `b501946778f8bbfed1dbb7c28e559433f7d2c62b12f06ebf0663a08a2990ebc9` |

The verifier's PNG validation checks the terminal `IEND` chunk and decodes the
image buffer (`crates/animatix-cli/src/review/verify_frames.rs`,
`validate_png_file`); each frame also had its SHA-256 written to the receipt.
An independent PNG trailer check found `49454e44ae426082` (`IEND`) on every
file. Pillow and ImageMagick were not available for a second external decode.

### Delivery render

```bash
animatix render cache_flow.amx --time 4.9 -o delivered/cache_flow.png
```

Exit code: 0. Output: 62,713 bytes, 960x540,
SHA-256 `b501946778f8bbfed1dbb7c28e559433f7d2c62b12f06ebf0663a08a2990ebc9`.
That file is byte-identical to verified frame 105: the scene is fully settled
at both times.

Two render edge cases were recorded:

```bash
animatix render --help
# exit 0; the advertised subcommand list contains only `image`
animatix render cache_flow.amx --time 4.9 -o delivered/cache_flow.badext
# exit 2
# error: unsupported render output extension '.badext';
# expected .png, .webp, .mp4, .webm, .mov, or .gif
```

The bare file form, despite not being listed in `render --help`, succeeded and
produced the PNG above. No `.badext` file was created.

## Walkthrough 2: standalone component

### Authored input

`status_badge.amx` exposes the label as the essential positional parameter,
then tone, extent, and dot radius defaults. It exports the label text as
`pub default`, exposes label color and dot color, and provides the named
attachment port `port`.

```animatix
// Reusable status badge: label is the essential positional input; tone, size
// and dot radius have visible defaults. The label text is the default target.
pub component StatusBadge(label: Str, tone: Color = accent.success,
  extent: Vec2 = (186, 52), mark_radius: Num = 5) {
  pub default self.label.text as text
  pub self.label.color as ink
  pub self.dot.color as dot_ink

  pill: Row, size: extent, padding: (16, 0), gap: 10, align: "center",
    backdrop: true, backdrop_color: surface.primary,
    backdrop_radius: extent[1] / 2, backdrop_stroke: tone,
    backdrop_stroke_width: 2 {
    dot: Circle(mark_radius), color: tone
    label: Text(label), font_size: 20, color: text.primary
  }

  // Named attachment port on the badge's right edge, in component space.
  port: Circle(4), at: (extent[0] / 2, 0), color: tone
}
```

Source SHA-256:
`04a0efe2f1fb5823040d77e9866287f8d24d7762bdf38ceb74bbdd997ccbea6c`.

The caller imports the local component, renders one stationary instance and
one animated instance, mutates the label text, dot color, and placement, and
connects `stationary.port.right` to `animated.port.left`:

```animatix
import "./status_badge.amx"

config { canvas: (960, 400), colorscheme: "editorial-dark", duration: 4 }

#0s
heading: Text("Status badge: stationary and live"), at: (480, 64), font_size: 32,
  color: text.primary
stationary: StatusBadge("Ready"), at: (250, 210)
animated: StatusBadge("Queued", accent.warning), at: (690, 250), opacity: 0
link: Connector, from: stationary.port.right, to: animated.port.left,
  routing: "straight", stroke: text.muted, stroke_width: 2, opacity: 0
note: Text("Same import; one instance stays fixed while the other changes state."),
  at: (480, 340), font_size: 18, color: text.secondary, opacity: 0

fade_in(heading) [350ms]
#0.4s
fade_in(animated) [300ms]
#0.7s
fade_in(link) [250ms]
#1.4s
animated.text = "Synced"
animated.dot_ink = accent.success
animated.at = (690, 195) [0.55s, out]
#2.6s
fade_in(note) [300ms]
```

Source SHA-256:
`80731b04d1e39587f70406e7590796b7fb107cc7ce19fd6fd79a33a1ae28d595`.

### First attempt and repair

The first authoring attempt failed `animatix check caller.amx --format json`
with exit code 1 and six parse errors. The first reported error was:

```text
expected property, expression, found 'if'
  in actor declaration > component definition
```

It pointed at caller line 14 with an end line of 19, the span of the imported
component. The other five errors were parse-recovery reports on caller lines
4 and 5, immediately around the `title` actor declaration. The first attempt
also used a non-`pub` component and a conditional child inside the `Row`.

The repaired version made the component `pub`, replaced the conditional child
with an unconditional dot governed by the `mark_radius` default, removed the
`face` export, and renamed the caller's `title` actor to `heading`. This is the
version shown above. The exact combined fix cleared all six parse errors; the
first error's `if` span and the reserved `title`-like assignment recovery were
the observable failure modes.

### Check, audit, and render

```bash
cd /tmp/animatix-skill-e2e-run/component
animatix check caller.amx --format json
animatix audit caller.amx --brief --run-dir runs/component
animatix render caller.amx --time 3.5 -o delivered/caller.png
```

All three exited 0. `check` returned:

```json
{
  "errors": [],
  "passed": true
}
```

The audit brief returned:

```json
{
  "schema_version": 5,
  "kind": "audit.brief",
  "tier": "visual",
  "requested_tier": "visual",
  "round": 1,
  "passed": true,
  "gpu_unavailable": false,
  "source_sha256": "80731b04d1e39587f70406e7590796b7fb107cc7ce19fd6fd79a33a1ae28d595",
  "imports_sha256": {
    "/tmp/animatix-skill-e2e-run/component/status_badge.amx": "04a0efe2f1fb5823040d77e9866287f8d24d7762bdf38ceb74bbdd997ccbea6c"
  },
  "summary": {
    "candidates": 22,
    "errors": 0,
    "infos": 22,
    "skipped": 5,
    "suppressed": 0,
    "waived": 0,
    "warnings": 0
  },
  "best_round": {
    "errors": 0,
    "round": 1,
    "source_snapshot": "runs/component/round-1/source_snapshot",
    "warnings": 0
  },
  "storyboard": "runs/component/round-1/storyboard.png"
}
```

The audit also reported `next_action: visual_review`; that review is not
claimed here and remains pending with the coordinator. The render produced
`delivered/caller.png`, 48,028 bytes, 960x400, SHA-256
`be3e4c7e22be390f4c32a616c21dd0e65dea6bd04f2fb8cfad4c580a6b91ea52`.

## Walkthrough 3: rollback and the two-round repair cap

### `best_round` rollback

A clean copy of `cache_flow.amx` was placed at
`/tmp/animatix-skill-e2e-run/rollback/scene.amx` (H1:
`8f8287320f98b35142bfb0767c257f21794f20689ddc87dbce41824b4c1867c2`).

Round 1:

```bash
cd /tmp/animatix-skill-e2e-run/rollback
animatix audit scene.amx --brief --run-dir runs/rb
```

Exit code: 0. Result: `round: 1`, `passed: true`, `source_sha256: H1`,
`summary.errors: 0`, `summary.warnings: 0`, and:

```json
"best_round": {
  "errors": 0,
  "round": 1,
  "source_snapshot": "runs/rb/round-1/source_snapshot",
  "warnings": 0
}
```

The deliberate regression removed this real reveal from round 1's source:

```animatix
#1.25s
fade_in(check) [350ms]
```

The edited source hash became H2:
`55b3d676ab436f7df26000dc99ace52e02b8fb73e8ea3c4651a76dedf2c0ffbc`.

Round 2:

```bash
animatix audit scene.amx --brief --run-dir runs/rb
```

Exit code: 0 even though the audit did not pass; the brief sets
`passed: false` for warnings. Result:

```json
{
  "schema_version": 5,
  "round": 2,
  "passed": false,
  "source_sha256": "55b3d676ab436f7df26000dc99ace52e02b8fb73e8ea3c4651a76dedf2c0ffbc",
  "summary": {
    "candidates": 20,
    "errors": 0,
    "infos": 20,
    "skipped": 5,
    "suppressed": 0,
    "waived": 0,
    "warnings": 2
  },
  "best_round": {
    "errors": 0,
    "round": 1,
    "source_snapshot": "runs/rb/round-1/source_snapshot",
    "warnings": 0
  }
}
```

The two warnings were `actor.opacity-never-positive` on `check.name` and
`check.plate`, both with `max_effective_opacity: 0.0`. `runs/rb/round-1/` was
intact: its snapshot still hashed H1, while round 2 recorded H2 and a separate
`round-2/` directory. `best_round.round` remained 1 and its
`source_snapshot` pointed at round 1's saved source.

Restore and round 3:

```bash
cp runs/rb/round-1/source_snapshot/scene.amx scene.amx
animatix audit scene.amx --brief --run-dir runs/rb
```

The restored file hashed H1. Exit code: 0. Round 3 returned
`schema_version: 5`, `round: 3`, `passed: true`, `source_sha256: H1`,
`summary.errors: 0`, `summary.warnings: 0`. All three round directories remain
on disk.

### Two-round repair cap

The cap scene is deliberately constrained: a long unbroken label is placed in
a panel, but its `text_max_width` stays at 110 px. Round 1 source:

```animatix
config { canvas: (640, 360), colorscheme: "editorial-dark", duration: 3 }

#0s
frame: Rect((360, 78)), at: (320, 180), color: surface.primary,
  stroke: stroke.default, stroke_width: 2, corner_radius: 12
label: Text("CACHEHIT_0123456789_ABCDEF"), at: (320, 180), font_size: 28,
  color: text.primary, text_max_width: 110
```

Round 1 command:

```bash
cd /tmp/animatix-skill-e2e-run/cap
animatix audit scene.amx --brief --run-dir runs/cap
```

Exit code: 0; `passed: false` with one warning. The persistent finding was:

```json
{
  "code": "text.overflow",
  "actor": "label",
  "severity": "warning",
  "evidence": {
    "measured_width": 419.15234375,
    "overflow": "visible",
    "overflow_px": 309.15234375,
    "text_box_height_px": 24.5,
    "text_box_width_px": 419.15234375,
    "text_max_width": 110.0
  }
}
```

The tracked defect key is `(text.overflow, label)`. The source hash was
`c6c2e55bd059a451ce24d9ebe70b6e08e4990b6413e1e358a5754c4ea06bd146`.

Round 2 performed a focused repair attempt that moved the panel and label from
`(320, 180)` to `(312, 172)` while deliberately retaining the narrow text
constraint. Source hash:
`b01f18d90b7c9574e085bf660c013f755c07c3220a9afbd658087a159090b9c3`.

```bash
animatix audit scene.amx --brief --run-dir runs/cap
```

Exit code: 0; `passed: false` with one warning. The same `(code, target)` was
reported with identical evidence: `text.overflow` on `label`, measured width
`419.15234375`, `text_max_width` 110, overflow `309.15234375` px. Round 1's
snapshot remained hash `c6c2e55b...`; round 2's snapshot is `b01f18d9...`.
`best_round` remained round 1, whose one warning tied the later round.

Decision: stop at round 2. The skill's two-round cap permits two focused repair
rounds; when the same `(code, target)` persists, another positional tweak is
not a repair. The next action would be a design change (shorten the label,
raise `text_max_width`, or reduce font size), not a third blind repair round.
No `runs/cap/round-3/` was created.

## Blind-review staging

`/tmp/animatix-skill-e2e-blind/` contains exactly three files and no scene
source, plan, expectation, or prompt:

| File | Size | Dimensions | SHA-256 | Source |
| --- | --- | --- | --- | --- |
| `cache_flow.png` | 62,713 | 960x540 | `b501946778f8bbfed1dbb7c28e559433f7d2c62b12f06ebf0663a08a2990ebc9` | `scene/delivered/cache_flow.png` |
| `cache_flow_storyboard.png` | 575,227 | 1968x1828 | `6c5e273436a782f72810004db6b95aa23df7a6755e0a48b5630c524ecdda1e0c` | `scene/runs/scene/round-3/storyboard.png` |
| `caller.png` | 48,028 | 960x400 | `be3e4c7e22be390f4c32a616c21dd0e65dea6bd04f2fb8cfad4c580a6b91ea52` | `component/delivered/caller.png` |

The directory is intentionally left in place. The coordinator should run the
clean-context blind visual review against these files. No visual or blind
review result is recorded above; both statuses stay `pending_coordinator`.

## Verification gates

Before committing, the documentation and structure gates were run from the
worktree:

```bash
tools/ci/ci.sh gate structure doc-links ci-policy-tests content-sync workflows
nix develop --command tools/ci/ci.sh gate fmt
ls -la /tmp/animatix-skill-e2e-blind/
```

Results:

- `structure`: exit 0; 1337 files, 12478 functions, 0 allowlisted.
- `doc-links`: exit 0; 429 Markdown links checked, roadmap, stale-wording,
  code-path, and line-citation checks all passed.
- `ci-policy-tests`: exit 0.
- `content-sync`: exit 0; 187 AMX scene imports checked.
- `workflows`: exit 0; gate/job table parity verified.
- `fmt` under `nix develop`: exit 0.

`ls -la /tmp/animatix-skill-e2e-blind/` listed exactly the three PNGs in the
table above. The acceptance page was the only worktree change staged for the
commit; the isolated `/tmp` evidence and blind-review staging are external
artifacts.

## Coordinator visual review and clean-context blind review

After `b2d1d03f` staged `/tmp/animatix-skill-e2e-blind/`, the coordinator visually
inspected all three PNGs and launched a clean-context `research` subagent
(`c2e64153-8788-4d35-93ca-4294f805b089`) with **only** the three PNG paths and
neutral comprehension questions (zero `.amx` source, storyboard card, or
expected answer).

### Findings

1. **`cache_flow.png` & `cache_flow_storyboard.png` (`passed with notes`)**:
   - **Comprehension**: Blind reviewer accurately identified the three-stage cache
     lookup pipeline and transcribed every label verbatim (`Request → Cache → Response`,
     `A three-stage cache lookup path`, `1 Request`, `2 Cache Check`,
     `3 Response`, `A cache miss continues upstream; a hit returns immediately.`).
   - **Notes**: `Start: 0.00s` opens completely blank; `t = 2.15s` renders the
     second connector arrow before `3 Response` reveals; `2 Cache Check` sits
     slightly lower vertically than `1 Request` / `3 Response`; and the footer
     describes hit/miss branching while the graphic only depicts one linear path.
2. **`caller.png` (`failed` visual and blind review despite `audit: passed`)**:
   - **Severe overlap**: The connector arrow starts at `Ready`'s right-edge
     anchor, slants upward, and **passes straight through the `Synced` badge and
     across the lower half of the `Synced` label** to terminate at the yellow
     right-edge anchor dot instead of attaching to `Synced`'s left edge.
   - **State/alignment defects**: `Synced`'s outer border and right-edge anchor
     changed to yellow/gold while its inner status dot stayed mint-green, and
     the right pill sits slightly higher than the left pill.
   - **Takeaway**: Confirms why `audit` (`errors: 0, warnings: 0`) and visual/blind
     review must remain strictly separate gates; component anchor design should
     pair `left` / `right` ports so connecting `a.right -> b.left` never crosses
     the target pill.
