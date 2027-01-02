import { playerLabels } from "./labels.js";
import * as core from "./core.js";
const { FRAME_RATE, ICONS, instances, ensureLoop, unparkInstance } = core;
import { AmxPlayerBase, composePrototype } from "./base.js";
import { viewMethods } from "./view.js";
import { documentMethods } from "./document.js";
import { loadMethods } from "./load.js";

export const inputMethods = {
  _mapPointerToScene(clientX, clientY) {
    const rect = this._canvas.getBoundingClientRect();
    const sceneW = this._player?.width?.() || this._sceneWidth || rect.width || 1;
    const sceneH = this._player?.height?.() || this._sceneHeight || rect.height || 1;
    const canvasW = rect.width || 1;
    const canvasH = rect.height || 1;
    const scale = this._fit?.() === "cover"
      ? Math.max(canvasW / sceneW, canvasH / sceneH)
      : Math.min(canvasW / sceneW, canvasH / sceneH);
    const drawW = sceneW * scale;
    const drawH = sceneH * scale;
    const offsetX = (canvasW - drawW) * 0.5;
    const offsetY = (canvasH - drawH) * 0.5;
    const x = Math.max(0, Math.min(sceneW, (clientX - rect.left - offsetX) / scale));
    const y = Math.max(0, Math.min(sceneH, (clientY - rect.top - offsetY) / scale));
    return { x, y };
  },

  _forwardPointer(eventName, e, down) {
    if (!this._player?.dispatch_pointer_event || this._state !== "ready") return false;
    const { x, y } = this._mapPointerToScene(e.clientX, e.clientY);
    const changed = this._player.dispatch_pointer_event(this._time || 0, eventName, x, y, down);
    if (changed || (this._player.frame_deps_bits?.(this._time || 0) & 1)) {
      this._renderCurrentFrame?.();
      if (this._player.has_active_pose_transitions?.(this._time || 0)) {
        instances.add(this);
        ensureLoop();
      }
    }
    return changed;
  },

  _setupGestures() {
    this._gestureController?.abort();
    const controller = new AbortController();
    this._gestureController = controller;
    const { signal } = controller;
    this._canvas.tabIndex = 0;
    this._pointerDown = false;
    this._canvas.addEventListener("pointermove", (e) => {
      if (!this._player?.dispatch_pointer_event) return;
      this._forwardPointer("pointermove", e, this._pointerDown);
    }, { signal });
    this._canvas.addEventListener("pointerup", (e) => {
      this._pointerDown = false;
      this._forwardPointer("pointerup", e, false);
    }, { signal });
    this._canvas.addEventListener("pointerleave", (e) => {
      this._pointerDown = false;
      this._forwardPointer("pointer_leave", e, false);
    }, { signal });
    this._canvas.addEventListener("pointerdown", (e) => {
      this._pointerDown = true;
      if (this._forwardPointer("click", e, true)) {
        e.preventDefault();
        return;
      }
      if (!this._controls && !this.hasAttribute("controls") && this._isSealed()) return;
      this._canvas.focus({ preventScroll: true });

      if (e.pointerType === "mouse") {
        if (this._isPresentation()) {
          this.stepNext();
        } else {
          this.togglePlay(true);
        }
        e.preventDefault();
        return;
      }

      const now = Date.now();
      const dt = now - this._lastTapTime;
      const dx = Math.abs(e.clientX - this._lastTapX);

      if (dt < 280 && dx < 48) {
        clearTimeout(this._singleTapTimer);
        this._lastTapTime = 0;
        const rect = this._canvas.getBoundingClientRect();
        const relX = rect.width > 0 ? (e.clientX - rect.left) / rect.width : 0.5;

        if (this._isPresentation()) {
          if (relX < 0.35) {
            this.stepPrev();
          } else {
            this.stepNext();
          }
        } else if (relX < 0.35) {
          const prev = this._nextLandmark(-1);
          this.seek(prev);
          this._triggerSkipHud(playerLabels(this.lang).hudKeyframePrev, false);
        } else if (relX > 0.65) {
          const next = this._nextLandmark(1);
          this.seek(next);
          this._triggerSkipHud(playerLabels(this.lang).hudKeyframeNext, true);
        } else {
          this.togglePlay(true);
        }
      } else {
        this._lastTapTime = now;
        this._lastTapX = e.clientX;
        clearTimeout(this._singleTapTimer);
        this._singleTapTimer = setTimeout(() => {
          if (this._isPresentation()) {
            this.stepNext();
          } else {
            this.togglePlay(true);
          }
        }, 280);
      }
      e.preventDefault();
    }, { signal });

    this._canvas.addEventListener("keydown", (e) => this._handleKeyDown(e), { signal });
  },

  _handleKeyDown(e) {
    if (e.target && (e.target.tagName === "INPUT" || e.target.tagName === "TEXTAREA" || e.target.tagName === "SELECT" || e.target.isContentEditable)) {
      return;
    }
    if (this._isPresentation()) {
      if (
        e.key === " " ||
        e.key === "ArrowRight" ||
        e.key === "PageDown" ||
        e.key === "Enter" ||
        e.key === "n" ||
        e.key === "N"
      ) {
        e.preventDefault();
        e.stopPropagation();
        this.stepNext();
        return;
      }
      if (
        e.key === "ArrowLeft" ||
        e.key === "PageUp" ||
        e.key === "p" ||
        e.key === "P" ||
        e.key === "Backspace"
      ) {
        e.preventDefault();
        e.stopPropagation();
        this.stepPrev();
        return;
      }
      if (e.key === "b" || e.key === "B") {
        e.preventDefault();
        e.stopPropagation();
        this._blackout = !this._blackout;
        this._stage.classList.toggle("blackout", this._blackout);
        const labels = playerLabels(this.lang);
        this._triggerSkipHud(this._blackout ? labels.hudBlackout : labels.hudResume, true);
        return;
      }
      if (e.key === "f" || e.key === "F") {
        e.preventDefault();
        e.stopPropagation();
        if (!document.fullscreenElement) {
          this.requestFullscreen?.().catch(() => {});
        } else {
          document.exitFullscreen?.().catch(() => {});
        }
        return;
      }
    }
    if (e.key === " " || e.key === "k" || e.key === "K") {
      e.preventDefault();
      e.stopPropagation();
      this.togglePlay(true);
    } else if (e.key === "ArrowLeft") {
      e.preventDefault();
      e.stopPropagation();
      if (e.shiftKey) {
        this.stepFrame(-1);
      } else {
        const prev = this._nextLandmark(-1);
        this.seek(prev);
        this._triggerSkipHud(playerLabels(this.lang).hudKeyframePrev, false);
      }
    } else if (e.key === "ArrowRight") {
      e.preventDefault();
      e.stopPropagation();
      if (e.shiftKey) {
        this.stepFrame(1);
      } else {
        const next = this._nextLandmark(1);
        this.seek(next);
        this._triggerSkipHud(playerLabels(this.lang).hudKeyframeNext, true);
      }
    } else if (e.key === "," || e.key === "<") {
      e.preventDefault();
      e.stopPropagation();
      this.stepFrame(-1);
    } else if (e.key === "." || e.key === ">") {
      e.preventDefault();
      e.stopPropagation();
      this.stepFrame(1);
    } else if (e.key === "j" || e.key === "J") {
      e.preventDefault();
      e.stopPropagation();
      this.seek(Math.max(this._time - 1, 0));
      this._triggerSkipHud(playerLabels(this.lang).hudSkipBack, false);
    } else if (e.key === "l" || e.key === "L") {
      e.preventDefault();
      e.stopPropagation();
      this.seek(Math.min(this._time + 1, this._duration));
      this._triggerSkipHud(playerLabels(this.lang).hudSkipForward, true);
    } else if (e.key === "Home" || e.key === "0") {
      e.preventDefault();
      e.stopPropagation();
      this.seek(0);
      this._triggerSkipHud("0:00", false);
    } else if (e.key === "End") {
      e.preventDefault();
      e.stopPropagation();
      this.seek(this._duration);
      this._triggerSkipHud(playerLabels(this.lang).hudEnd, true);
    } else if (e.key === "d" || e.key === "D") {
      e.preventDefault();
      e.stopPropagation();
      this._debugFrame = !this._debugFrame;
      this._syncControls();
    } else if (e.key === "c" || e.key === "C") {
      e.preventDefault();
      e.stopPropagation();
      const line = this.debugReport();
      navigator.clipboard?.writeText(line).catch(() => {});
      console.log(line);
      this._triggerSkipHud(playerLabels(this.lang).hudCopiedReport, true);
    }
  },

  togglePlay(showHud = true) {
    if (this._playing) {
      this.pause();
      if (showHud) this._triggerHud(ICONS.pause);
    } else {
      this.play();
      if (showHud) this._triggerHud(ICONS.play);
    }
  },

  stepFrame(dir) {
    if (this._playing) {
      this.pause();
    }
    const target = Math.min(Math.max(this._time + dir / FRAME_RATE, 0), this._duration);
    this.seek(target);
    const frameNum = Math.round(this._time * FRAME_RATE);
    this._triggerSkipHud(dir > 0 ? `+1f (f${frameNum})` : `-1f (f${frameNum})`, dir > 0);
  },

  play() {
    if (this._backendSuspended) {
      this._backendResumeRequested = true;
      return;
    }
    if (this._state !== "ready") return;
    if (!this._player?.has_document()) return;
    // play() at the poster restarts the build-up instead of continuing the hold.
    if (this._time >= this._duration) this._time = 0;
    this._playing = true;
    this._pausedByVisibility = false;
    // Starting by any route leaves parking; otherwise a running embed
    // remains outside the scheduler's live set.
    this._parkedFromPage = false;
    unparkInstance(this);
    // Only explicit play claims a pin; observer resumes must not override proximity.
    if (!this._schedulerResume) this._pinPlayAt = performance.now();
    // Paused embeds miss quality and layout updates; apply the current scale now.
    this._applyRenderScale();
    this._playbtn.classList.remove("show");
    this._syncControls();
    instances.add(this);
    ensureLoop();
  },

  _isPresentation() {
    return this.hasAttribute("presentation") || this.getAttribute("mode") === "presentation";
  },

  get presentation() {
    return this._isPresentation();
  },

  set presentation(val) {
    if (val) {
      this.setAttribute("presentation", "");
    } else {
      this.removeAttribute("presentation");
    }
  },

  get pausePoints() {
    return [...this._pausePoints];
  },

  /// Advance to the next presentation pause point, or resume playing towards it.
  stepNext() {
    this._applyPresentationStep(false);
  },

  /// Step backward to the previous presentation pause point.
  stepPrev() {
    this._applyPresentationStep(true);
  },

  _applyPresentationStep(backward) {
    if (this._state !== "ready" || !this._player) return;
    const decision = this._player.presentation_step(this._time, this._playing, backward);
    if (!decision) return;
    const [action, time] = decision;
    if (time !== undefined && time !== null) this.seek(time);
    if (action === "pause" || action === "start") {
      this._pausedAtStep = true;
      this.pause();
      if (action === "pause") this._triggerStepHud();
      else this._triggerSkipHud(playerLabels(this.lang).hudStart, false);
    } else {
      const labels = playerLabels(this.lang);
      this._pausedAtStep = false;
      this.play();
      this._triggerSkipHud({step: labels.hudStepNext, restart: labels.hudRestart, end: labels.hudEndStep}[action], true);
    }
  },
};

export class AmxPlayerInput extends AmxPlayerBase {}
composePrototype(AmxPlayerInput.prototype, viewMethods, documentMethods, loadMethods, inputMethods);
