import { playerLabels } from "./labels.js";
import * as core from "./core.js";
const {
  FRAME_RATE, REDUCED_MOTION, SAVE_DATA, instances, QUALITY_STEPS,
  ensureLoop, SCROLL_SETTLE_MS, parkInstance, unparkInstance,
} = core;
import { AmxPlayerInput } from "./input.js";
import { dispatchPlayerError, playerError } from "./errors.js";
export class AmxPlayerPlayback extends AmxPlayerInput {
  _triggerStepHud() {
    const stepIdx = this._pausePoints.findIndex((p) => Math.abs(p - this._time) < 0.02);
    const text = stepIdx >= 0
      ? `Step ${stepIdx + 1} / ${this._pausePoints.length}`
      : "Paused";
    this._triggerSkipHud(text, true);
  }

  /// Recover page-wide WebGPU or per-canvas WebGL state from the committed
  /// bundle, without refetching assets or losing the current edit.
  _handleBackendLost(detail = {}) {
    if (this._destroyed) return;
    if (this._state === "loading") {
      this._pendingBackendLost = detail;
      return;
    }
    if (this._state !== "ready" || !this._player || !this._loadedBundle) return;
    if (this._backendRecoveryPromise) return this._backendRecoveryPromise;
    const runtime = this._runtime;
    if (!runtime?.createPlayer) return;
    const inputs = { ...this._runtimeInputs };
    const operation = this._cancelOperation();
    clearTimeout(this._varsTimer);
    this._varsTimer = null;
    this._backendSuspended = true;
    instances.delete(this);
    this._backendUnregister?.();
    this._backendUnregister = null;
    const oldPlayer = this._player;
    this._player = null;
    this._freePlayer(oldPlayer);
    this._invalidateRestFrame();
    this.dispatchEvent(new CustomEvent("amxbackendlost", {
      bubbles: true,
      detail: { backend: detail.backend ?? runtime.backend?.(), reason: detail.reason ?? "device-lost", message: detail.message ?? "Graphics device lost" },
    }));

    this._backendRecoveryPromise = (async () => {
      let candidate = null;
      try {
        await runtime.recoverBackend?.();
        this._replaceCanvas({ preserveOld: true });
        candidate = await runtime.createPlayer(this._canvas, () => this._replaceCanvas({ preserveOld: true }));
        if (!this._isCurrentOperation(operation)) {
          this._freePlayer(candidate);
          return;
        }
        this._player = candidate;
        this._backendUnregister = runtime.registerPlayer?.(this) ?? null;
        const result = this._buildPrepared(candidate, this._loadedBundle);
        const diagnostics = result?.diagnostics ?? [];
        if (!result?.ok) throw this._buildError(diagnostics);
        if (Object.keys(inputs).length) candidate.set_inputs(inputs);
        this._runtimeInputs = inputs;
        this._backendSuspended = false;
        this._installDocument(result);
        this._time = Math.min(this._time, this._cycle || this._duration);
        this._restTime = Math.min(this._restTime, this._duration);
        this._invalidateRestFrame();
        const rendered = this._renderScene();
        const presented = rendered instanceof Promise ? await rendered : rendered;
        if (!this._isCurrentOperation(operation)) return;
        if (!presented) {
          throw new Error("recovered backend did not present a frame");
        }
        this._discardRecoveryCanvas();
        this._playing = this._playing || this._backendResumeRequested;
        this._backendResumeRequested = false;
        if (this._playing && this.isConnected) {
          instances.add(this);
          ensureLoop();
        }
        this._syncControls();
        this.dispatchEvent(new CustomEvent("amxbackendrecovered", {
          bubbles: true,
          detail: { backend: runtime.backend?.(), generation: runtime.backendGeneration?.() },
        }));
        if (this._pendingBackendLost) {
          const lost = this._pendingBackendLost;
          this._pendingBackendLost = null;
          this._handleBackendLost(lost);
        } else if (this._pendingBackendReload) {
          const reason = this._pendingBackendReload;
          this._pendingBackendReload = null;
          this._resetForReload(reason);
        } else if (this._pendingBackendVars || this._varsWaiters.length) {
          this._pendingBackendVars = false;
          this._scheduleVarsRebuild();
        }
      } catch (error) {
        if (candidate && !this._destroyed) this._freePlayer(candidate);
        this._backendUnregister?.();
        this._backendUnregister = null;
        this._player = null;
        if (this._destroyed) return;
        if (!this._isCurrentOperation(operation)) {
          this._backendSuspended = false;
          this._discardRecoveryCanvas();
          return;
        }
        this._backendSuspended = false;
        this._discardRecoveryCanvas();
        this.pause();
        this._state = "error";
        const normalized = playerError(error, "capability");
        this._showVeil(playerLabels(this.lang).recoveryFailed + " " + normalized.message, true);
        this._settleVarsWaiters?.(normalized);
        dispatchPlayerError(this, this.getAttribute("src"), normalized, "capability");
      } finally {
        this._backendRecoveryPromise = null;
      }
    })();
    return this._backendRecoveryPromise;
  }

