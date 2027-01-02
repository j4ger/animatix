import { releasePreparedBundle } from "./video.js";
import * as core from "./core.js";
import { cancellationError, dispatchPlayerError } from "./errors.js";
import { AMX_EVENTS } from "./events.js";
import { runtimeLoadStage } from "./runtime.js";
const { FRAME_RATE, DEBUG_BY_URL, instances, ensureLoop, dequeueLoad, ASPECTS } = core;

/// Compose cohesive method/accessor descriptors onto a player prototype as
/// non-enumerable properties (matching ES6 class method semantics).
export function composePrototype(target, ...sources) {
  for (const source of sources) {
    for (const key of Reflect.ownKeys(source)) {
      if (key === "constructor") continue;
      const descriptor = Object.getOwnPropertyDescriptor(source, key);
      Object.defineProperty(target, key, { ...descriptor, enumerable: false });
    }
  }
}

export class AmxPlayerBase extends HTMLElement {
  static observedAttributes = [
    "src",
    "autoplay",
    "loop",
    "hold",
    "controls",
    "sealed",
    "fit",
    "title",
    "aspect",
    "quality",
    "presentation",
    "data-fonts",
    "data-vars",
    "data-fps",
    "fps",
  ];

  constructor() {
    super();
    this.attachShadow({ mode: "open" });
    this._state = "idle"; // idle | loading | ready | error
    this._loadStage = "idle";
    this._player = null;
    this._runtime = null;
    this._playing = false;
    this._loop = false;
    this._time = 0; // position within the playback cycle
    this._duration = 0;
    this._holdSeconds = 0;
    this._cycle = 0;
    this._fade = 0;
    this._restTime = 0; // frame shown while paused
    this._lastAlpha = 1;
    this._renderFailures = 0; // consecutive _renderScene failures; see below
    this._debugFrame = this.hasAttribute("debug-frame") || DEBUG_BY_URL;
    this._visible = false;
    // Only the observer's pause may resume when the embed re-enters the viewport.
    this._pausedByVisibility = false;
    // Concurrency parking is scheduler-owned; see core.js's arbitrateConcurrency.
    this._parkedFromPage = false;
    // Wall-clock pin for an explicit play; automatic resumes cannot claim it.
    this._pinPlayAt = 0;
    this._schedulerResume = false;
    this._observer = null;
    this._renderScaleObserver = null;
    this._renderScaleRetry = null;
    this._skeletonFadeTimer = null;
    this._resizeDebounceTimer = null;
    this._initialized = false;
    this._scrubbing = false;
    this._rate = 1;
    this._markers = [];
    this._namedCues = [];
    this._activeCue = null;
    this._reportedCue = null;
    this._cueChangeQueued = false;
    this._pausePoints = [];
    this._pausedAtStep = false;
    this._blackout = false;
    this._marks = null;
    this._committedVars = {};
    this._vars = null; // merged build-time overrides; null = read `data-vars`
    this._varsTimer = null; // setVars/data-vars debounce; see document.js
    this._buildDiagnostics = [];
    this._loadedSource = null; // scene text, cached for an in-place rebuild
    this._loadedBundle = null; // committed prepared source and resources
    this._operationGeneration = 0;
    this._operationController = null;
    this._gestureController = null;
    this._destroyed = false;
    this._varsWaiters = [];
    this._runtimeInputs = {};
    this._backendUnregister = null;
    this._backendRecoveryPromise = null;
    this._backendSuspended = false;
    this._recoveryOldCanvas = null;
    this._pendingBackendReload = null;
    this._pendingBackendVars = false;
    this._backendResumeRequested = false;
    this._loadWantedAt = 0; // set when the scheduler queues this player; see pumpLoads
    this._hudFlash = null;
    this._hudSkip = null;
    this._hudTimer = null;
    this._skipHudTimer = null;
    this._singleTapTimer = null;
    this._lastTapTime = 0;
    this._lastTapX = 0;
    this._resumeOnScrubEnd = false;
    this._lastSnappedMarker = null;
    // Per-instance adaptive quality (see core.js tick / budget controller).
    this._spatialQualityStep = 0;
    this._qualityScale = 1; // budget-driven raster multiplier (1 = display match)
    this._displayScale = 1; // display-matched scale cached by _applyRenderScale
    this._pixelScale = 1; // page-wide raster-budget multiplier (1 = within budget)
    this._desiredFps = FRAME_RATE;
    this._targetFps = FRAME_RATE;
    this._costMs = 0; // EMA of this embed's own render time
    this._lastRenderAt = 0;
    this._wantRender = false;
    this._scaleTrial = null;
    this._scaleIneffective = false;
    this._scaleIneffectiveUntil = 0;
    this._pressure = 0;
    this._phaseOffset = 0;
    this._renderRevision = 0; // bumped by anything that changes pixels at a fixed t
    this._lastRenderKey = null; // shell-side held-frame dedup (see _invalidateRestFrame)
    this._lastRenderWall = undefined;
    this._why = "ok";
    this._deviceBox = null; // exact device-pixel size from ResizeObserver
    this._dprQuery = null;
    this._onDprChange = null;
    this._onFullscreenChange = null;
    this._initialSource = null;
    this._editorDiagnosticsLoaded = false;
    this._editorDiagnosticsPromise = null;
    this._suppressAttrReload = false;
  }

