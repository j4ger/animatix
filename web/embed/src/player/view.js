import { playerLabels } from "./labels.js";
import { releasePreparedBundle } from "./video.js";
import * as core from "./core.js";
const {
  FRAME_RATE, DEBUG_BY_URL, REDUCED_MOTION,
  SAVE_DATA, FADE_EACH, ICONS, instances, QUALITY_STEPS,
  SLOW_TICK_MS, FAST_TICK_MS, setQualityStep, tick, ensureLoop, SCROLL_SETTLE_MS,
  LOAD_MAX_DEFER_MS, LOAD_RETRY_MS, LOAD_STALL_MS, pumpLoads, enqueueLoad, dequeueLoad,
  ASPECTS, arbitrateConcurrency,
} = core;
import { AmxPlayerBase } from "./base.js";
import { buildDiagnosticError, cancellationError, dispatchPlayerError, mergeSourceDiagnostics, playerError } from "./errors.js";
import {
  fetchFontFace, fetchOverlayFont, fetchPreparedAssets, fetchMissingModules, fetchSource,
} from "./runtime.js";
import { selectFontFaces } from "./font-selection.js";
import { timelineStyles } from "./timeline.js";

// Debounce build-time overrides so slider drags do not repeatedly block on
// synchronous WASM rebuilds.
const VARS_DEBOUNCE_MS = 150;

/// Warn on malformed data-vars and build with the scene's own defaults.
function parseVarsAttribute(raw) {
  if (!raw) return {};
  let parsed;
  try {
    parsed = JSON.parse(raw);
  } catch (err) {
    console.warn(`amx-player: data-vars is not valid JSON (${err.message})`);
    return {};
  }
  if (!parsed || typeof parsed !== "object" || Array.isArray(parsed)) {
    console.warn("amx-player: data-vars must be a JSON object of name -> number|string");
    return {};
  }
  return parsed;
}

/// Reject unsupported scalars here so authors see a console warning instead
/// of an engine tracing warning the browser would drop.
function scalarVars(vars) {
  const scalars = {};
  for (const [name, value] of Object.entries(vars)) {
    const usable =
      typeof value === "number"
        ? Number.isFinite(value)
        : typeof value === "string" || typeof value === "boolean";
    if (usable) {
      scalars[name] = value;
    } else {
      console.warn(
        `amx-player: var '${name}' is not a finite number, string or boolean — dropped`,
      );
    }
  }
  return scalars;
}

