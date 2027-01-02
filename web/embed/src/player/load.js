import { releasePreparedBundle } from "./video.js";
import * as core from "./core.js";
import { AMX_EVENTS } from "./events.js";
const { FRAME_RATE, ICONS, enqueueLoad } = core;
import { AmxPlayerBase, composePrototype } from "./base.js";
import { viewMethods } from "./view.js";
import { documentMethods } from "./document.js";
import { loadRuntime, fetchSource, onRuntimeLoadStage } from "./runtime.js";
import { dispatchPlayerError, isGraphicsBackendError, mergeSourceDiagnostics, playerError } from "./errors.js";
import { findTimelineSnap, renderTimelineMarks } from "./timeline.js";
import { playerLabels } from "./labels.js";

export const loadMethods = {
  _maybeStartLoading() {
    if (this._destroyed || !this.getAttribute("src") || this._state !== "idle") return;
    enqueueLoad(this);
  },

  async _startLoad() {
    const src = this.getAttribute("src");
    if (!src || this._state !== "idle" || this._destroyed) return;
    const { generation, controller } = this._beginOperation();
    this._state = "loading";
    this._skeleton?.classList.add("loading");
    let player = null;
    let playerPromise = null;
    let candidate = null;
    try {
      const preloadedSource = (
        this._initialSource &&
        this._initialSource.src === src &&
        typeof this._initialSource.text === "string"
      ) ? this._initialSource.text : null;
      this._initialSource = null;

      const sourcePromise = preloadedSource !== null
        ? null
        : fetchSource(src, controller.signal);
      sourcePromise?.catch(() => {});

      this._setLoadStage("runtime");
      const unsubscribeRuntimeStage = onRuntimeLoadStage(() => {
        this._setLoadStage("runtime");
      });
      let runtime;
      try {
        runtime = await loadRuntime();
      } finally {
        unsubscribeRuntimeStage();
      }
      if (!this._isCurrentOperation(generation)) return;
      if (runtime.backendPreference() === "webgpu" && !globalThis.navigator?.gpu) {
        throw playerError(new Error("WebGPU is not supported by this browser"), "capability");
      }
      runtime.warmupWebGpu?.();
      this._setLoadStage("source");
      const source = preloadedSource !== null ? preloadedSource : await sourcePromise;
      if (!this._isCurrentOperation(generation)) return;
      this._setLoadStage("prepare");
      const startPlayer = () => {
        if (!playerPromise && this._isCurrentOperation(generation)) {
          playerPromise = runtime.createPlayer(this._canvas, () => this._replaceCanvas());
          playerPromise.catch(() => {});
        }
      };
      candidate = await this._prepareDocument(runtime, source, src, this._varsObject(), controller.signal, {
        onGraphReady: startPlayer,
      });
      if (!this._isCurrentOperation(generation)) return;
      startPlayer();
      this._setLoadStage("backend");
      try {
        player = await playerPromise;
      } catch (error) {
        throw playerError(error, "capability");
      } finally {
        playerPromise = null;
      }
      if (!this._isCurrentOperation(generation)) return;
      this._runtime = runtime;
      this._player = player;
      this._backendUnregister?.();
      this._backendUnregister = runtime.registerPlayer?.(this) ?? null;
      this._setLoadStage("build");
      const result = this._buildPrepared(player, candidate);
      const diags = mergeSourceDiagnostics(result.diagnostics, candidate.editorDiagnostics);
      const errors = diags.filter((d) => d.severity === "error");
      if (!result.ok) {
        const first = errors[0] ?? diags[0];
        const error = new Error(`Scene error${first?.line ? ` (line ${first.line})` : ""}: ${first?.message ?? "build failed"}`);
        error.kind = "build";
        error.diagnostics = diags;
        throw error;
      }
      if (!this._isCurrentOperation(generation)) return;
      this._loadedSource = source;
      this._loadedBundle = candidate;
      this._committedVars = { ...candidate.vars };

      this._duration = Math.max(result.duration_s, 0.05);
      this._canvas.width = Math.round(result.width || 1280);
      this._canvas.height = Math.round(result.height || 720);
      if (this._fit() === "contain") {
        this._stage.style.aspectRatio = `${this._canvas.width} / ${this._canvas.height}`;
      }
      this._configureCycle();
      // Seed autoplay at t=0 to avoid flashing the finished poster frame.
      const willAutoplay = this._shouldAutoplay();
      if (willAutoplay || this._isPresentation()) {
        this._time = 0;
        this._restTime = 0;
      } else {
        const initialAttr = this.getAttribute("initial-time");
        const parsedInitial = initialAttr !== null && initialAttr.trim() !== "" ? Number(initialAttr) : NaN;
        if (this.hasAttribute("initial-time") && Number.isFinite(parsedInitial)) {
          const initialTime = Math.min(Math.max(parsedInitial, 0), this._duration);
          this._time = initialTime;
          this._restTime = initialTime;
        } else {
          this._restTime = this._duration;
          this._time = this._duration;
        }
      }
      // Use engine landmarks so the controls follow the compiled timeline.
      this._setTimelineMarkers(result.markers);
      this._pausePoints = Array.isArray(result.pause_points)
        ? result.pause_points.slice().sort((a, b) => a - b)
        : [];

      this._canvas.hidden = false;
      this._stage.appendChild(this._canvas);
      // Do not carry a degraded raster or cadence into a newly loaded scene.
      this._spatialQualityStep = 0;
      this._qualityScale = 1;
      this._pixelScale = 1;
      this._displayScale = 1;
      this._renderScale = undefined;
      this._appliedEffectiveScale = undefined;
      this._desiredFps = this._fpsCap();
      this._targetFps = this._desiredFps;
      this._costMs = 0;
      this._scaleTrial = null;
      this._scaleIneffective = false;
      this._scaleIneffectiveUntil = 0;
      this._supersampleTrialPending = false;
      this._scaleCleanWindows = 0;
      this._why = "ok";
      this._reseedClock();
      this._watchDpr();
      // Match backing dimensions and render scale to the viewport before Render #1.
      this._applyRenderScale(true, { redraw: false });

      this._setLoadStage("first-frame");
      const firstFrame = this._renderScene();
      if (firstFrame instanceof Promise) {
        const presented = await firstFrame;
        if (!this._isCurrentOperation(generation)) {
          // Ownership already transferred before the seek; reload/destroy cleans up.
          player = null;
          return;
        }
        if (!presented && this._renderFailures) {
          throw playerError(new Error("Could not present the initial video frame"), "resource");
        }
      }

      const fadingSkeleton = this._skeleton;
      fadingSkeleton?.classList.add("fade-out");
      clearTimeout(this._skeletonFadeTimer);
      this._skeletonFadeTimer = setTimeout(() => {
        if (fadingSkeleton?.isConnected) fadingSkeleton.remove();
        this._skeletonFadeTimer = null;
      }, 300);
      this._renderScaleObserver?.disconnect();
      clearTimeout(this._renderScaleRetry);
      this._renderScaleObserver = new ResizeObserver((entries) => {
        const entry = entries[0];
        const box = entry?.devicePixelContentBoxSize?.[0];
        if (box && box.inlineSize > 0 && box.blockSize > 0) {
          this._deviceBox = { w: box.inlineSize, h: box.blockSize };
        } else if (entry?.contentRect && entry.contentRect.width > 0) {
          const dpr = window.devicePixelRatio || 1;
          this._deviceBox = { w: entry.contentRect.width * dpr, h: entry.contentRect.height * dpr };
        }
        this._applyRenderScale(false);
      });
      try {
        this._renderScaleObserver.observe(this._stage, { box: "device-pixel-content-box" });
      } catch {
        this._renderScaleObserver.observe(this._stage);
      }
      // A cold load can still have no layout size. Retry once after the task
      // so missing ResizeObserver notifications cannot strand a fallback raster.
      this._renderScaleRetry = setTimeout(() => this._applyRenderScale(), 0);
      if (this.hasAttribute("controls")) {
        this._buildControls();
        this._setupGestures();
      } else {
        this._stage.appendChild(this._playbtn);
      }
      this._stage.appendChild(this._veil);
      const actionableDiags = diags.filter((d) => d.severity === "error" || d.severity === "warning");
      if (actionableDiags.length > 0) {
        console.warn(`amx-player: ${src} built with ${actionableDiags.length} diagnostic(s)`, actionableDiags[0]);
      }

      this._buildDiagnostics = diags;
      this._editorDiagnosticsLoaded = this.hasAttribute("data-editor-diagnostics");
      this._editorDiagnosticsPromise = null;
      this._state = "ready";
      this._setLoadStage("ready");
      player = null;
      candidate = null;
      // Apply vars changed during loading; the just-built document lacks them.
      this._syncVars();
      if (this._pendingBackendLost) {
        const lost = this._pendingBackendLost;
        this._pendingBackendLost = null;
        this._handleBackendLost(lost);
      }
      if (this._shouldAutoplay()) {
        this._loop = this.hasAttribute("loop");
        this.play();
      } else if (!this.hasAttribute("controls") && !this._isSealed()) {
        this._playbtn.classList.add("show");
      }
      this._queueCueChange();
      this._queueFrameDiagnostics();
      this.dispatchEvent(new CustomEvent(AMX_EVENTS.READY, { bubbles: true }));
    } catch (err) {
      if (!this._isCurrentOperation(generation) || err?.name === "AbortError") return;
      controller.abort();
      if (this._player === player) {
        this._backendUnregister?.();
        this._backendUnregister = null;
        this._player = null;
      }
      if (candidate && this._loadedBundle === candidate) {
        this._loadedBundle = null;
        this._loadedSource = null;
      }
      if (this._canvas) this._canvas.hidden = true;
      this._state = "error";
      this._setLoadStage("error");
      const normalized = playerError(err, "resource");
      this._settleVarsWaiters?.(normalized);
      console.error(`amx-player: failed to load scene "${src}":`, normalized);
      const labels = playerLabels(this.lang);
      const message = normalized.kind === "capability" && isGraphicsBackendError(normalized.message)
        ? labels.graphicsUnavailable
        : labels.loadFailed + " " + normalized.message;
      this._showVeil(message, true);
      dispatchPlayerError(this, src, normalized);
    } finally {
      releasePreparedBundle(candidate);
      if (playerPromise) {
        playerPromise.then((latePlayer) => {
          if (latePlayer && latePlayer !== this._player) this._freePlayer(latePlayer);
        }, () => {});
      }
      if (player && player !== this._player) this._freePlayer(player);
      if (generation === this._operationGeneration) this._operationController = null;
    }
  },

  _buildControls() {
    const labels = playerLabels(this.lang);
    const strip = document.createElement("div");
    strip.className = "strip amx-transport";
    strip.setAttribute("role", "region");
    strip.setAttribute("aria-label", labels.playback);

    const playToggle = document.createElement("button");
    playToggle.type = "button";
    playToggle.className = "strip-btn play-toggle";
    playToggle.setAttribute("aria-label", labels.play);
    playToggle.innerHTML = ICONS.play;
    playToggle.addEventListener("click", (e) => {
      e.stopPropagation();
      this.togglePlay(false);
    });

    const track = document.createElement("div");
    track.className = "track amx-timeline";
    track.tabIndex = 0;
    track.setAttribute("role", "slider");
    track.setAttribute("aria-label", labels.timeline);
    track.setAttribute("aria-valuemin", "0");
    track.setAttribute("aria-valuemax", String(this._duration));

    const trackBar = document.createElement("div");
    trackBar.className = "amx-rail";
    trackBar.setAttribute("aria-hidden", "true");

    const fill = document.createElement("div");
    fill.className = "amx-fill";
    const cursorTrack = document.createElement("div");
    cursorTrack.className = "amx-cursor-track";
    const cursor = document.createElement("div");
    cursor.className = "amx-cursor";
    cursorTrack.append(cursor);

    // Keep landmark marks separate so edits can replace them without rebuilding controls.
    this._marks = document.createElement("div");
    this._marks.className = "amx-marks";
    this._renderMarks();

    trackBar.append(fill, this._marks, cursorTrack);

    const scrubPill = document.createElement("div");
    scrubPill.className = "scrub-pill";
    scrubPill.setAttribute("aria-hidden", "true");

    trackBar.append(scrubPill);
    track.append(trackBar);

    const chip = document.createElement("span");
    chip.className = "chip amx-time";
    const speed = document.createElement("button");
    speed.type = "button";
    speed.className = "speed";
    speed.textContent = "1\u00d7";
    speed.setAttribute("aria-label", `${labels.speed} 1×`);
    speed.addEventListener("pointerdown", (e) => e.stopPropagation());
    speed.addEventListener("click", (e) => {
      e.stopPropagation();
      const RATES = [1, 1.5, 2, 0.5];
      this._rate = RATES[(RATES.indexOf(this._rate) + 1) % RATES.length];
      speed.textContent = `${this._rate}\u00d7`;
      speed.setAttribute("aria-label", `${labels.speed} ${this._rate}×`);
    });

    strip.append(playToggle, track, chip, speed);
    this.shadowRoot.append(strip);

    const updateMarksSnap = (snap) => {
      if (!this._marks) return;
      this._marks.querySelectorAll(".snapped").forEach((el) => el.classList.remove("snapped"));
      if (snap !== null) {
        for (const el of this._marks.children) {
          if (el.dataset.t && Math.abs(Number(el.dataset.t) - snap) < 1e-3) {
            el.classList.add("snapped");
          }
        }
        if (navigator.vibrate && this._lastSnappedMarker !== snap) {
          try { navigator.vibrate(10); } catch {}
        }
        this._lastSnappedMarker = snap;
      } else {
        this._lastSnappedMarker = null;
      }
    };

    const timeAt = (e) => {
      const rect = trackBar.getBoundingClientRect();
      if (rect.width <= 0 || !Number.isFinite(e.clientX)) return { time: this._time, pct: 0, snap: null };
      const frac = Math.min(Math.max((e.clientX - rect.left) / rect.width, 0), 1);
      const raw = frac * this._duration;
      const snap = findTimelineSnap(this._markers, raw, this._duration, rect.width);
      const targetTime = snap ?? raw;
      const snapFrac = this._duration > 0 ? targetTime / this._duration : frac;
      return { time: targetTime, pct: snapFrac, snap };
    };

    const updateScrubPill = (t, pct) => {
      scrubPill.style.setProperty("--amx-peek-position", `${pct * 100}%`);
      const frameNum = Math.round(t * FRAME_RATE);
      scrubPill.textContent = `${t.toFixed(2)}s (f${frameNum})`;
      scrubPill.classList.add("show");
    };

    track.addEventListener("pointerenter", (e) => {
      if (e.pointerType !== "mouse" || this._scrubbing) return;
      const { time, pct, snap } = timeAt(e);
      updateScrubPill(time, pct);
      updateMarksSnap(snap);
    });

    track.addEventListener("pointermove", (e) => {
      const { time, pct, snap } = timeAt(e);
      updateScrubPill(time, pct);
      updateMarksSnap(snap);
      if (this._scrubbing) {
        this.seek(time);
      }
    });

    track.addEventListener("pointerleave", (e) => {
      if (this._scrubbing) return;
      scrubPill.classList.remove("show");
      updateMarksSnap(null);
    });

    track.addEventListener("pointerdown", (e) => {
      try {
        track.setPointerCapture(e.pointerId);
      } catch {}
      this._resumeOnScrubEnd = this._playing;
      if (this._playing) {
        this.pause();
      }
      this._scrubbing = true;
      strip.classList.add("scrubbing");
      const { time, pct, snap } = timeAt(e);
      updateScrubPill(time, pct);
      updateMarksSnap(snap);
      this.seek(time);
      e.stopPropagation();
    });

    const finishScrub = () => {
      if (!this._scrubbing) return;
      this._scrubbing = false;
      strip.classList.remove("scrubbing");
      scrubPill.classList.remove("show");
      updateMarksSnap(null);
      if (this._resumeOnScrubEnd) {
        this._resumeOnScrubEnd = false;
        this.play();
      }
    };

    track.addEventListener("pointerup", finishScrub);
    track.addEventListener("pointercancel", finishScrub);
    track.addEventListener("lostpointercapture", finishScrub);

    strip.addEventListener("keydown", (e) => this._handleKeyDown(e));

    this._controls = { strip, playToggle, track, fill, cursor, cursorTrack, scrubPill, chip, speed, labels };
    this._syncControls();
  },

  /// Rebuild landmark marks from the current document; edits may move them.
  _renderMarks() {
    if (this._marks) renderTimelineMarks(this._marks, this._markers, this._duration);
  },

  /// The next (dir=1) or previous (dir=-1) landmark at or after the playhead:
  /// keyframes, scene starts, and transition edges. Falls back to a 1 s step
  /// when the document has no landmarks.
  _nextLandmark(dir) {
    const pts = [];
    for (const m of this._markers) {
      if (m.kind === "cue") continue;
      pts.push(m.t);
      if (m.kind === "transition" && m.dur > 0) pts.push(m.t + m.dur);
    }
    pts.sort((a, b) => a - b);
    const eps = 1e-3;
    if (dir > 0) {
      const next = pts.find((t) => t > this._time + eps);
      return next ?? Math.min(this._time + 1, this._duration);
    }
    const prev = [...pts].reverse().find((t) => t < this._time - eps);
    return prev ?? Math.max(this._time - 1, 0);
  },

  /// Called from rAF. Write playhead transforms freely, but cache discrete
  /// controls (especially SVG innerHTML) to avoid recreating DOM every frame.
  _syncControls({ immediate = false } = {}) {
    const c = this._controls;
    if (!c) return;
    // Reset discrete control caches when the document or controls change.
    let s = this._syncCache;
    if (!s || s.track !== c.track || s.duration !== this._duration
        || s.debugMode !== this._debugFrame) {
      s = this._syncCache = {
        track: c.track, duration: this._duration, debugMode: this._debugFrame,
        icon: null, label: null, chip: null, chipAt: -Infinity, value: null, dbg: null,
      };
    }
    // Clamp loop hold time for UI controls, which use timeline coordinates.
    const shown = Math.min(this._time, this._duration);
    const frac = this._duration > 0 ? shown / this._duration : 0;
    c.fill.style.transform = `scaleX(${frac})`;
    if (c.cursorTrack) {
      c.cursorTrack.style.transform = `translateX(${frac * 100}%)`;
    } else {
      c.cursor.style.left = `${frac * 100}%`;
    }

    let icon;
    let label;
    if (this._playing) {
      icon = ICONS.pause;
      label = c.labels.pause;
    } else if (this._time >= this._duration && !this._looping()) {
      icon = ICONS.replay;
      label = c.labels.replay;
    } else {
      icon = ICONS.play;
      label = c.labels.play;
    }
    if (icon !== s.icon) {
      c.playToggle.innerHTML = icon;
      s.icon = icon;
      s.chipAt = -Infinity; // a state change must refresh the readout immediately
    }
    if (label !== s.label) {
      c.playToggle.setAttribute("aria-label", label);
      s.label = label;
    }

    const now = performance.now();
    // A paused, scrubbed, or explicit seek may redraw once, so its readout and
    // slider value must refresh immediately; during 60 Hz playback, throttle both.
    const chipDue = immediate || !this._playing || this._scrubbing || now - s.chipAt >= 100;
    if (chipDue) {
      let text;
      let dbg;
      if (this._debugFrame) {
        // Report raster scale to distinguish raster shimmer from a geometry defect.
        const rs = this._renderScale ?? 1;
        text = `f${this.frame} / ${this.totalFrames}  ${shown.toFixed(3)}s  @${FRAME_RATE}fps  rs${rs.toFixed(2)}`;
        dbg = true;
      } else {
        text = `${shown.toFixed(1)} / ${this._duration.toFixed(1)}`;
        dbg = false;
      }
      if (text !== s.chip) {
        c.chip.textContent = text;
        s.chip = text;
      }
      if (dbg !== s.dbg) {
        c.chip.classList.toggle("dbg", dbg);
        s.dbg = dbg;
      }
      // Use the actual slider position; the display rounding can exceed its maximum.
      const value = String(shown);
      if (value !== s.value) {
        c.track.setAttribute("aria-valuenow", value);
        s.value = value;
      }
      s.chipAt = now;
    }
  },
};

export class AmxPlayerLoad extends AmxPlayerBase {}
composePrototype(AmxPlayerLoad.prototype, viewMethods, documentMethods, loadMethods);