  connectedCallback() {
    if (this._destroyed) return;
    // Re-read the 12..60 fps cap on attach so reparenting cannot keep a stale cap.
    this._desiredFps = this._fpsCap();
    if (!this._initialized) {
      this._initialized = true;
      this._watchFullscreen();
      this._renderSkeleton();
      this._setupObserver();
      if (this.hasAttribute("eager")) this.loadNow();
      return;
    }
    // An editor may reparent a live player. Re-arm visibility and playback
    // without rebuilding or losing the paused frame.
    if (this._state !== "error") {
      this._watchFullscreen();
      this._setupObserver();
      if (this._player && this._stage) {
        if (!this._backendUnregister && this._runtime?.registerPlayer) {
          this._backendUnregister = this._runtime.registerPlayer(this);
        }
        this._deviceBox = null;
        this._watchDpr();
        if (this._renderScaleObserver) {
          try {
            this._renderScaleObserver.observe(this._stage, { box: "device-pixel-content-box" });
          } catch {
            this._renderScaleObserver.observe(this._stage);
          }
        }
        this._applyRenderScale(true);
      }
      if (this._player && this._playing) {
        instances.add(this);
        ensureLoop();
      }
    }
  }

  disconnectedCallback() {
    this._observer?.disconnect();
    this._renderScaleObserver?.disconnect();
    this._deviceBox = null;
    if (this._onFullscreenChange && typeof document !== "undefined") {
      document.removeEventListener?.("fullscreenchange", this._onFullscreenChange);
      this._onFullscreenChange = null;
    }
    if (this._dprQuery && this._onDprChange) {
      try {
        this._dprQuery.removeEventListener("change", this._onDprChange);
      } catch {
        /* ignore */
      }
      this._dprQuery = null;
      this._onDprChange = null;
    }
    clearTimeout(this._renderScaleRetry);
    this._renderScaleRetry = null;
    clearTimeout(this._skeletonFadeTimer);
    this._skeletonFadeTimer = null;
    clearTimeout(this._varsTimer);
    this._varsTimer = null;
    clearTimeout(this._resizeDebounceTimer);
    this._resizeDebounceTimer = null;
    clearTimeout(this._hudTimer);
    this._hudTimer = null;
    clearTimeout(this._skipHudTimer);
    this._skipHudTimer = null;
    clearTimeout(this._singleTapTimer);
    this._singleTapTimer = null;
    this._backendUnregister?.();
    this._backendUnregister = null;
    instances.delete(this);
    dequeueLoad(this);
    // Preserve _playing for reparenting; connectedCallback re-adds it to the
    // loop and re-arms the observer to queue a load that had not begun.
  }

  loadNow() {
    this._visible = true;
    if (this._state === "idle") this._maybeStartLoading();
  }

  attributeChangedCallback(name) {
    if (this._suppressAttrReload) return;
    if ((name === "aspect" || name === "fit") && this._initialized) {
      this._deviceBox = null;
      this._applyFit();
      if (this._player) this._applyRenderScale(true);
    }
    if (name === "title" && this._initialized) {
      const nextTitle = this.getAttribute("title") || "";
      const titleSpan = this._skeleton?.querySelector(".skeleton-title");
      if (titleSpan && nextTitle) titleSpan.textContent = nextTitle;
      if (this._canvas && nextTitle) this._canvas.setAttribute("aria-label", nextTitle);
    }
    if (name === "controls" && this._initialized && this._state === "ready") {
      if (this.hasAttribute("controls") && !this._controls) {
        this._playbtn?.remove();
        this._buildControls();
        this._setupGestures();
      } else if (!this.hasAttribute("controls") && this._controls) {
        this.shadowRoot?.querySelector(".strip")?.remove();
        this._controls = null;
        this._marks = null;
        if (this._stage && this._playbtn && !this._playbtn.isConnected) {
          this._stage.appendChild(this._playbtn);
        }
      }
    }
    if (name === "hold" && this._initialized && this._duration > 0) {
      this._configureCycle();
    }
    if ((name === "data-fps" || name === "fps") && this._initialized) {
      this._desiredFps = this._fpsCap();
    }
    if (name === "quality" && this._initialized && this._state === "ready") {
      this._cancelOperation();
      this._rebuildWithQuality().catch((error) => {
        if (error?.name !== "AbortError") {
          console.warn(`amx-player: quality rebuild failed (${error.message})`);
          dispatchPlayerError(this, this.getAttribute("src"), error, "build");
        }
      }).finally(() => {
        // A quality change supersedes setVars. Retry the queued batch after
        // the new-quality document is ready so no promise is left pending.
        if (this._varsWaiters.length && this._state === "ready") this._scheduleVarsRebuild();
      });
    }
    if (name === "data-vars" && this._initialized) {
      // The declarative override set replaces prior setVars merges. Debounce
      // the in-place rebuild so slider input does not rebuild on every event.
      this._varsFromAttribute();
      if (this._state === "loading") this._resetForReload();
      else if (this._backendSuspended) this._pendingBackendVars = true;
      else {
        if (this._state === "ready") this._cancelOperation();
        this._scheduleVarsRebuild(true);
      }
    }
    if ((name === "src" || name === "data-fonts") && this._initialized) {
      this._resetForReload(name);
    }
  }