export class AmxPlayerView extends AmxPlayerBase {
  _renderSkeleton() {
    // Reserve aspect and control space before lazy loading to avoid reflow.
    this._stage = document.createElement("div");
    this._stage.className = "stage";
    const title = this.getAttribute("title") || "";
    const style = document.createElement("style");
    style.textContent = `
      :host { display: block; position: relative; overflow: hidden; container-type: inline-size;
              border-radius: 8px; background: #0a0f17; }
      ${timelineStyles}
      .stage { position: relative; overflow: hidden; }
      .frame-diagnostic {
        position: absolute; z-index: 4; inset: 8px 8px auto;
        padding: 5px 8px; border-radius: 6px; pointer-events: none;
        background: #331d20; color: #ffe4e4; font: 12px/1.35 system-ui, sans-serif;
        overflow: hidden; white-space: nowrap; text-overflow: ellipsis;
      }
      .skeleton {
        position: absolute; inset: 0;
        display: flex; align-items: center; justify-content: center;
        background: linear-gradient(120deg, #0a0f17 40%, #141c28 50%, #0a0f17 60%);
        background-size: 300% 100%;
        animation: shimmer 2.2s linear infinite;
        color: #808fa6; font: 13px/1.4 system-ui, sans-serif;
        transition: opacity 0.28s cubic-bezier(0.2, 0, 0, 1);
      }
      .skeleton.fade-out { opacity: 0; pointer-events: none; }
      .skeleton-badge {
        display: inline-flex; align-items: center; gap: 8px;
        background: rgba(5,8,12,0.65); border: 1px solid rgba(255,255,255,0.1);
        border-radius: 20px; padding: 6px 14px; font: 12px system-ui, sans-serif;
        color: #c7cfd9;
      }
      .skeleton-spinner {
        width: 12px; height: 12px; border: 2px solid rgba(245,185,66,0.25);
        border-top-color: #f5b942; border-radius: 50%;
        animation: spin 0.8s linear infinite; display: none;
      }
      .skeleton.loading .skeleton-spinner { display: inline-block; }
      @keyframes spin { to { transform: rotate(360deg); } }
      @keyframes shimmer { to { background-position: -300% 0; } }
      canvas { position: absolute; inset: 0; width: 100%; height: 100%;
               display: block; object-fit: contain; }
      .hud-flash {
        position: absolute; left: 50%; top: 50%;
        transform: translate(-50%, -50%) scale(0.85);
        width: 64px; height: 64px; border-radius: 50%;
        background: rgba(5,8,12,0.75); border: 1px solid rgba(245,185,66,0.45);
        color: #f5b942; display: flex; align-items: center; justify-content: center;
        pointer-events: none; opacity: 0;
        transition: opacity 0.3s ease-out, transform 0.3s cubic-bezier(0.16, 1, 0.3, 1);
        z-index: 5;
      }
      .hud-flash.show { opacity: 1; transform: translate(-50%, -50%) scale(1.15); }
      .hud-flash svg { width: 26px; height: 26px; display: block; }
      .hud-skip {
        position: absolute; top: 50%; transform: translateY(-50%);
        padding: 6px 14px; border-radius: 18px;
        background: rgba(5,8,12,0.85); border: 1px solid rgba(255,255,255,0.15);
        color: #f5b942; font: 12px ui-monospace, monospace;
        pointer-events: none; opacity: 0;
        transition: opacity 0.25s, transform 0.25s; z-index: 5;
      }
      .hud-skip.left { left: 10%; }
      .hud-skip.right { right: 10%; }
      .hud-skip.show { opacity: 1; }
      .veil {
        position: absolute; inset: 0; display: flex; flex-direction: column;
        align-items: center; justify-content: center; gap: 10px;
        color: #8b96a7; font: 13px/1.4 system-ui, sans-serif;
        background: rgba(13,16,22,0.75); opacity: 0; transition: opacity .3s;
        pointer-events: none; text-align: center; padding: 16px;
      }
      .veil.show { opacity: 1; pointer-events: auto; }
      .veil.error { color: #ef6a6a; }
      .veil .retry-btn {
        margin-top: 8px; padding: 6px 16px; border-radius: 6px;
        border: 1px solid rgba(255,255,255,0.25); background: rgba(255,255,255,0.12);
        color: #fff; cursor: pointer; font: 12px system-ui, sans-serif;
        transition: background 0.15s;
      }
      .veil .retry-btn:hover { background: rgba(255,255,255,0.22); }
      .playbtn {
        position: absolute; left: 50%; top: 50%;
        transform: translate(-50%, -50%);
        width: 52px; height: 52px; border-radius: 50%;
        border: 1px solid rgba(245,185,66,.5); background: rgba(245,185,66,.14);
        color: #f5b942; cursor: pointer; display: none;
        align-items: center; justify-content: center; padding: 0;
      }
      .playbtn.show { display: flex; }
      .playbtn svg { display: block; }
      .strip {
        border-top: 1px solid var(--amx-player-line, rgba(255,255,255,.07));
        background: var(--amx-player-surface, #0a0f17);
        user-select: none; -webkit-user-select: none;
      }
      :is(.strip, .track):focus-visible { outline: 2px solid var(--amx-player-accent, #f5b942); outline-offset: -2px; border-radius: 6px; }
      .strip-btn {
        width: 36px; height: 36px; flex: none;
        border: none; border-radius: 8px; background: none;
        color: var(--amx-player-muted, #c7cfd9); cursor: pointer; padding: 0;
        display: flex; align-items: center; justify-content: center;
        transition: background 0.15s, color 0.15s;
      }
      .strip-btn:hover { background: var(--amx-player-highlight, rgba(255,255,255,.14)); color: var(--amx-player-ink, #e8edf4); }
      .strip-btn:focus-visible { outline: 2px solid var(--amx-player-accent, #f5b942); }
      .strip-btn svg { width: 18px; height: 18px; display: block; }
      .track { touch-action: none; }
      .stage.blackout canvas { opacity: 0 !important; }
      .scrub-pill {
        position: absolute; bottom: 100%;
        left: clamp(3.5rem, var(--amx-peek-position, 50%), calc(100% - 3.5rem));
        transform: translate(-50%, -12px);
        background: var(--amx-player-surface, rgba(10,15,23,0.92)); border: 1px solid var(--amx-player-line, rgba(255,255,255,0.18));
        box-shadow: 0 4px 12px rgba(0,0,0,0.4);
        color: var(--amx-player-ink, #e8edf4); font: 11px/1.3 ui-monospace, monospace;
        padding: 3px 8px; border-radius: 6px; white-space: nowrap;
        pointer-events: none; opacity: 0; transition: opacity 0.15s;
        z-index: 10;
      }
      .scrub-pill.show { opacity: 1; }
      .chip {
        flex: none;
        color: var(--amx-player-muted, #c7cfd9); font: 12px ui-monospace, monospace; white-space: nowrap;
        font-variant-numeric: tabular-nums;
        background: var(--amx-player-highlight, rgba(5,8,12,.55)); border-radius: 6px; padding: 3px 8px;
        pointer-events: none;
      }
      .chip.dbg { color: #8ab4f8; background: rgba(5,8,12,.8); white-space: normal; }
      .speed {
        flex: none; width: 44px; height: 36px;
        border: none; border-radius: 8px; background: none;
        color: var(--amx-player-muted, #c7cfd9); cursor: pointer; padding: 0;
        font: 12px ui-monospace, monospace;
        display: flex; align-items: center; justify-content: center;
      }
      .speed:hover { background: var(--amx-player-highlight, rgba(255,255,255,.14)); color: var(--amx-player-ink, #e8edf4); }
      .speed:focus-visible { outline: 2px solid var(--amx-player-accent, #f5b942); }
      @media (pointer: coarse) {
        .strip-btn { width: 44px; height: 44px; }
        .strip-btn svg { width: 22px; height: 22px; }
        .speed { width: 48px; height: 44px; }
        .scrub-pill {
          transform: translate(-50%, -46px);
          font-size: 13px; padding: 5px 10px; border-radius: 8px;
        }
      }
      @container (max-width: 28rem) {
        .chip { font-size: 11px; padding: 2px 6px; }
      }
    `;
    this.shadowRoot.replaceChildren(style, this._stage);
    this._skeleton = document.createElement("div");
    this._skeleton.className = "skeleton";
    const badge = document.createElement("div");
    badge.className = "skeleton-badge";
    const spinner = document.createElement("span");
    spinner.className = "skeleton-spinner";
    const titleSpan = document.createElement("span");
    titleSpan.className = "skeleton-title";
    titleSpan.textContent = title ? `${title}` : playerLabels(this.lang).scene;
    badge.append(spinner, titleSpan);
    this._skeleton.appendChild(badge);
    this._stage.appendChild(this._skeleton);

    this._canvas = document.createElement("canvas");
    this._canvas.width = 1280;
    this._canvas.height = 720;
    this._canvas.hidden = true;

    this._hudFlash = document.createElement("div");
    this._hudFlash.className = "hud-flash";
    this._stage.appendChild(this._hudFlash);

    this._hudSkip = document.createElement("div");
    this._hudSkip.className = "hud-skip";
    this._stage.appendChild(this._hudSkip);

    this._frameDiagnosticStatus = document.createElement("div");
    this._frameDiagnosticStatus.className = "frame-diagnostic";
    this._frameDiagnosticStatus.setAttribute("role", "status");
    this._stage.appendChild(this._frameDiagnosticStatus);
    this._resetFrameDiagnostics();

    this._veil = document.createElement("div");
    this._veil.className = "veil";

    this._playbtn = document.createElement("button");
    this._playbtn.className = "playbtn";
    this._playbtn.setAttribute("aria-label", playerLabels(this.lang).play);
    this._playbtn.innerHTML = ICONS.playBig;
    this._playbtn.addEventListener("click", () => this.play());

    this._controls = null;
    this._marks = null;
    this._applyFit();
  }