  pause() {
    this._backendResumeRequested = false;
    this._playing = false;
    // Re-entering the viewport must not undo an explicit pause.
    this._pausedByVisibility = false;
    this._parkedFromPage = false;
    this._pinPlayAt = 0;
    instances.delete(this);
    unparkInstance(this);
    if (this._state === "ready") {
      this._showPlayAffordance();
      this._syncControls();
    }
  }

  /// Park for the page concurrency cap without recording a user pause or
  /// showing a play affordance. Only the scheduler owns this resumption.
  _parkFromPage() {
    if (!this._playing || this._parkedFromPage) return;
    this._playing = false;
    this._parkedFromPage = true;
    instances.delete(this);
    parkInstance(this);
    if (this._state === "ready") this._syncControls();
  }

  /// Resume scheduler parking even for page-started players without autoplay.
  /// Only previously playing embeds can be parked; explicit pauses stay distinct.
  _unparkFromPage() {
    if (!this._parkedFromPage) return;
    this._parkedFromPage = false;
    unparkInstance(this);
    this._playWithoutPin();
  }

  /// Automatic resumes must not claim the concurrency cap's pinned slot.
  _playWithoutPin() {
    this._schedulerResume = true;
    try {
      this.play();
    } finally {
      this._schedulerResume = false;
    }
  }

  /// The visibility observer owns this pause, not the reader (see _resumeFromVisibility).
  _pauseForVisibility() {
    if (!this._playing) return;
    this._playing = false;
    instances.delete(this);
    this._pausedByVisibility = true;
    if (this._state === "ready") this._syncControls();
  }

  /// On re-entry, autoplay may resume; a page-started non-autoplay embed
  /// stays paused but regains the play affordance.
  _resumeFromVisibility() {
    if (!this._pausedByVisibility) return;
    this._pausedByVisibility = false;
    if (this.hasAttribute("autoplay") && !REDUCED_MOTION && !SAVE_DATA) this._playWithoutPin();
    else this._showPlayAffordance();
  }

  /// Jump to `time` (seconds within the timeline) and show the frame. Keeps
  /// the playing state; the shared loop resumes from here.
  seek(time) {
    if (this._state !== "ready") return;
    this._time = Math.min(Math.max(time, 0), this._duration);
    this._restTime = this._time;
    this._invalidateRestFrame();
    const render = this._renderScene();
    this._syncControls({ immediate: true });
    if (render instanceof Promise) return render;
  }

  /// Seconds in the compiled timeline (excludes a loop's hold rest). 0 until
  /// the scene has built; pages driving a sealed embed can wait for the
  /// `amxready` event before reading it.
  get duration() {
    return this._duration;
  }

  /// Snapshot of the landmarks in the currently compiled document.
  get timelineMarkers() {
    return this._markers.map(marker => ({ ...marker }));
  }

  /// Last named cue at or before the most recently submitted frame, or null.
  get activeCue() {
    return this._state === "ready" ? this._activeCue : null;
  }

  _setTimelineMarkers(markers) {
    this._markers = Array.isArray(markers) ? markers : [];
    // Build the cue list once per document, retaining engine order for time ties.
    this._namedCues = this._markers
      .filter(marker => marker.kind === "cue")
      .map(({ id, t }) => Object.freeze({ id, t }));
  }

  _acceptCueFrame(time) {
    if (!this._namedCues?.length && !this._activeCue) return;
    let lo = 0;
    let hi = this._namedCues.length;
    while (lo < hi) {
      const mid = (lo + hi) >>> 1;
      if (this._namedCues[mid].t <= time) lo = mid + 1;
      else hi = mid;
    }
    const cue = this._namedCues[lo - 1] ?? null;
    if (cue?.id === this._activeCue?.id && cue?.t === this._activeCue?.t) return;
    this._activeCue = cue;
    this._cueChangeTime = time;
    this._queueCueChange();
  }