  _cancelOperation() {
    this._operationGeneration += 1;
    this._operationController?.abort();
    this._operationController = null;
    return this._operationGeneration;
  }

  _beginOperation() {
    const generation = this._cancelOperation();
    const controller = new AbortController();
    this._operationController = controller;
    return { generation, controller };
  }

  _isCurrentOperation(generation) {
    return !this._destroyed && generation === this._operationGeneration;
  }

  _freePlayer(player = this._player) {
    if (!player || player.__amxFreed) return;
    player.__amxFreed = true;
    try {
      player.free?.();
    } catch (error) {
      console.warn("amx-player: could not release player", error);
    }
  }

  /// A canvas cannot switch context types. Fallback and recovery replace
  /// the canvas while preserving the element API.
  _replaceCanvas({ preserveOld = false } = {}) {
    const old = this._canvas;
    const canvas = document.createElement("canvas");
    canvas.width = old?.width || 1;
    canvas.height = old?.height || 1;
    canvas.hidden = old?.hidden ?? false;
    canvas.tabIndex = old?.tabIndex ?? -1;
    if (old) {
      canvas.className = old.className;
      canvas.style.cssText = old.style.cssText;
      const role = old.getAttribute("role");
      if (role) canvas.setAttribute("role", role);
      const label = old.getAttribute("aria-label");
      if (label) canvas.setAttribute("aria-label", label);
      if (old.parentNode) {
        if (preserveOld) {
          old.style.pointerEvents = "none";
          old.tabIndex = -1;
          old.after(canvas);
          if (this._recoveryOldCanvas && this._recoveryOldCanvas !== old) old.remove();
          else this._recoveryOldCanvas = old;
        } else {
          old.replaceWith(canvas);
        }
      }
    }
    this._canvas = canvas;
    if (this._controls) this._setupGestures?.();
    return canvas;
  }

  _discardRecoveryCanvas() {
    this._recoveryOldCanvas?.remove?.();
    this._recoveryOldCanvas = null;
  }

  /// Explicitly destroy this player. A DOM detach is not destruction because
  /// live editors reparent players while keeping their wasm state.
  destroy() {
    if (this._destroyed) return;
    this._destroyed = true;
    this._cancelOperation();
    this._gestureController?.abort();
    this._gestureController = null;
    this.disconnectedCallback();
    core.forgetInstance(this);
    this._backendUnregister?.();
    this._backendUnregister = null;
    this.pause?.();
    this._freePlayer();
    this._player = null;
    releasePreparedBundle(this._loadedBundle);
    this._loadedBundle = null;
    this._buildDiagnostics = [];
    this._state = "destroyed";
    if (this._canvas) this._canvas.width = this._canvas.height = 1;
    this.shadowRoot.replaceChildren();
    this._varsWaiters.splice(0).forEach(({ reject }) => reject(cancellationError("Player destroyed")));
  }