  _resetFrameDiagnostics() {
    this._frameDiagnosticSnapshot = null;
    this._frameDiagnosticTime = undefined;
    this._frameDiagnosticKey = "";
    const status = this._frameDiagnosticStatus;
    if (status) {
      status.hidden = true;
      status.textContent = "";
    }
  }

  _showVeil(text, isError) {
    // no-veil lets a custom poster show through without hiding error messages.
    if (!isError && this.hasAttribute("no-veil")) return;
    this._veil.className = `veil show${isError ? " error" : ""}`;
    this._veil.replaceChildren();
    const msg = document.createElement("div");
    msg.textContent = text;
    this._veil.appendChild(msg);
    if (isError) {
      const retry = document.createElement("button");
      retry.type = "button";
      retry.className = "retry-btn";
      retry.textContent = playerLabels(this.lang).retry;
      retry.addEventListener("click", () => this._resetForReload());
      this._veil.appendChild(retry);
    }
    if (!this._veil.isConnected) this.shadowRoot.appendChild(this._veil);
  }

  _hideVeil() {
    this._veil.className = "veil";
  }

  _triggerHud(iconSvg) {
    if (!this._hudFlash) return;
    this._hudFlash.innerHTML = iconSvg;
    this._hudFlash.classList.remove("show");
    void this._hudFlash.offsetWidth; // re-trigger animation
    this._hudFlash.classList.add("show");
    clearTimeout(this._hudTimer);
    this._hudTimer = setTimeout(() => {
      this._hudFlash?.classList.remove("show");
    }, 320);
  }

