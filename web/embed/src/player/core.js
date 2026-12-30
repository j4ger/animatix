const FRAME_RATE = 60;

// Namespaced flag enables the strip readout and HUD on a deployed page
// without taking over a host site's ?debug flag.
const DEBUG_BY_URL = /[?&]amxdebug\b/.test(location.search);

// HUD counters: committed 60 Hz steps vs actual embed draws (see hud.js).
// Share them across bundle URLs: only the first import registers the element
// and drives playback, but a later import may mount the reading HUD.
const stats = (globalThis.__amxStats ??= { steps: 0, renders: 0 });

const REDUCED_MOTION = window.matchMedia?.("(prefers-reduced-motion: reduce)").matches ?? false;
const SAVE_DATA = navigator.connection?.saveData === true;

// The loop dissolve is capped to a third of the cycle to leave a full-opacity rest.
const FADE_EACH = 0.28;

// Play/pause glyphs shared by the strip and center affordance.
const ICONS = {
  playBig:
    '<svg width="26" height="26" viewBox="0 0 18 18" fill="currentColor" aria-hidden="true"><path d="M4.5 2.2v13.6L15.5 9z"/></svg>',
  play:
    '<svg width="18" height="18" viewBox="0 0 18 18" fill="currentColor" aria-hidden="true"><path d="M4.5 2.2v13.6L15.5 9z"/></svg>',
  pause:
    '<svg width="18" height="18" viewBox="0 0 18 18" fill="currentColor" aria-hidden="true"><path d="M4.5 3h3v12h-3zm6 0h3v12h-3z"/></svg>',
  replay:
    '<svg width="18" height="18" viewBox="0 0 18 18" fill="currentColor" aria-hidden="true"><path d="M9 3a6 6 0 1 0 6 6h-2a4 4 0 1 1-4-4V2l4 3-4 3V5z"/></svg>',
  stepPrev:
    '<svg width="16" height="16" viewBox="0 0 18 18" fill="currentColor" aria-hidden="true"><path d="M12 4l-6 5 6 5zM4 4h2v10H4z"/></svg>',
  stepNext:
    '<svg width="16" height="16" viewBox="0 0 18 18" fill="currentColor" aria-hidden="true"><path d="M6 4l6 5-6 5zM12 4h2v10h-2z"/></svg>',
};

// ── shared render loop ──────────────────────────────────────────────

const instances = new Set();
// Parked embeds stay eligible for the next live slot but must cost no ticks or draws.
const parkedInstances = new Set();
let rafRunning = false;
let lastT = 0;
let pendingDt = 0;

// Adaptive quality uses achieved rAF cadence, not CPU encode time:
// queue.submit returns before GPU work (docs/performance_evaluation.md §3.5).
// Ignore scroll, hidden tabs and isolated stalls. Missed-vsync pressure
// lowers page cadence and trials smaller full-canvas rasters at the floor.
// A slow Space3D embed can reduce its local depth sampling before dropping below 30 Hz.
const QUALITY_STEPS = [1, 0.85, 0.7, 0.55, 0.42, 0.32, 0.25];

const MAX_FPS = 60;
const FLOOR_FPS = 20;
// Headless/occluded windows deliver no rAF callbacks, so a probe may drive the
// scheduler by hand via `?amxmanualtick`. Production never sets this.
const MANUAL_TICK = /(?:\?|&)amxmanualtick\b/.test(location.search);
// Time budget across live embeds; reserve headroom for layout and scrolling.
const PAGE_BUDGET_MS_PER_S = 900;
const BUDGET_HEADROOM = 0.9;
// Cap total display-matched area before quality scaling, even when every
// frame hits its deadline. Override via finite positive __amxPageRasterPixels.
const MAX_PAGE_RASTER_PIXELS = 4_000_000;
// Estimate display refresh without including synchronous WASM build stalls.
let refreshInterval = 1000 / 60;
let refreshFrames = 0;
let refreshSum = 0;

// Frame-pressure bookkeeping. `lastCommittedT` is updated ONLY on a committed
// 60 Hz step, so a 120/144 Hz display still measures ~16.7 ms per step.
const CADENCE_STEPS = [60, 50, 40, 30, 24, 20];
const MISSED_STEP_MS = (1000 / FRAME_RATE) * 1.4; // >23.3 ms at 60 Hz
const EXOGENOUS_GAP_MS = 200;
let cadenceStep = 0;
let pagePressure = 0;
let lastCommittedT = 0;
let pressureSteps = 0;
let pressureMissed = 0;
let cleanWindows = 0;
let longGapRun = 0;
let maxRendersPerTick = 1;
let lastWindowAt = 0;
const pausedByVisibility = new Set();

