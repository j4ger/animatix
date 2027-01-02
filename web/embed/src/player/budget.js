import * as core from "./core.js";
const { FRAME_RATE, QUALITY_STEPS } = core;

export const budgetMethods = {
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
  },

  /// Display-matched scale for the backing store, separate from quality
  /// multipliers. The supersampling caps also bound the first frame before
  /// _applyRenderScale runs; see docs/performance_evaluation.md §3.5.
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
    const MAX_RASTER_PIXELS = 3686400;
    const MAX_SUPERSAMPLE = 2.0;
    const cap = Math.min(MAX_SUPERSAMPLE, Math.sqrt(MAX_RASTER_PIXELS / (sceneW * sceneH)));
    const axisScale = (typeof this._fit === "function" && this._fit() === "cover")
      ? Math.max(deviceW / sceneW, deviceH / sceneH)
      : Math.min(deviceW / sceneW, deviceH / sceneH);
    const display = Math.min(cap, axisScale);
    return display > 0 ? display : 1;
  },

  /// Display-matched pixels before budget scaling. Do not count the lazy
  /// placeholder canvas as a raster before its scene has loaded.
  _desiredRasterPixels() {
    if (!this._player) return 0;
    const sceneW = this._player.scene_width?.() || this._canvas?.width || 0;
    const sceneH = this._player.scene_height?.() || this._canvas?.height || 0;
    const display = this._displayScale ?? 1;
    return sceneW * sceneH * display * display;
  },

  /// Raster pixels this embed actually asks the engine for, after both budget
  /// controllers: display match × min(quality step, page pixel scale).
  _rasterPixels() {
    if (!this._player) return 0;
    const sceneW = this._player.scene_width?.() || this._canvas?.width || 0;
    const sceneH = this._player.scene_height?.() || this._canvas?.height || 0;
    const scale = (this._displayScale ?? 1) * this._effectiveScale();
    return sceneW * sceneH * scale * scale;
  },

  /// Both budgets cap the display match; do not compound their multipliers.
  _effectiveScale() {
    return Math.min(this._qualityScale ?? 1, this._pixelScale ?? 1);
  },

  _dueRender(now) {
    const interval = 1000 / Math.max(1, this._targetFps || FRAME_RATE);
    // Stagger phases so live embeds do not queue their work on one rAF tick.
    const phase = this._phaseOffset || 0;
    return now - this._lastRenderAt - phase >= interval - 1.5;
  },

  /// CPU render-call time orders staggering and diagnostics; GPU work is async.
  _noteRenderMs(ms, now) {
    this._lastRenderAt = now;
    if (!(ms >= 0)) return;
    const clamped = Math.min(ms, 200);
    this._costMs = this._costMs > 0 ? this._costMs * 0.82 + clamped * 0.18 : clamped;
  },

  _reseedClock() {
    this._lastRenderAt = performance.now();
  },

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
  },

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
  },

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
  },

  /// Lowest QUALITY_STEPS rung that stays at or above native 1.0x logical /
  /// scene resolution (trimming supersampling before sacrificing 60 FPS).
  _supersampleMaxIndex() {
    const dpr = Math.max(1, globalThis.window?.devicePixelRatio || 1);
    const display = this._displayScale ?? 1;
    const nativeScene = display > 1 ? 1 / display : 1;
    const hidpiFloor = dpr >= 2 ? Math.min(1, 1.5 / dpr) : 1 / dpr;
    const floor = Math.max(
      QUALITY_STEPS[QUALITY_STEPS.length - 1],
      Math.min(1, hidpiFloor, nativeScene),
    );
    let maxIndex = 0;
    for (let idx = 1; idx < QUALITY_STEPS.length; idx += 1) {
      if (QUALITY_STEPS[idx] >= floor - 1e-4) maxIndex = idx;
      else break;
    }
    return maxIndex;
  },

  _evaluateScaleTrial(pressure, now) {
    if (!this._scaleTrial) return;
    if (pressure >= this._scaleTrial.pressureBefore * 0.9) {
      this._qualityScale = this._scaleTrial.from;
      // A failed trial must not block raster reduction permanently.
      this._scaleIneffectiveUntil = now + 30000;
      this._applyRenderScale(true);
    }
    this._scaleTrial = null;
  },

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
  },

  /// Trim supersampling first via _adaptSupersample, then apply page cadence,
  /// and trial smaller full-canvas rasters at the floor. Judge trials by
  /// missed-vsync pressure, not near-constant CPU encode time
  /// (docs/performance_evaluation.md §3.5). The page area limit is a separate cap.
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
  },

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
  },

  _maybeRaiseScale() {
    const i = QUALITY_STEPS.indexOf(this._qualityScale);
    if (i <= 0) return;
    this._qualityScale = QUALITY_STEPS[i - 1];
    this._scaleTrial = null;
    this._applyRenderScale(true);
  },
};