  _triggerSkipHud(text, isRight) {
    if (!this._hudSkip) return;
    this._hudSkip.className = `hud-skip ${isRight ? "right" : "left"} show`;
    this._hudSkip.textContent = text;
    clearTimeout(this._skipHudTimer);
    this._skipHudTimer = setTimeout(() => {
      this._hudSkip?.classList.remove("show");
    }, 450);
  }

  // ── loop timing ─────────────────────────────────────────────────

  _looping() {
    return this.hasAttribute("loop") || this._loop === true;
  }

  /// A loop's hold rests on the finished frame before restarting the build-up.
  _configureCycle() {
    const attr = this.getAttribute("hold");
    const parsed = attr === null ? NaN : Number(attr);
    const hold = Number.isFinite(parsed) && parsed >= 0 ? Math.min(parsed, 30) : 0.7;
    this._holdSeconds = hold;
    this._cycle = this._duration + hold;
    // Both dissolves live inside the rest window and never eat the timeline.
    this._fade = hold > 0 ? Math.min(FADE_EACH, hold / 2, this._duration / 4) : 0;
  }

  /// Canvas opacity at the current cycle position.
  _loopAlpha() {
    if (!this._playing || !this._looping() || this._fade <= 0) return 1;
    if (this._time < this._fade) return this._time / this._fade;
    const fadeOutStart = this._cycle - this._fade;
    if (this._time > fadeOutStart) return Math.max(0, (this._cycle - this._time) / this._fade);
    return 1;
  }

  // ── lifecycle ───────────────────────────────────────────────────

  _setupObserver() {
    this._observer = new IntersectionObserver(
      (entries) => {
        for (const entry of entries) {
          this._visible = entry.isIntersecting;
          if (this._visible && this._state === "idle") this._maybeStartLoading();
          if (!this._visible && this._playing) this._pauseForVisibility();
          // Resume observer pauses first; the sealed fallback is then a no-op.
          if (this._visible) this._resumeFromVisibility();
          // Sealed autoplay has no visible control and must resume on re-entry.
          if (this._visible && this._isSealed() && !this._playing) this._resumeSealed();
        }
        // Elect now: a new figure entering view should not wait for the next
        // 500 ms budget window. Read layout once per observer batch.
        if (core.maxPlaying() !== Infinity) arbitrateConcurrency();
      },
      { rootMargin: "50px" },
    );
    this._observer.observe(this);
  }

  /// Resume a sealed autoplay embed without overriding reduced-motion/save-data.
  _resumeSealed() {
    if (this._state !== "ready" || !this.hasAttribute("autoplay")) return;
    if (REDUCED_MOTION || SAVE_DATA) return;
    this.play();
  }

  _shouldAutoplay() {
    return this.hasAttribute("autoplay") && !REDUCED_MOTION && !SAVE_DATA;
  }

  _fontUrls() {
    const raw = this.getAttribute("data-fonts");
    if (!raw) return [];
    const seen = new Set();
    const urls = [];
    for (const value of raw.split(/\s+/).filter(Boolean)) {
      try {
        const url = new URL(value, document.baseURI).href;
        if (!seen.has(url)) {
          seen.add(url);
          urls.push(url);
        }
      } catch (err) {
        console.warn(`amx-player: invalid font URL '${value}' skipped (${err.message})`);
      }
    }
    return urls;
  }