/// Advance all playing clocks; draw only embeds whose cadence is due.
function tick(t) {
  // Seed from the first tick so a probe's virtual clock never mixes with
  // performance.now(), including for pressure and committed-step windows.
  if (lastT === 0) {
    lastT = t;
    lastWindowAt = t;
    lastCommittedT = t;
    pendingDt = 0;
    requestAnimationFrame(tick);
    return;
  }
  const rawDt = t - lastT;
  lastT = t;

  // Ignore long intervals while learning refresh: serialized WASM builds
  // during arrival can otherwise bias the estimate for the rest of the page.
  if (refreshFrames < 40) {
    if (rawDt > 2 && rawDt < 40) {
      refreshSum += rawDt;
      refreshFrames += 1;
    }
    if (refreshFrames === 40) {
      const avg = refreshSum / 40;
      if (avg > 3 && avg < 40) refreshInterval = avg;
    }
  }

  if (!MANUAL_TICK && document.visibilityState === "hidden") {
    rafRunning = false;
    return;
  }
  // A single long gap may be a tab resume or CPU stall. Clamp and measure
  // repeated gaps so slow GPU rendering still registers as pressure.
  if (rawDt > EXOGENOUS_GAP_MS) {
    longGapRun += 1;
    if (longGapRun < 2) {
      pendingDt = 0;
      lastCommittedT = t;
      for (const inst of instances) inst._reseedClock();
      requestAnimationFrame(tick);
      return;
    }
  } else {
    longGapRun = 0;
  }

  pendingDt += Math.min(rawDt / 1000, 0.1);
  // Accumulate time to avoid skipping authored 60 Hz steps on 120/144 Hz displays.
  const frameMs = 1000 / FRAME_RATE;
  if (pendingDt * 1000 < frameMs - 1) {
    requestAnimationFrame(tick);
    return;
  }
  const dt = pendingDt;
  pendingDt = 0;
  const now = performance.now();
  stats.steps += 1;

  // Use committed rAF gaps: synthetic probe timestamps advance independently
  // of performance.now() and render-call cost.
  const committedInterval = lastCommittedT > 0
    ? Math.min(Math.max(t - lastCommittedT, 0), EXOGENOUS_GAP_MS)
    : 0;
  lastCommittedT = t;
  const scrollActive = now - lastScrollAt < SCROLL_SETTLE_MS;
  const measurable = (MANUAL_TICK || document.visibilityState === "visible")
    && !scrollActive && committedInterval > 0;
  if (measurable) {
    pressureSteps += 1;
    if (committedInterval > MISSED_STEP_MS) pressureMissed += 1;
  }

  let anyPlaying = false;
  let rendersThisTick = 0;
  let scheduled = false;
  try {
    for (const inst of instances) {
      try {
        if (!inst.advance(dt)) continue;
        anyPlaying = true;
        if (inst._wantRender && inst._dueRender(now) && rendersThisTick < maxRendersPerTick) {
          const t0 = performance.now();
          inst._renderScene();
          inst._noteRenderMs(performance.now() - t0, now);
          inst._wantRender = false;
          rendersThisTick += 1;
          stats.renders += 1;
        }
      } catch (error) {
        console.error("amx-player: frame tick failed", error);
        inst._wantRender = false;
      }
    }

    if (anyPlaying) {
      // Use elapsed rAF time for the window. Clamped dt would delay decisions
      // precisely when slow renders make pressure highest.
      if (t - lastWindowAt >= 500) {
        lastWindowAt = t;
        pagePressure = pressureSteps > 0 ? pressureMissed / pressureSteps : 0;
        pressureSteps = 0;
        pressureMissed = 0;
        let reducedSpatial = false;
        let reducedSupersample = false;
        for (const inst of instances) {
          if (inst._visible && inst._playing && inst._state === "ready") {
            const spatial = inst._adaptSpatialQuality?.(
              pagePressure, cleanWindows + 1
            ) || false;
            reducedSpatial = reducedSpatial || spatial;
            const supersample = inst._adaptSupersample?.(
              pagePressure, { deferReduce: spatial }
            ) || false;
            reducedSupersample = reducedSupersample || supersample;
          }
        }
        if (pagePressure > 0.25) {
          if (!reducedSupersample && (!reducedSpatial || CADENCE_STEPS[cadenceStep] > 30)) {
            cadenceStep = Math.min(CADENCE_STEPS.length - 1, cadenceStep + 1);
          }
          cleanWindows = 0;
        } else if (pagePressure < 0.05) {
          cleanWindows += 1;
          if (cleanWindows >= 3) {
            cadenceStep = Math.max(0, cadenceStep - 1);
            cleanWindows = 0;
          }
        } else {
          cleanWindows = 0;
        }
        allocateBudget();
      }
      requestAnimationFrame(tick);
      scheduled = true;
    }
  } finally {
    if (!scheduled) rafRunning = false;
  }
}