  _queueCueChange() {
    if (this._state !== "ready" || this._cueChangeQueued ||
        (this._activeCue?.id === this._reportedCue?.id && this._activeCue?.t === this._reportedCue?.t)) return;
    this._cueChangeQueued = true;
    // Listeners can seek or rebuild; dispatch outside render and load transactions.
    queueMicrotask(() => {
      this._cueChangeQueued = false;
      if (this._state !== "ready") return;
      const cue = this._activeCue;
      if (cue?.id === this._reportedCue?.id && cue?.t === this._reportedCue?.t) return;
      this._reportedCue = cue;
      this.dispatchEvent(new CustomEvent("amxcuechange", {
        bubbles: true,
        detail: Object.freeze({ cue, time: this._cueChangeTime }),
      }));
    });
  }

  /// Errors from the last successfully presented frame, or null if clean.
  get frameDiagnostics() {
    return this._state === "ready" ? this._frameDiagnosticSnapshot ?? null : null;
  }

  _acceptFrameDiagnostics(time) {
    let errors;
    try {
      errors = this._player.frame_diagnostics?.();
    } catch {
      // Reporting metadata is not required to present pixels.
      return;
    }
    if (!errors?.length && !this._frameDiagnosticSnapshot && !this._reportedFrameDiagnosticKey) return;
    const diagnostics = (errors ?? []).map(({ scene, diagnostic }) => Object.freeze({
      scene: scene ?? null,
      diagnostic: Object.freeze({
        ...diagnostic,
        ...(diagnostic.span && { span: Object.freeze(diagnostic.span) }),
      }),
    }));
    this._frameDiagnosticTime = time;
    this._frameDiagnosticSnapshot = diagnostics.length
      ? Object.freeze({ time, diagnostics: Object.freeze(diagnostics) }) : null;

    // Engine render messages can include a changing local timestamp. It
    // belongs in the snapshot, not in the identity of a persistent issue.
    const stableMessage = (message) => message.replace(/ at (?:t=)?\d+ms\b/g, "");
    const key = diagnostics.length ? JSON.stringify(diagnostics.map(({ scene, diagnostic }) =>
      [scene, diagnostic.code, diagnostic.subject, stableMessage(diagnostic.message)])) : "";
    const status = this._frameDiagnosticStatus;
    if (status && (this._frameDiagnosticKey !== key || status.hidden !== !key)) {
      status.hidden = !key;
      const first = diagnostics[0];
      if (!first) {
        status.textContent = "";
      } else {
        const { scene, diagnostic } = first;
        const subject = diagnostic.subject ? `${diagnostic.subject}: ` : "";
        const scenePrefix = scene ? `${scene} / ` : "";
        const count = diagnostics.length > 1 ? ` (+${diagnostics.length - 1})` : "";
        status.textContent = `${playerLabels(this.lang).frameIssue}: ${scenePrefix}${subject}${stableMessage(diagnostic.message)}${count}`;
      }
    }
    this._frameDiagnosticKey = key;
    this._queueFrameDiagnostics();
  }

  _queueFrameDiagnostics() {
    if (this._state !== "ready" || this._frameDiagnosticTime === undefined || this._frameDiagnosticsQueued ||
        (this._frameDiagnosticKey ?? "") === (this._reportedFrameDiagnosticKey ?? "")) return;
    // An event listener may seek again. Dispatch outside the render transaction.
    this._frameDiagnosticsQueued = true;
    queueMicrotask(() => {
      this._frameDiagnosticsQueued = false;
      if (this._state !== "ready" || this._frameDiagnosticTime === undefined ||
          this._frameDiagnosticKey === (this._reportedFrameDiagnosticKey ?? "")) return;
      this._reportedFrameDiagnosticKey = this._frameDiagnosticKey;
      this.dispatchEvent(new CustomEvent("amxframediagnostics", {
        bubbles: true,
        detail: this._frameDiagnosticSnapshot ?? Object.freeze({
          time: this._frameDiagnosticTime, diagnostics: Object.freeze([]),
        }),
      }));
    });
  }

  /// Current position within the playback cycle (may exceed `duration` during
  /// a loop's hold rest; clamp for timeline math).
  get time() {
    return Math.min(this._time, this._duration);
  }

  /// Position on the nominal `FRAME_RATE` reporting grid — a label for a
  /// frame, not a clock. `time` stays the value the CLI takes.
  get frame() {
    return Math.round(this.time * FRAME_RATE);
  }

  get totalFrames() {
    return Math.round(this._duration * FRAME_RATE);
  }

  /// Selected page-wide graphics backend (`webgpu` or `webgl2`).
  get backend() {
    return this._runtime?.backend?.() ?? null;
  }