  async _prepareDocument(runtime, source, sceneSrc, vars, signal, initialModules = null) {
    const sourceUrl = new URL(sceneSrc, document.baseURI).href;
    vars = scalarVars(vars ?? {});
    const modules = new Map(initialModules ?? []);
    let prepared;
    let analysis;
    for (let round = 0; round < 32; round += 1) {
      if (signal?.aborted) throw cancellationError();
      try {
        prepared = runtime.module.prepare_source(source, Object.fromEntries(modules), vars, sourceUrl);
      } catch (error) {
        throw playerError(error, "build");
      }
      try {
        analysis = prepared.analysis();
      } catch (error) {
        prepared.free?.();
        throw playerError(error, "build");
      }
      const missing = analysis.missing_imports ?? [];
      if (!missing.length) break;
      const pending = missing.filter((path) => !modules.has(path));
      if (!pending.length) {
        prepared.free?.();
        throw playerError(new Error(`import analysis did not close: ${pending.join(", ") || missing.join(", ")}`), "build");
      }
      try {
        await fetchMissingModules(pending, sourceUrl, modules, signal);
      } catch (error) {
        prepared.free?.();
        throw playerError(error, "resource");
      }
      prepared.free?.();
      prepared = null;
    }
    if (!prepared || analysis?.missing_imports?.length) {
      prepared?.free?.();
      throw playerError(new Error("import graph exceeded the 32-module preparation limit"), "build");
    }
    let editorDiagnostics = [];
    if (this.hasAttribute("data-editor-diagnostics")) {
      // The last successful snapshot can provide imports while the draft
      // contains a parse error; it must never substitute for actual fetches.
      const previous = this._loadedBundle?.sourceUrl === sourceUrl ? this._loadedBundle.modules : [];
      const knownModules = Object.fromEntries([...previous, ...modules]);
      try {
        editorDiagnostics = runtime.module.editor_diagnostics(source, knownModules);
      } catch (error) {
        prepared.free?.();
        throw playerError(error, "build");
      }
    }
    if (!analysis.ok) {
      const error = buildDiagnosticError(mergeSourceDiagnostics(analysis.diagnostics, editorDiagnostics), "source analysis failed");
      prepared.free?.();
      throw playerError(error, "resource");
    }

    const videos = new Map();
    try {
      await runtime.ensureCapabilities(Number(analysis.required_features ?? 0) >>> 0);
      const assets = await fetchPreparedAssets(
        runtime, analysis.assets ?? [], signal, videos, this.hasAttribute("data-project-export"),
      );
      const textAssets = (analysis.assets ?? []).filter((asset) => asset?.kind === "text" || asset?.kind === "source-text");
      if (textAssets.length) {
        if (typeof prepared.prepare_transcripts !== "function") {
          throw playerError(
            new Error("runtime does not support external transcript preparation; rebuild the SDK"),
            "version",
          );
        }
        const assetsById = new Map(assets.map((asset) => [asset.id, asset.payload]));
        const transcriptIds = textAssets.map((asset) => asset.id);
        const transcriptTexts = transcriptIds.map((id) => {
          const text = assetsById.get(id);
          if (typeof text !== "string") {
            throw playerError(new Error(`transcript asset '${id}' was not downloaded as text`), "resource");
          }
          return text;
        });
        try {
          prepared.prepare_transcripts(transcriptIds, transcriptTexts);
          analysis = prepared.analysis();
        } catch (error) {
          throw playerError(error, "resource");
        }
        if (!analysis?.ok) {
          const error = new Error(
            analysis?.diagnostics?.find((diagnostic) => diagnostic.severity === "error")?.message
              ?? "transcript analysis failed",
          );
          error.diagnostics = analysis?.diagnostics ?? [];
          throw playerError(error, "resource");
        }
      }
      const projectFontsOnly = analysis.fonts?.project_only === true;
      const fontFaces = projectFontsOnly ? [] : selectFontFaces(runtime, analysis.fonts ?? {});
      const defaultFonts = await Promise.all(fontFaces.map((face) => fetchFontFace(runtime, face, signal)));
      const overlayFonts = projectFontsOnly ? [] : await Promise.all(this._fontUrls().map((url) => fetchOverlayFont(runtime, url, signal)));
      return { prepared, analysis, editorDiagnostics, assets, videos, fontBytes: [...defaultFonts, ...overlayFonts], sourceUrl, modules, vars };
    } catch (error) {
      releasePreparedBundle({ prepared, videos });
      const normalized = playerError(error, "resource");
      if (editorDiagnostics.length && normalized.kind !== "cancel") {
        normalized.diagnostics = mergeSourceDiagnostics(normalized.diagnostics, editorDiagnostics);
      }
      throw normalized;
    }
  }

  _buildPrepared(player, bundle) {
    const assetIds = bundle.assets.map((asset) => asset.id);
    const assetPayloads = bundle.assets.map((asset) => asset.payload);
    return bundle.prepared.build(player, assetIds, assetPayloads, bundle.fontBytes, this._quality());
  }