/// Read the raster budget at allocation time so pages and probes can override it.
function pageRasterBudget() {
  const override = Number(window.__amxPageRasterPixels);
  return Number.isFinite(override) && override > 0 ? override : MAX_PAGE_RASTER_PIXELS;
}

// A fixed full-target pass per embed limits concurrency even at small rasters
// (docs/performance_evaluation.md §3.5). __amxMaxPlaying caps live embeds
// nearest viewport center; the scheduler parks and resumes the rest without a
// play affordance or reload. Unset/zero preserves all visible playback.
function maxPlaying() {
  const value = Number(window.__amxMaxPlaying);
  return Number.isFinite(value) && value >= 1 ? Math.floor(value) : Infinity;
}

/// CSS pixel distance; exclude display:none deck slides from the live slots.
function viewportDistance(inst) {
  const rect = inst.getBoundingClientRect?.();
  if (!rect || (rect.width === 0 && rect.height === 0)) return Infinity;
  return Math.abs((rect.top + rect.bottom) / 2 - window.innerHeight / 2);
}

/// playback.js owns playing state; this set tracks eligibility for live slots.
function parkInstance(inst) {
  parkedInstances.add(inst);
}

function unparkInstance(inst) {
  parkedInstances.delete(inst);
}

/// Read layout only in budget/visibility callbacks, not each frame. Visibility
/// changes can then reassign the live slot before the next 500 ms budget window.
function arbitrateConcurrency() {
  const cap = maxPlaying();
  if (!Number.isFinite(cap)) {
    // Release every parked embed when the page disables the cap.
    for (const inst of [...parkedInstances]) inst._unparkFromPage?.();
    return;
  }
  const candidates = [];
  for (const inst of instances) {
    if (inst._state === "ready" && inst._visible && inst._playing) candidates.push(inst);
  }
  for (const inst of parkedInstances) {
    if (inst.isConnected && inst._state === "ready" && inst._visible) candidates.push(inst);
  }
  if (candidates.length <= cap) {
    // Explicitly paused embeds are in neither set.
    for (const inst of candidates) inst._unparkFromPage?.();
    return;
  }
  // Temporarily pin explicit play ahead of proximity so the very next
  // election cannot immediately re-park the embed the reader just started.
  const now = performance.now();
  const pinned = (inst) => (now - (inst._pinPlayAt || 0) < 15000 ? 1 : 0);
  candidates.sort((a, b) => pinned(b) - pinned(a) || viewportDistance(a) - viewportDistance(b));
  for (let i = 0; i < candidates.length; i += 1) {
    if (i < cap) candidates[i]._unparkFromPage?.();
    else candidates[i]._parkFromPage?.();
  }
}

/// Share cadence across live embeds, staggering the costliest first and
/// limiting draws per tick. CPU cost orders draws but cannot drive adaptation.
function allocateBudget() {
  arbitrateConcurrency();
  const active = [];
  for (const inst of instances) {
    if (inst._visible && inst._playing && inst._state === "ready") active.push(inst);
  }
  const n = active.length;
  if (!n) return;
  active.sort((a, b) => (b._costMs || 0) - (a._costMs || 0));
  // Uniform square-root scaling with 5% slack preserves relative sharpness.
  // Defer while visible figures load: partial totals cause texture churn
  // during WASM build/upgrade (notably on software WebGPU).
  const anyLoading = [...instances].some((inst) => inst._visible && inst._state === "loading");
  const budget = pageRasterBudget();
  let totalDesired = 0;
  for (const inst of active) totalDesired += inst._desiredRasterPixels?.() ?? 0;
  const pagePixelScale = !anyLoading && totalDesired > budget * 1.05
    ? Math.max(0.25, Math.sqrt(budget / totalDesired))
    : 1;
  const pageTargetFps = CADENCE_STEPS[cadenceStep];
  const perInstanceMsPerSec = (PAGE_BUDGET_MS_PER_S * BUDGET_HEADROOM) / n;
  maxRendersPerTick = Math.max(1, Math.ceil(n * pageTargetFps / FRAME_RATE));
  for (let i = 0; i < n; i += 1) {
    active[i]._adaptBudget(pageTargetFps, perInstanceMsPerSec, i, n, pagePressure, pagePixelScale);
  }
}

function ensureLoop() {
  if (!rafRunning) {
    rafRunning = true;
    // Manual ticks seed lazily from the probe's virtual time.
    if (MANUAL_TICK) {
      lastT = 0;
      lastWindowAt = 0;
    } else {
      lastT = performance.now();
      lastWindowAt = performance.now();
    }
    lastCommittedT = 0;
    pressureSteps = 0;
    pressureMissed = 0;
    for (const inst of instances) inst._reseedClock();
    requestAnimationFrame(tick);
  }
}