  /// The debug line in the same words the chip shows, for `player.debugReport()`
  /// in a console or for the `c` key.
  debugReport() {
    const cost = this._costMs > 0 ? `${this._costMs.toFixed(2)}ms` : "—";
    return `frame ${this.frame}/${this.totalFrames} @${FRAME_RATE}fps, ` +
      `time ${this.time.toFixed(3)}s, render scale ${(this._renderScale ?? 1).toFixed(2)}, ` +
      `display ${(this._displayScale ?? 1).toFixed(2)}, pixel ${(this._pixelScale ?? 1).toFixed(2)}, ` +
      `raster ${Math.round(this.rasterPixels)}px, ` +
      `target ${this._targetFps ?? FRAME_RATE}fps, cost ${cost}, ` +
      `pressure ${(this._pressure ?? 0).toFixed(2)}, ${this._why || "ok"}`;
  }

  /// Per-instance budget controller state, read by the probe and the debug chip.
  get targetFps() {
    return this._targetFps ?? FRAME_RATE;
  }
  get costMs() {
    return this._costMs ?? 0;
  }
  get qualityScale() {
    return this._qualityScale ?? 1;
  }
  /// Display-matched raster scale (canvas backing before the budget steps).
  get displayScale() {
    return this._displayScale ?? 1;
  }
  /// Page-wide raster-budget multiplier; 1 while the page fits its budget.
  get pixelScale() {
    return this._pixelScale ?? 1;
  }
  /// Raster pixels this embed currently asks the engine for.
  get rasterPixels() {
    return this._rasterPixels();
  }
  /// Fraction of committed 60 Hz steps that missed their vsync (0..1). This is
  /// the real frame-pressure signal; `costMs` is only a relative weight now.
  get pressure() {
    return this._pressure ?? 0;
  }

  /// Called by the shared loop each frame. Returns whether it played.
  advance(dt) {
    if (!this._playing || !this._visible || this._backendSuspended) return false;
    // Scrub seeks draw directly and must not race the playback clock.
    if (this._scrubbing) return false;
    const looping = this._looping();
    const limit = looping ? this._cycle : this._duration;
    const oldTime = this._time;
    const dtEff = dt * (this._rate ?? 1);
    const nextTime = oldTime + dtEff;

    if (this._isPresentation() && this._pausePoints.length > 0) {
      const crossed = this._crossedPausePoint(oldTime, nextTime);
      if (crossed !== undefined) {
        const nextPause = this._player?.presentation_crossed_pause
          ? this._player.presentation_crossed_pause(oldTime, nextTime)
          : crossed;
        if (nextPause !== undefined) {
          this._time = nextPause;
          this._restTime = nextPause;
          this._pausedAtStep = true;
          this.pause();
          this._renderScene();
          if (this._controls) this._syncControls({ immediate: true });
          this._triggerStepHud();
          return false;
        }
      }
    }

    this._time = nextTime;
    if (this._time >= limit) {
      if (looping) {
        this._time %= limit;
      } else {
        this._time = this._duration;
        this._restTime = this._duration;
        this.pause();
        this._renderScene();
        return false;
      }
    }
    // Advance time but defer draws while scrolling so playback does not
    // block the compositor. The next render catches up.
    if (performance.now() - core.lastScrollAt < SCROLL_SETTLE_MS) {
      this._restTime = this._time;
      this._wantRender = false; // never measure or adapt on a scroll frame
      if (this._controls) this._syncControls();
      return true;
    }
    this._wantRender = true; // the scheduler renders when the instance is due
    if (this._controls) this._syncControls();
    return true;
  }