  /// Replace the scene from edited text and return build diagnostics.
  /// Reuse the player/resources; failures carry .diagnostics and leave the
  /// previous document playing.
  async _reloadFromAttributes(reason) {
    const operation = this._beginOperation();
    const { generation, controller } = operation;
    clearTimeout(this._varsTimer);
    this._varsTimer = null;
    try {
      const src = reason === "src" ? this.getAttribute("src") : this._loadedBundle.sourceUrl;
      if (!src) throw playerError(new Error("scene src is required"), "resource");
      const text = reason === "src" ? await fetchSource(src, controller.signal) : this._loadedSource;
      if (!this._isCurrentOperation(generation)) throw cancellationError("Operation superseded");
      const diagnostics = await this._applySource(text, src, operation);
      if (!this._isCurrentOperation(generation)) throw cancellationError("Operation superseded");
      this.dispatchEvent(new CustomEvent("amxready", { bubbles: true }));
      return diagnostics;
    } catch (error) {
      if (!this._isCurrentOperation(generation)) throw cancellationError("Operation superseded", error);
      const normalized = playerError(error, "resource");
      if (normalized.kind !== "cancel") this._settleVarsWaiters(normalized);
      throw normalized;
    } finally {
      if (generation === this._operationGeneration) this._operationController = null;
    }
  }

  /// A detached copy of the most recent successful source build diagnostics.
  get buildDiagnostics() {
    return structuredClone(this._buildDiagnostics);
  }

  /// Files resolved for the last successfully installed source. Bundled SDK fonts
  /// are not scene dependencies; authored fonts are listed among the assets.
  get sourceDependencies() {
    const bundle = this._loadedBundle;
    if (!bundle) return null;
    return {
      modules: [...bundle.modules.keys()],
      assets: (bundle.analysis.assets ?? []).map(asset => asset.url),
    };
  }

  /// Snapshot the installed source graph for a caller relocating the document.
  /// Re-analyze at the new URL so absolute asset references cannot masquerade
  /// as files that will work from a different project directory.
  sourceProject(source, relocatedEntry) {
    const bundle = this._loadedBundle;
    if (!bundle || !this.hasAttribute("data-project-export") || source !== this._loadedSource) return null;
    const prepared = this._runtime.module.prepare_source(
      source, Object.fromEntries(bundle.modules), bundle.vars, relocatedEntry,
    );
    try {
      const relocated = prepared.analysis();
      if (!relocated.ok || relocated.missing_imports?.length) return null;
      const payloads = new Map(bundle.assets.map(asset => [asset.id, asset.bytes ?? asset.payload]));
      return {
        modules: [...bundle.modules],
        assets: (bundle.analysis.assets ?? []).map(({id, url, kind}) => {
          const payload = payloads.get(id);
          const data = payload instanceof Uint8Array
            ? {byteLength: payload.byteLength, copyBytes: () => payload.slice()} : undefined;
          return {url, kind, data};
        }),
        relocatedAssets: (relocated.assets ?? []).map(({url, kind}) => ({url, kind})),
      };
    } finally {
      prepared.free?.();
    }
  }

  async applySource(text) {
    return this._applySource(text, this._loadedBundle?.sourceUrl ?? this.getAttribute("src"));
  }

  async _applySource(text, sceneSrc, operation = null) {
    if (this._destroyed) throw cancellationError("Player destroyed");
    if (this._state !== "ready" || !this._player) {
      throw playerError(new Error("the player has not finished loading yet"), "build");
    }
    clearTimeout(this._varsTimer);
    this._varsTimer = null;
    const { generation, controller } = operation ?? this._beginOperation();
    const runtime = this._runtime;
    let candidate;
    try {
      const vars = scalarVars(this._varsObject());
      candidate = await this._prepareDocument(runtime, text, sceneSrc, vars, controller.signal);
      if (!this._isCurrentOperation(generation)) throw cancellationError("Operation superseded");
      const result = this._buildPrepared(this._player, candidate);
      const diags = mergeSourceDiagnostics(result?.diagnostics, candidate.editorDiagnostics);
      if (!result?.ok) throw this._buildError(diags);
      if (!this._isCurrentOperation(generation)) throw cancellationError("Operation superseded");
      const oldBundle = this._loadedBundle;
      this._installDocument(result);
      this._buildDiagnostics = diags;
      this._loadedSource = text;
      this._loadedBundle = candidate;
      this._committedVars = { ...candidate.vars };
      this._runtimeInputs = {};
      candidate = null;
      if (this._playing) {
        this._time = 0;
        this._restTime = 0;
      } else {
        this._restTime = this._duration;
        this._time = this._duration;
      }
      this._renderScene();
      releasePreparedBundle(oldBundle);
      this._settleVarsWaiters(null, diags);
      return diags;
    } catch (error) {
      releasePreparedBundle(candidate);
      if (!this._isCurrentOperation(generation)) throw cancellationError("Operation superseded", error);
      const normalized = playerError(error, "build");
      if (normalized.kind !== "cancel") this._settleVarsWaiters(normalized);
      throw normalized;
    } finally {
      if (generation === this._operationGeneration) this._operationController = null;
    }
  }