// Test hook for headless or occluded windows where rAF cannot drive playback.
if (MANUAL_TICK) {
  // tick() seeds the clocks from the first virtual timestamp.
  lastT = 0;
  lastWindowAt = 0;
  window.__amxTick = (t) => tick(typeof t === "number" ? t : performance.now());
  window.__amxInstances = () => [...instances];
}

// Hidden tabs leave _playing set without a tick. Explicitly pause on hide
// and resume only the still-connected, ready, visible embeds paused here.
if (!MANUAL_TICK && typeof document.addEventListener === "function") {
  document.addEventListener("visibilitychange", () => {
    if (document.visibilityState === "hidden") {
      for (const inst of [...instances]) {
        if (inst._playing) {
          pausedByVisibility.add(inst);
          inst.pause();
        }
      }
    } else {
      for (const inst of pausedByVisibility) {
        if (inst.isConnected && inst._state === "ready" && inst._visible) inst.play();
      }
      pausedByVisibility.clear();
      if (instances.size > 0) ensureLoop();
      lastCommittedT = 0;
      pressureSteps = 0;
      pressureMissed = 0;
    }
  });
}

// Serialize first-frame arrivals and wait for scroll to settle: synchronous
// WASM builds can block scrolling. The defer cap prevents starvation.
const SCROLL_SETTLE_MS = 140;
const LOAD_MAX_DEFER_MS = 900;
const LOAD_RETRY_MS = 50;
// Release the serial queue even if a load never settles.
const LOAD_STALL_MS = 8000;
const loadQueue = [];
let arriving = null;
let loadTimer = 0;
let lastScrollAt = -Infinity;

addEventListener(
  "scroll",
  () => {
    // Element scroll events reach window in capture but do not bubble.
    lastScrollAt = performance.now();
  },
  { capture: true, passive: true },
);

function pumpLoads() {
  clearTimeout(loadTimer);
  loadTimer = 0;
  if (arriving || !loadQueue.length) return;
  const inst = loadQueue[0];
  if (!inst._visible) {
    // The visibility observer requeues figures the reader scrolls back to.
    loadQueue.shift();
    pumpLoads();
    return;
  }
  const now = performance.now();
  const scrolling = now - lastScrollAt < SCROLL_SETTLE_MS;
  const overdue = now - inst._loadWantedAt > LOAD_MAX_DEFER_MS;
  if (scrolling && !overdue) {
    loadTimer = setTimeout(pumpLoads, LOAD_RETRY_MS);
    return;
  }
  loadQueue.shift();
  arriving = inst;
  let stall = 0;
  const release = () => {
    clearTimeout(stall);
    if (arriving !== inst) return; // a stall already handed the queue on
    arriving = null;
    pumpLoads();
  };
  stall = setTimeout(release, LOAD_STALL_MS);
  Promise.resolve(inst._startLoad()).then(release, release);
}

function enqueueLoad(inst) {
  if (loadQueue.includes(inst)) return;
  inst._loadWantedAt = performance.now();
  loadQueue.push(inst);
  pumpLoads();
}

function dequeueLoad(inst) {
  const i = loadQueue.indexOf(inst);
  if (i >= 0) loadQueue.splice(i, 1);
}

function forgetInstance(inst) {
  instances.delete(inst);
  parkedInstances.delete(inst);
  pausedByVisibility.delete(inst);
  dequeueLoad(inst);
  if (arriving === inst) { arriving = null; pumpLoads(); }
}

// ── the element ─────────────────────────────────────────────────────

const ASPECTS = {
  "16:9": 16 / 9,
  "4:3": 4 / 3,
  "1:1": 1,
  "9:16": 9 / 16,
};

const AMX_EVENTS = Object.freeze({
  READY: "amxready",
  ERROR: "amxerror",
  LOAD_STAGE: "amxloadstage",
  BACKEND_LOST: "amxbackendlost",
  BACKEND_RECOVERED: "amxbackendrecovered",
  WEBGL2_DEVICE_LOST: "amxwebgl2devicelost",
  CUE_CHANGE: "amxcuechange",
  FRAME_DIAGNOSTICS: "amxframediagnostics",
});

export {
  AMX_EVENTS, FRAME_RATE, DEBUG_BY_URL, REDUCED_MOTION,
  SAVE_DATA, FADE_EACH, ICONS, instances, rafRunning,
  lastT, QUALITY_STEPS, tick, ensureLoop, SCROLL_SETTLE_MS, LOAD_MAX_DEFER_MS, LOAD_RETRY_MS,
  LOAD_STALL_MS, loadQueue, arriving, loadTimer, lastScrollAt, pumpLoads, enqueueLoad,
  dequeueLoad, forgetInstance, ASPECTS, refreshInterval, CADENCE_STEPS, cadenceStep, pagePressure, stats,
  parkedInstances, maxPlaying, parkInstance, unparkInstance, arbitrateConcurrency,
};