  /// Match both the canvas backing and offscreen raster to display pixels so
  /// the normal blit is 1:1. Budget pressure can lower only the raster.
  /// Resize debounce avoids swapchain and texture churn while CSS stretches the
  /// canvas during a drag; settling redraws a paused embed.
  _applyRenderScale(immediate = true, { redraw = true } = {}) {
    const player = this._player;
    if (!player?.set_render_scale || !player.scene_width) return;
    if (!this.isConnected) return;
    const sceneW = player.scene_width() || this._canvas.width;
    const sceneH = player.scene_height() || this._canvas.height;
    const geom = this._displayGeometry(sceneW, sceneH);
    const sizeChanged =
      this._canvas.width !== Math.max(1, Math.round(sceneW * geom)) ||
      this._canvas.height !== Math.max(1, Math.round(sceneH * geom));

    const commit = () => {
      this._resizeDebounceTimer = null;
      if (!this.isConnected || !this._player) return;
      const cur = this._displayGeometry(sceneW, sceneH);
      const bw = Math.max(1, Math.round(sceneW * cur));
      const bh = Math.max(1, Math.round(sceneH * cur));
      const effective = this._effectiveScale();
      const wanted = Math.min(2.0, Math.max(0.25, cur * effective));
      const sizeDiff = Math.max(Math.abs(this._canvas.width - bw), Math.abs(this._canvas.height - bh));
      const scaleChanged =
        Math.abs((this._renderScale ?? 0) - wanted) > 1e-4 &&
        (this._appliedEffectiveScale === undefined ||
          Math.abs(this._appliedEffectiveScale - effective) > 1e-4 ||
          sizeDiff > 1);
      if (
        this._renderScale !== undefined &&
        (sizeDiff === 0 || (this._state === "ready" && sizeDiff <= 1)) &&
        !scaleChanged
      ) {
        return;
      }
      // Cache the display match to avoid forced layout in budget allocation.
      this._displayScale = cur;
      if (this._canvas.width !== bw || this._canvas.height !== bh) {
        this._canvas.width = bw;
        this._canvas.height = bh;
        // A reallocation frame is not evidence of steady-state cost.
        this._costMs = 0;
      }
      this._renderScale = player.set_render_scale(wanted);
      this._appliedEffectiveScale = effective;
      player.set_spatial_quality?.(QUALITY_STEPS[this._spatialQualityStep]);
      this._invalidateRestFrame();
      if (redraw && !this._playing && this._state === "ready") {
        this._renderScene();
      }
    };

    if (this._resizeDebounceTimer) {
      clearTimeout(this._resizeDebounceTimer);
      this._resizeDebounceTimer = null;
    }
    if (immediate || !sizeChanged) {
      commit();
    } else {
      this._resizeDebounceTimer = setTimeout(commit, 100);
    }
  }

  /// Display-matched scale for the backing store, separate from quality
  /// multipliers. The supersampling caps also bound the first frame before
  /// _applyRenderScale runs; see docs/performance_evaluation.md §3.7.
  _displayGeometry(sceneW, sceneH) {
    if (!(sceneW > 0 && sceneH > 0)) return 1;
    let deviceW = 0;
    let deviceH = 0;
    if (this._deviceBox && this._deviceBox.w > 0 && this._deviceBox.h > 0) {
      deviceW = this._deviceBox.w;
      deviceH = this._deviceBox.h;
    } else {
      const target = this._canvas?.clientWidth > 0 ? this._canvas : this._stage;
      const rect = target?.getBoundingClientRect?.();
      const cssW = rect && rect.width > 0 ? rect.width : (this._canvas?.clientWidth || this._stage?.clientWidth || 0);
      const cssH = rect && rect.height > 0 ? rect.height : (this._canvas?.clientHeight || this._stage?.clientHeight || 0);
      if (!(cssW > 0 && cssH > 0)) return 1;
      const dpr = globalThis.window?.devicePixelRatio || 1;
      deviceW = cssW * dpr;
      deviceH = cssH * dpr;
    }
    const MAX_RASTER_PIXELS = 2000000;
    const MAX_SUPERSAMPLE = 1.5;
    const cap = Math.min(MAX_SUPERSAMPLE, Math.sqrt(MAX_RASTER_PIXELS / (sceneW * sceneH)));
    const display = Math.min(cap, deviceW / sceneW, deviceH / sceneH);
    return display > 0 ? display : 1;
  }

  /// Display-matched pixels before budget scaling. Do not count the lazy
  /// placeholder canvas as a raster before its scene has loaded.
  _desiredRasterPixels() {
    if (!this._player) return 0;
    const sceneW = this._player.scene_width?.() || this._canvas?.width || 0;
    const sceneH = this._player.scene_height?.() || this._canvas?.height || 0;
    const display = this._displayScale ?? 1;
    return sceneW * sceneH * display * display;
  }

  /// Raster pixels this embed actually asks the engine for, after both budget
  /// controllers: display match × min(quality step, page pixel scale).
  _rasterPixels() {
    if (!this._player) return 0;
    const sceneW = this._player.scene_width?.() || this._canvas?.width || 0;
    const sceneH = this._player.scene_height?.() || this._canvas?.height || 0;
    const scale = (this._displayScale ?? 1) * this._effectiveScale();
    return sceneW * sceneH * scale * scale;
  }

  /// Both budgets cap the display match; do not compound their multipliers.
  _effectiveScale() {
    return Math.min(this._qualityScale ?? 1, this._pixelScale ?? 1);
  }