  _resetForReload(reason) {
    if (this._backendSuspended) {
      this._pendingBackendReload = reason || this._pendingBackendReload || "src";
      return;
    }
    if (this._state === "ready" && this._player) {
      this._reloadFromAttributes(reason).catch((error) => {
        dispatchPlayerError(this, this.getAttribute("src"), error, "resource");
      });
      return;
    }
    this._cancelOperation();
    this._renderScaleObserver?.disconnect();
    this._renderScaleObserver = null;
    clearTimeout(this._renderScaleRetry);
    this._renderScaleRetry = null;
    clearTimeout(this._skeletonFadeTimer);
    this._skeletonFadeTimer = null;
    this._backendUnregister?.();
    this._backendUnregister = null;
    this._pendingBackendReload = null;
    this._freePlayer();
    releasePreparedBundle(this._loadedBundle);
    this._state = "idle";
    this._player = null;
    this._time = 0;
    // Drop the outgoing document's inputs, but keep the page's _vars set
    // across player instances.
    clearTimeout(this._varsTimer);
    this._varsTimer = null;
    this._loadedSource = null;
    this._loadedBundle = null;
    this._buildDiagnostics = [];
    this._editorDiagnosticsLoaded = false;
    this._editorDiagnosticsPromise = null;
    this._renderScale = undefined;
    this._appliedEffectiveScale = undefined;
    this._deviceBox = null;
    this._setLoadStage("idle");
    this._invalidateRestFrame();
    this._renderSkeleton();
    this._maybeStartLoading();
  }

  /// Read page-driven sealed mode live to allow toggling it during playback.
  _isSealed() {
    return this.hasAttribute("sealed");
  }

  /// Hide center play when controls, sealed mode or presentation provide
  /// another way to resume. Autoplay alone does not: a paused controls-less
  /// autoplay embed still needs a way back.
  _showPlayAffordance() {
    if (!this._playbtn) return;
    if (this._controls || this._isSealed() || this._isPresentation()) return;
    this._playbtn.classList.add("show");
  }

  /// Fit defaults to contain; see web/README.md (Page-driven playback).
  _fit() {
    return typeof this.getAttribute === "function" && this.getAttribute("fit") === "cover" ? "cover" : "contain";
  }

  /// Cover uses the element's box and crops; contain restores the aspect lock.
  _applyFit() {
    if (this._fit() === "cover") {
      this._stage.style.aspectRatio = "";
      this._stage.style.position = "absolute";
      this._stage.style.inset = "0";
      this._canvas.style.objectFit = "cover";
    } else {
      this._stage.style.position = "";
      this._stage.style.inset = "";
      this._canvas.style.objectFit = "contain";
      const hasExplicitAspect = typeof this.getAttribute === "function" && Boolean(this.getAttribute("aspect"));
      this._stage.style.aspectRatio = !hasExplicitAspect && this._player && this._canvas?.width > 1 && this._canvas?.height > 1
        ? `${this._canvas.width} / ${this._canvas.height}`
        : String(this._aspectRatio());
    }
  }

  /// `quality` — build fidelity: "draft" (default, the GUI editing preview),
  /// "preview", or "production" (what a desktop export renders). Unknown
  /// values fall back to draft with a warning; the wasm side re-validates.
  _quality() {
    const value = this.getAttribute("quality") ?? "draft";
    if (!["draft", "preview", "production"].includes(value)) {
      console.warn(`amx-player: unknown quality '${value}', using draft`);
      return "draft";
    }
    return value;
  }

  /// Per-embed cap, not the target: the page ladder can lower it further.
  _fpsCap() {
    const raw = this.getAttribute("data-fps") ?? this.getAttribute("fps");
    if (raw === null || raw === "") return FRAME_RATE;
    const value = Number(raw);
    if (!Number.isFinite(value)) return FRAME_RATE;
    return Math.min(60, Math.max(12, Math.round(value)));
  }

  // ── skeleton / surfaces ─────────────────────────────────────────

  get initialSource() {
    return this._initialSource;
  }

  set initialSource(value) {
    this._initialSource = value ?? null;
  }

  _setLoadStage(stage) {
    this._loadStage = stage;
    if (typeof CustomEvent === "function" && typeof this.dispatchEvent === "function") {
      try {
        this.dispatchEvent(new CustomEvent(AMX_EVENTS.LOAD_STAGE, {
          bubbles: true,
          detail: { stage: this.loadStage },
        }));
      } catch {
        /* mock instances created via Object.create lack EventTarget internals */
      }
    }
  }

  get loadStage() {
    return this._loadStage === "runtime" ? `runtime:${runtimeLoadStage()}` : this._loadStage;
  }

  _watchFullscreen() {
    if (this._onFullscreenChange || typeof document === "undefined" || !document.addEventListener) return;
    this._onFullscreenChange = () => {
      this._deviceBox = null;
      if (this._player) this._applyRenderScale?.(true);
    };
    document.addEventListener("fullscreenchange", this._onFullscreenChange);
  }

  _aspectRatio() {
    const attr = this.getAttribute("aspect");
    if (attr && ASPECTS[attr]) return ASPECTS[attr];
    const [w, h] = (attr || "").split(":").map(Number);
    if (w > 0 && h > 0) return w / h;
    return 16 / 9;
  }
}
