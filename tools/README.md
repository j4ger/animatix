# Workspace tools

Tool ownership follows the subsystem, not the implementation language.

- `ci/`: workspace gate registry, workflow/registry validation, dependency/security checks, and preflight. The public entry point is `tools/ci/ci.sh`.
- `git-hooks/`: opt-in staged `pre-commit` and `pre-push` hooks (`git config core.hooksPath tools/git-hooks`).
- `release/`: pure-sidecar cross-platform distribution (`sidecar-dist.sh`), CLI one-line installers (`install.sh`, `install.ps1`), web artifact packaging, and release verification.
- `quality/`: workspace structure, audit, rendering and performance checks.
- `content/`: source catalog, shared scene contracts and authoring helpers.
- `docs/`: documentation validation.
- `branding/`: assets shared by native applications and the website.
- `xtask/`: Cargo workspace developer commands (`cargo xtask baseline`, `cargo xtask gpu-budget`, `cargo xtask sync-docs`, `cargo xtask sync-theme`).

Web build, test, site, development and deployment tooling belongs to `web/tools/`. GUI-only packaging and screenshots belong to `crates/animatix-gui/tools/`; the hybrid benchmark owns its helpers in its own crate.

Cargo workspace and toolchain manifests stay at the repository root. Moving a tool must also update its CI ownership, SDK input fingerprint (where applicable), source archive inputs, and documentation. Run gates from the repository root in the shell specified by `tools/ci/ci.sh gates`.

## Speech transcript conversion

Convert Whisper JSON, Universal Speech JSON, SRT, or WebVTT to Animatix `.speech.json` using the native CLI:

```sh
animatix narration normalize captions.srt -o narration.speech.json
```

SRT timestamps apply to entire cues. Each word in the converted transcript inherits its cue's start and end times.

## Chapter narration

Use `animatix narration` (`build`, `audition`, `retake`, `voices`) to audition voices, assemble chapter audio and word timings, and retake individual sentences. [Chapter narration workflow](../docs/narration.md)

## Chapter video

Use `animatix render` (incremental chapter caching is automatic for multi-scene MP4s) to rebuild changed scenes and
assemble the MP4. [Incremental chapter export](../docs/contributing.md#incremental-chapter-export)