  _dueRender(now) {
    const interval = 1000 / Math.max(1, this._targetFps || FRAME_RATE);
    // Stagger phases so live embeds do not queue their work on one rAF tick.
    const phase = this._phaseOffset || 0;
    return now - this._lastRenderAt - phase >= interval - 1.5;
  }

  /// CPU render-call time orders staggering and diagnostics; GPU work is async.
  _noteRenderMs(ms, now) {
    this._lastRenderAt = now;
    if (!(ms >= 0)) return;
    const clamped = Math.min(ms, 200);
    this._costMs = this._costMs > 0 ? this._costMs * 0.82 + clamped * 0.18 : clamped;
  }

  _reseedClock() {
    this._lastRenderAt = performance.now();
  }

  /// ResizeObserver tracks size, not DPR-only changes from zoom or monitor moves.
  _watchDpr() {
    if (this._dprQuery && this._onDprChange) {
      try {
        this._dprQuery.removeEventListener("change", this._onDprChange);
      } catch {
        /* ignore */
      }
      this._dprQuery = null;
      this._onDprChange = null;
    }
    if (!window.matchMedia) return;
    const dpr = window.devicePixelRatio || 1;
    try {
      const query = window.matchMedia(`(resolution: ${dpr}dppx)`);
      this._dprQuery = query;
      this._onDprChange = () => {
        this._deviceBox = null;
        this._watchDpr();
        this._applyRenderScale(true);
      };
      query.addEventListener("change", this._onDprChange);
    } catch {
      /* older browser: no dpr-change signal; ResizeObserver still covers size */
    }
  }

  /// Spend the 30 Hz budget on canvas detail before reducing page cadence.
  /// Local render cost identifies the slow spatial embed on a mixed page.
  _adaptSpatialQuality(pressure, cleanWindows) {
    if (!this._player?.set_spatial_quality || !this._player.uses_spatial_raster?.()) return false;
    const step = this._spatialQualityStep;
    let next = step;
    if (pressure > 0.25 && this._costMs > 22) {
      next = Math.min(step + 1, QUALITY_STEPS.length - 1);
    } else if (pressure < 0.05 && cleanWindows >= 3 && this._costMs < 10) {
      next = Math.max(step - 1, 0);
    }
    if (step === next) return false;
    this._spatialQualityStep = next;
    this._player.set_spatial_quality(QUALITY_STEPS[next]);
    this._invalidateRestFrame();
    return next > step;
  }

  /// Fast JS check for the first pause point in (oldTime, nextTime].
  /// Matches Rust `presentation::crossed_pause` on the sorted `_pausePoints` mirror.
  _crossedPausePoint(oldTime, nextTime) {
    const pts = this._pausePoints;
    const len = pts.length;
    if (len === 0 || nextTime <= oldTime || oldTime >= pts[len - 1] || nextTime < pts[0]) {
      return undefined;
    }
    let lo = 0;
    let hi = len;
    while (lo < hi) {
      const mid = (lo + hi) >>> 1;
      if (pts[mid] <= oldTime) lo = mid + 1;
      else hi = mid;
    }
    const candidate = pts[lo];
    return candidate !== undefined && candidate <= nextTime ? candidate : undefined;
  }

  /// Lowest QUALITY_STEPS rung that stays at or above native 1.0x logical /
  /// scene resolution (trimming supersampling before sacrificing 60 FPS).
  _supersampleMaxIndex() {
    const dpr = Math.max(1, globalThis.window?.devicePixelRatio || 1);
    const display = this._displayScale ?? 1;
    const nativeScene = display > 1 ? 1 / display : 1;
    const floor = Math.max(
      QUALITY_STEPS[QUALITY_STEPS.length - 1],
      Math.min(1, 1 / dpr, nativeScene),
    );
    let maxIndex = 0;
    for (let idx = 1; idx < QUALITY_STEPS.length; idx += 1) {
      if (QUALITY_STEPS[idx] >= floor - 1e-4) maxIndex = idx;
      else break;
    }
    return maxIndex;
  }

  _evaluateScaleTrial(pressure, now) {
    if (!this._scaleTrial) return;
    if (pressure >= this._scaleTrial.pressureBefore * 0.9) {
      this._qualityScale = this._scaleTrial.from;
      // A failed trial must not block raster reduction permanently.
      this._scaleIneffectiveUntil = now + 30000;
      this._applyRenderScale(true);
    }
    this._scaleTrial = null;
  }