  _buildError(diags) {
    return buildDiagnosticError(diags);
  }

  /// Install the new extent, landmarks, and raster scale. Both rebuild paths
  /// use this; their callers decide where the playhead lands.
  _installDocument(result) {
    this._resetFrameDiagnostics();
    this._duration = Math.max(result.duration_s, 0.05);
    if (result.width && result.height) {
      this._canvas.width = Math.round(result.width);
      this._canvas.height = Math.round(result.height);
      if (this._fit() === "contain") {
        this._stage.style.aspectRatio = `${this._canvas.width} / ${this._canvas.height}`;
      }
    }
    this._setTimelineMarkers(result.markers);
    this._pausePoints = Array.isArray(result.pause_points)
      ? result.pause_points.slice().sort((a, b) => a - b)
      : [];
    this._configureCycle();
    const strip = this.shadowRoot?.querySelector(".strip");
    if (strip) strip.setAttribute("aria-valuemax", String(this._duration));
    const track = this.shadowRoot?.querySelector(".track");
    if (track) track.setAttribute("aria-valuemax", String(this._duration));
    // Keep drawn landmark marks in sync with the new snapping targets.
    this._renderMarks();
    // A successful rebuild changes pixels even at the same playhead.
    this._invalidateRestFrame();
    // The caller installs the new resources and playhead before drawing.
    this._applyRenderScale(true, { redraw: false });
  }

  // ── build-time variables (`data-vars` / `setVars`) ────────────────

  /// Merged build-time overrides; null means read the declared attribute on demand.
  _varsObject() {
    if (this._vars) return this._vars;
    return parseVarsAttribute(this.getAttribute("data-vars"));
  }

  /// Attribute writes replace, rather than merge, accumulated setVars values.
  _varsFromAttribute() {
    this._vars = parseVarsAttribute(this.getAttribute("data-vars"));
  }

  /// Merge build-time overrides and asynchronously rebuild the scene. Calls
  /// within the debounce window share the same eventual result.
  setVars(obj) {
    if (this._destroyed) return Promise.reject(cancellationError("Player destroyed"));
    if (!this.getAttribute("src")) return Promise.reject(playerError(new Error("setVars requires a scene src"), "build"));
    if (!obj || typeof obj !== "object" || Array.isArray(obj)) {
      return Promise.reject(playerError(new TypeError("setVars expects an object of name -> number|string"), "build"));
    }
    this._vars = { ...this._varsObject(), ...obj };
    if (this._backendSuspended) {
      return new Promise((resolve, reject) => this._varsWaiters.push({ resolve, reject }));
    }
    if (this._state === "loading") {
      this._resetForReload();
    } else if (this._state === "ready") {
      this._cancelOperation();
    }
    const promise = new Promise((resolve, reject) => this._varsWaiters.push({ resolve, reject }));
    this._scheduleVarsRebuild();
    return promise;
  }

  /// Replace the complete live scalar input snapshot and redraw at the current
  /// playhead. Unlike `setVars`, this does not rebuild the document: the engine
  /// resolves these values as a read-only overlay on every evaluated frame.
  setInputs(obj) {
    if (this._destroyed) throw cancellationError("Player destroyed");
    if (this._state !== "ready" || !this._player) {
      throw playerError(new Error("setInputs requires a loaded scene"), "build");
    }
    if (!obj || typeof obj !== "object" || Array.isArray(obj)) {
      throw playerError(new TypeError("setInputs expects an object of name -> finite number"), "build");
    }

    // Wasm validates the entire input snapshot before any commit or redraw.
    this._player.set_inputs(obj);
    this._runtimeInputs = { ...obj };
    this._invalidateRestFrame();
    this._renderScene();
  }

