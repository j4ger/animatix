import { playerLabels } from "./labels.js";
import * as core from "./core.js";
const { REDUCED_MOTION, SAVE_DATA, FADE_EACH, ICONS, arbitrateConcurrency } = core;
import { AmxPlayerBase, composePrototype } from "./base.js";
import { playerStyles } from "./styles.js";
import { documentMethods } from "./document.js";

export const viewMethods = {
  _renderSkeleton() {
    clearTimeout(this._skeletonFadeTimer);
    this._skeletonFadeTimer = null;
    // Reserve aspect and control space before lazy loading to avoid reflow.
    this._stage = document.createElement("div");
    this._stage.className = "stage";
    const title = this.getAttribute("title") || "";
    const style = document.createElement("style");
    style.textContent = playerStyles;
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
    this._canvas.setAttribute("role", "img");
    this._canvas.setAttribute("aria-label", title || playerLabels(this.lang).scene);

    this._hudFlash = document.createElement("div");
    this._hudFlash.className = "hud-flash";
    this._hudFlash.setAttribute("aria-hidden", "true");
    this._stage.appendChild(this._hudFlash);

    this._hudSkip = document.createElement("div");
    this._hudSkip.className = "hud-skip";
    this._hudSkip.setAttribute("aria-hidden", "true");
    this._stage.appendChild(this._hudSkip);

    this._frameDiagnosticStatus = document.createElement("div");
    this._frameDiagnosticStatus.className = "frame-diagnostic";
    this._frameDiagnosticStatus.setAttribute("role", "status");
    this._stage.appendChild(this._frameDiagnosticStatus);
    this._resetFrameDiagnostics();

    this._veil = document.createElement("div");
    this._veil.className = "veil";

    this._playbtn = document.createElement("button");
    this._playbtn.type = "button";
    this._playbtn.className = "playbtn";
    this._playbtn.setAttribute("aria-label", playerLabels(this.lang).play);
    this._playbtn.innerHTML = ICONS.playBig;
    this._playbtn.addEventListener("click", () => this.play());

    this._controls = null;
    this._marks = null;
    this._applyFit();
  },

  _resetFrameDiagnostics() {
    this._frameDiagnosticSnapshot = null;
    this._frameDiagnosticTime = undefined;
    this._frameDiagnosticKey = "";
    const status = this._frameDiagnosticStatus;
    if (status) {
      status.hidden = true;
      status.textContent = "";
    }
  },

  _showVeil(text, isError) {
    // no-veil lets a custom poster show through without hiding error messages.
    if (!isError && this.hasAttribute("no-veil")) return;
    this._veil.className = `veil show${isError ? " error" : ""}`;
    if (isError) this._veil.setAttribute("role", "alert");
    else this._veil.removeAttribute("role");
    this._veil.replaceChildren();
    const msg = document.createElement("div");
    msg.textContent = text;
    this._veil.appendChild(msg);
    if (isError) {
      const retry = document.createElement("button");
      retry.type = "button";
      retry.className = "retry-btn";
      retry.textContent = playerLabels(this.lang).retry;
      retry.addEventListener("click", () => {
        this._visible = true;
        this._resetForReload();
      });
      this._veil.appendChild(retry);
    }
    if (!this._veil.isConnected) this.shadowRoot.appendChild(this._veil);
  },

  _hideVeil() {
    this._veil.className = "veil";
    this._veil.removeAttribute("role");
  },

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
  },

  _triggerSkipHud(text, isRight) {
    if (!this._hudSkip) return;
    this._hudSkip.className = `hud-skip ${isRight ? "right" : "left"} show`;
    this._hudSkip.textContent = text;
    clearTimeout(this._skipHudTimer);
    this._skipHudTimer = setTimeout(() => {
      this._hudSkip?.classList.remove("show");
    }, 450);
  },

  // ── loop timing ─────────────────────────────────────────────────

  _looping() {
    return this.hasAttribute("loop") || this._loop === true;
  },

  /// A loop's hold rests on the finished frame before restarting the build-up.
  _configureCycle() {
    const attr = this.getAttribute("hold");
    const parsed = attr === null ? NaN : Number(attr);
    const hold = Number.isFinite(parsed) && parsed >= 0 ? Math.min(parsed, 30) : 0.7;
    this._holdSeconds = hold;
    this._cycle = this._duration + hold;
    // Both dissolves live inside the rest window and never eat the timeline.
    this._fade = hold > 0 ? Math.min(FADE_EACH, hold / 2, this._duration / 4) : 0;
  },

  /// Canvas opacity at the current cycle position.
  _loopAlpha() {
    if (!this._playing || !this._looping() || this._fade <= 0) return 1;
    if (this._time < this._fade) return this._time / this._fade;
    const fadeOutStart = this._cycle - this._fade;
    if (this._time > fadeOutStart) return Math.max(0, (this._cycle - this._time) / this._fade);
    return 1;
  },

  // ── lifecycle ───────────────────────────────────────────────────

  _setupObserver() {
    this._observer?.disconnect();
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
  },

  /// Resume a sealed autoplay embed without overriding reduced-motion/save-data.
  _resumeSealed() {
    if (this._state !== "ready" || !this.hasAttribute("autoplay")) return;
    if (REDUCED_MOTION || SAVE_DATA) return;
    this.play();
  },

  _shouldAutoplay() {
    return this.hasAttribute("autoplay") && !REDUCED_MOTION && !SAVE_DATA;
  },

  _fontUrls() {
    const raw = this.getAttribute("data-fonts");
    if (!raw) return [];
    const seen = new Set();
    const urls = [];
    for (const value of raw.split(/\s+/).filter(Boolean)) {
      try {
        const parsed = new URL(value, document.baseURI);
        if (parsed.protocol !== "https:" && parsed.protocol !== "http:") {
          console.warn(`amx-player: unsupported font URL scheme '${parsed.protocol}' skipped`);
          continue;
        }
        const url = parsed.href;
        if (!seen.has(url)) {
          seen.add(url);
          urls.push(url);
        }
      } catch (err) {
        console.warn(`amx-player: invalid font URL '${value}' skipped (${err.message})`);
      }
    }
    return urls;
  },
};

export class AmxPlayerView extends AmxPlayerBase {}
composePrototype(AmxPlayerView.prototype, viewMethods, documentMethods);