  /// First-line 60 FPS defense: trim supersampling above native 1.0x logical /
  /// scene resolution before stepping page cadence below 60 FPS.
  _adaptSupersample(pressure, { deferReduce = false } = {}) {
    const now = performance.now();
    this._evaluateScaleTrial(pressure, now);
    if (deferReduce || pressure <= 0.25) return false;
    const scaleBlocked = this._scaleIneffectiveUntil && now < this._scaleIneffectiveUntil;
    if (scaleBlocked) return false;
    const maxIndex = this._supersampleMaxIndex();
    if (maxIndex <= 0) return false;
    const reduced = this._maybeReduceScale(pressure, { maxIndex });
    if (reduced) {
      this._supersampleTrialPending = true;
      this._scaleCleanWindows = 0;
    }
    return reduced;
  }

  /// Trim supersampling first via _adaptSupersample, then apply page cadence,
  /// and trial smaller full-canvas rasters at the floor. Judge trials by
  /// missed-vsync pressure, not near-constant CPU encode time
  /// (docs/performance_evaluation.md §3.7). The page area limit is a separate cap.
  _adaptBudget(pageTargetFps, perInstanceMsPerSec, index, n, pressure, pagePixelScale = 1) {
    const MAX_FPS = 60;
    const FLOOR_FPS = 20;
    const now = performance.now();
    this._phaseOffset = (index / Math.max(1, n)) * (1000 / Math.max(1, pageTargetFps));
    this._pressure = pressure;

    // Ignore <2% raster changes to avoid swapchain/texture churn each budget window.
    const scaleBefore = this._effectiveScale();
    this._pixelScale = Number.isFinite(pagePixelScale) && pagePixelScale > 0 ? pagePixelScale : 1;
    const scaleAfter = this._effectiveScale();
    if (Math.abs(scaleAfter - scaleBefore) > scaleBefore * 0.02) {
      this._applyRenderScale(true);
    }

    if (this._supersampleTrialPending) {
      this._supersampleTrialPending = false;
    } else {
      this._evaluateScaleTrial(pressure, now);
    }

    const desired = this._desiredFps || FRAME_RATE;
    const refreshCap = Math.min(MAX_FPS, Math.max(30, Math.round(1000 / core.refreshInterval)));
    // The page-wide 20 fps floor cannot override a lower authored data-fps cap.
    const pageCap = Math.max(FLOOR_FPS, Math.min(refreshCap, pageTargetFps));
    const target = Math.min(desired, pageCap);
    const floorReached = pageTargetFps <= FLOOR_FPS;
    const scaleBlocked = this._scaleIneffectiveUntil && now < this._scaleIneffectiveUntil;
    if (floorReached && pressure > 0.25 && !scaleBlocked) {
      this._scaleCleanWindows = 0;
      this._maybeReduceScale(pressure);
      this._why = "budget:raster";
    } else {
      if (this._qualityScale < 1 && pressure < 0.05) {
        this._scaleCleanWindows = (this._scaleCleanWindows || 0) + 1;
        if (this._scaleCleanWindows >= 3) {
          this._maybeRaiseScale();
          this._scaleCleanWindows = 0;
        }
      } else {
        this._scaleCleanWindows = 0;
      }
      if (target < desired) {
        this._why = this._qualityScale < 1 ? "budget:fps+raster" : "budget:fps";
      } else {
        this._why = this._qualityScale < 1 ? "budget:raster" : "ok";
      }
    }
    if (this._spatialQualityStep > 0) {
      this._why = this._why === "ok" ? "budget:depth" : `${this._why}+depth`;
    }
    if (this._pixelScale < 0.999) {
      this._why = this._why === "ok" ? "budget:pixel" : `${this._why}+pixel`;
    }
    this._targetFps = target;
    void perInstanceMsPerSec; // kept for callers that log the split budget
  }

  /// Large rasters skip rungs so trials make a meaningful area cut.
  /// Keep the shared ladder intact for indexOf-based step lookup.
  _maybeReduceScale(pressure, { maxIndex = QUALITY_STEPS.length - 1 } = {}) {
    const i = QUALITY_STEPS.indexOf(this._qualityScale);
    const limit = Math.min(QUALITY_STEPS.length - 1, maxIndex);
    if (this._scaleTrial || i < 0 || i >= limit) return false;
    const desiredPixels = this._desiredRasterPixels();
    const extraRungs = desiredPixels >= 1_500_000 ? 2 : desiredPixels >= 600_000 ? 1 : 0;
    const next = Math.min(limit, i + 1 + extraRungs);
    this._scaleTrial = { from: this._qualityScale, pressureBefore: pressure };
    this._qualityScale = QUALITY_STEPS[next];
    this._applyRenderScale(true);
    return true;
  }