  /// Remove every live input override so the frame-time drivers resume.
  clearInputs() {
    if (this._destroyed) throw cancellationError("Player destroyed");
    if (arguments.length !== 0) {
      throw playerError(new TypeError("clearInputs does not accept names; it clears the full input snapshot"), "build");
    }
    if (this._state !== "ready" || !this._player) {
      throw playerError(new Error("clearInputs requires a loaded scene"), "build");
    }

    this._player.clear_inputs();
    this._runtimeInputs = {};
    this._invalidateRestFrame();
    this._renderScene();
  }

  /// Copy the declared overrides plus any setVars merges.
  get vars() {
    return { ...(this._state === "ready" ? this._committedVars : this._varsObject()) };
  }

  _scheduleVarsRebuild(dispatchFailure = false) {
    clearTimeout(this._varsTimer);
    this._varsTimer = null;
    if (this._state === "error") {
      this._resetForReload();
      return;
    }
    if (this._state !== "ready") return;
    this._varsTimer = setTimeout(() => {
      this._varsTimer = null;
      this._rebuildWithVars().then(
        (diags) => this._settleVarsWaiters(null, diags),
        (error) => {
          if (error?.name === "AbortError") return;
          const normalized = playerError(error, "build");
          this._settleVarsWaiters(normalized);
          console.warn(`amx-player: variable rebuild failed (${normalized.message})`);
          if (dispatchFailure) dispatchPlayerError(this, this.getAttribute("src"), normalized, "build");
        },
      );
    }, VARS_DEBOUNCE_MS);
  }

  _settleVarsWaiters(error, value) {
    if (error && this._state === "ready") this._vars = { ...this._committedVars };
    const waiters = this._varsWaiters.splice(0);
    for (const waiter of waiters) error ? waiter.reject(error) : waiter.resolve(value);
  }

  /// Settle variables submitted while the first document was loading.
  _syncVars() {
    if (this._varsWaiters.length) this._settleVarsWaiters(null, this._loadedBundle?.analysis?.diagnostics ?? []);
  }

  async _rebuildWithQuality() {
    if (this._state !== "ready" || !this._player || !this._loadedBundle) return;
    const generation = this._cancelOperation();
    const duration = this._duration;
    const fraction = duration > 0 ? Math.min(Math.max(this._time / duration, 0), 1) : 0;
    const result = this._buildPrepared(this._player, this._loadedBundle);
    if (!this._isCurrentOperation(generation)) throw cancellationError("Operation superseded");
    const diagnostics = result?.diagnostics ?? [];
    if (!result?.ok) throw this._buildError(diagnostics);
    this._installDocument(result);
    this._runtimeInputs = {};
    this._time = fraction * this._duration;
    this._restTime = this._time;
    this._renderScene();
    this._syncControls();
  }

  async _rebuildWithVars() {
    const player = this._player;
    if (this._state !== "ready" || !player) return [];
    if (this._loadedSource === null) throw new Error("no prepared source to rebuild");
    const { generation, controller } = this._beginOperation();
    const source = this._loadedSource;
    const sceneSrc = this._loadedBundle.sourceUrl;
    const vars = scalarVars(this._varsObject());

    const previousDuration = this._duration;
    const previousTime = Math.min(this._time, previousDuration);
    const frac =
      previousDuration > 0 ? Math.min(Math.max(previousTime / previousDuration, 0), 1) : 0;

    let candidate;
    try {
      candidate = await this._prepareDocument(
        this._runtime, source, sceneSrc, vars, controller.signal, this._loadedBundle?.modules,
      );
      if (!this._isCurrentOperation(generation)) throw cancellationError("Operation superseded");
      const result = this._buildPrepared(player, candidate);
      const diags = mergeSourceDiagnostics(result?.diagnostics, candidate.editorDiagnostics);
      if (!result?.ok) throw this._buildError(diags);
      if (!this._isCurrentOperation(generation)) throw cancellationError("Operation superseded");
      const previous = this._loadedBundle;
      this._installDocument(result);
      this._loadedBundle = candidate;
      this._committedVars = { ...candidate.vars };
      this._runtimeInputs = {};
      candidate = null;
      this._time = frac * this._duration;
      this._restTime = this._time;
      this._renderScene();
      this._syncControls();
      releasePreparedBundle(previous);
      return diags;
    } catch (error) {
      releasePreparedBundle(candidate);
      throw error;
    } finally {
      if (generation === this._operationGeneration) this._operationController = null;
    }
  }

  /// Queue the scene load. Everything that could make a player start on its own
}