  _maybeRaiseScale() {
    const i = QUALITY_STEPS.indexOf(this._qualityScale);
    if (i <= 0) return;
    this._qualityScale = QUALITY_STEPS[i - 1];
    this._scaleTrial = null;
    this._applyRenderScale(true);
  }

  /// A fixed-playhead pixel change must invalidate the held-frame key or the
  /// shell can keep a stale canvas even after a successful edit or resize.
  _invalidateRestFrame() {
    this._renderRevision = (this._renderRevision || 0) + 1;
    this._lastRenderKey = null;
  }

  _renderScene() {
    if (!this._player || this._backendSuspended) return false;
    // Canvas opacity must keep dissolving even when the held raster is reused.
    const alpha = this._loopAlpha();
    if (alpha !== this._lastAlpha) {
      this._canvas.style.opacity = String(alpha);
      this._lastAlpha = alpha;
    }
    // Skip the wasm call and scheduler work on a held frame. _renderRevision
    // covers pixel changes that leave t unchanged (see _invalidateRestFrame).
    const t = this._playing ? Math.min(this._time, this._duration) : this._restTime;
    if (this._playing) this._restTime = t;
    const key = `${t}|${this._renderScale}|${this._renderRevision}|${this._playing}`;
    const nowMs = performance.now();
    // Retry a held frame periodically in case the surface cleared outside the
    // invalidation hooks (e.g. swapchain reconfigure or device loss).
    const stale = this._lastRenderWall === undefined || nowMs - this._lastRenderWall > 500;
    if (key === this._lastRenderKey && !stale) return true;
    const videos = this._loadedBundle?.videos;
    if (videos?.size) return this._queueVideoFrame(t, key, videos);
    return this._presentFrame(t, key, () => this._player.render_frame(t), nowMs);
  }

  _queueVideoFrame(time, key, videos) {
    const player = this._player;
    const revision = this._renderRevision;
    const active = this._activeVideoFrame;
    const pending = this._pendingVideoFrame;
    if (active?.player === player && active.key === key) return active.promise;
    if (pending?.player === player && pending.key === key) return pending.promise;

    let settle;
    const promise = new Promise(resolve => { settle = resolve; });
    const job = { player, key, promise, settle, time, revision, videos };
    if (active) {
      pending?.settle(false);
      this._pendingVideoFrame = job;
    } else {
      void this._sampleVideoFrame(job);
    }
    return promise;
  }

  async _sampleVideoFrame(job) {
    this._activeVideoFrame = job;
    const { player, time, revision, key, videos } = job;
    const current = () => player === this._player && revision === this._renderRevision && !this._backendSuspended;
    let presented = false;
    try {
      if (current()) {
        const requests = player.video_frame_requests(time);
        const frames = await Promise.all(requests.map(([id, sourceTime, beforeTrimEnd]) =>
          videos.get(id).sample(sourceTime, beforeTrimEnd)));
        if (current()) {
          presented = this._presentFrame(time, key, () => player.render_video_frame(time, frames));
        }
      }
    } catch (error) {
      if (current()) {
        const firstFailure = !this._renderFailures;
        this._presentFrame(time, key, () => { throw error; });
        if (firstFailure && this._state === "ready") {
          dispatchPlayerError(this, this.getAttribute("src"), error, "resource");
        }
      }
    } finally {
      job.settle(presented);
      this._activeVideoFrame = null;
      const pending = this._pendingVideoFrame;
      this._pendingVideoFrame = null;
      if (pending) void this._sampleVideoFrame(pending);
    }
  }

  _presentFrame(time, key, draw, nowMs = performance.now()) {
    try {
      if (!draw()) {
        // The surface skipped this frame; do not advance the page or cache it.
        this._lastRenderKey = null;
        this._lastRenderWall = undefined;
        return false;
      }
      this._lastRenderKey = key;
      this._lastRenderWall = nowMs;
      this._renderFailures = 0;
      this._acceptFrameDiagnostics(time);
      this._acceptCueFrame(time);
      return true;
    } catch (err) {
      // Never cache a failed render: the identical tick after it must retry.
      this._lastRenderKey = null;
      this._lastRenderWall = undefined;
      // Throttle repeated faults so a trapped player cannot log at frame rate.
      this._renderFailures += 1;
      if (this._renderFailures === 1) console.warn("amx-player: render failed", err);
      return false;
    }
  }
}
