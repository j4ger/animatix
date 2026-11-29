// ?amxdebug reports page pressure outside each embed's shadow/layout bounds,
// even without controls. One cached textContent update at 5 Hz avoids
// perturbing the cadence it measures.

import * as core from "./core.js";

const { DEBUG_BY_URL, FRAME_RATE, stats } = core;

const PANEL_ID = "amx-debug-hud";
const UPDATE_MS = 200;

const STYLE = `
#${PANEL_ID} {
  position: fixed; top: 8px; right: 8px; z-index: 2147483647;
  pointer-events: none; max-width: min(56ch, calc(100vw - 16px));
  margin: 0; padding: 8px 10px; border-radius: 6px;
  background: rgba(5, 8, 12, .82); color: #dfe6ee;
  border: 1px solid rgba(138, 180, 248, .35);
  font: 11px/1.45 ui-monospace, SFMono-Regular, Menlo, Consolas, monospace;
  font-variant-numeric: tabular-nums; white-space: pre; overflow: hidden;
  box-shadow: 0 6px 24px rgba(0, 0, 0, .35);
}
`;

/// Older SDKs may not expose drawn/deduped stats; the HUD must still work.
const dedupPct = (player) => {
  try {
    const s = player?.debug_dedup_stats?.();
    const drawn = s?.drawn ?? 0;
    const deduped = s?.deduped ?? 0;
    const total = drawn + deduped;
    return total > 0 ? Math.round((deduped / total) * 100) : null;
  } catch {
    return null;
  }
};

/// Compare active raster (rs) to display match (disp); q/px identify the
/// limiting budget and ▼ flags upscaling.
function playerLine(inst, i) {
  const rs = inst._renderScale ?? 1;
  const disp = inst._displayScale ?? 1;
  const q = inst._qualityScale ?? 1;
  const px = inst._pixelScale ?? 1;
  const mark = rs < disp - 0.005 ? "▼" : rs > disp + 0.005 ? "▲" : " ";
  const state = (inst._state ?? "?").padEnd(5);
  const vis = inst._visible ? "vis" : " - ";
  // `park` is the page-level concurrency cap holding this figure off the clock
  // (`window.__amxMaxPlaying`), distinct from a reader's `pause`.
  const play = inst._parkedFromPage ? "park " : inst._playing ? "play " : "pause";
  const w = inst._player?.raster_width?.() ?? 0;
  const h = inst._player?.raster_height?.() ?? 0;
  const cost = (inst.costMs ?? 0) > 0 ? `${inst.costMs.toFixed(2)}ms` : "   —  ";
  const dedup = dedupPct(inst._player);
  return `#${i} ${state} ${vis} ${play} ${mark}rs ${rs.toFixed(2)} ` +
    `(disp ${disp.toFixed(2)} ×q ${q.toFixed(2)} ×px ${px.toFixed(2)}) ` +
    `${w}×${h} ${String(inst.targetFps ?? FRAME_RATE).padStart(2)}fps ${cost} ` +
    `p ${(inst.pressure ?? 0).toFixed(2)} ${inst._why || "ok"}` +
    (dedup === null ? "" : ` dedup ${dedup}%`);
}

function pageLines(fps, drawsPerSecond) {
  // Query the DOM: when the SDK loads under two URLs this module's instance
  // set may not own playback, but the elements still expose their state.
  const list = [...document.querySelectorAll("amx-player")].filter((i) => i.isConnected);
  const visible = list.filter((i) => i._visible).length;
  const playing = list.filter((i) => i._playing).length;
  const raster = list.reduce((sum, i) => sum + (i.rasterPixels ?? 0), 0);
  const budget = window.__amxPageRasterPixels ?? 4_000_000;
  const dpr = window.devicePixelRatio || 1;
  const canvas = list.find((i) => i._player)?._canvas;
  const canvasText = canvas ? `${canvas.width}×${canvas.height}` : "—";
  return [
    `animatix ?amxdebug   dpr ${dpr.toFixed(2)}   canvas ${canvasText}`,
    `page  fps ${fps.toFixed(1)} / grid ${FRAME_RATE}   ` +
      `players ${list.length} (vis ${visible}, play ${playing})   ` +
      `draws/s ${drawsPerSecond.toFixed(0)}   ` +
      `raster ${(raster / 1e6).toFixed(2)}/${(budget / 1e6).toFixed(1)} MPx`,
  ];
}

/// Mount once even if the page loads the bundle through multiple URLs.
export function installDebugHud() {
  if (!DEBUG_BY_URL) return null;
  const existing = document.getElementById(PANEL_ID);
  if (existing) return existing;
  // Same duplicate-module hazard as `stats`: one panel, one timer per page.
  if (globalThis.__amxHudInstalled) return document.getElementById(PANEL_ID);
  globalThis.__amxHudInstalled = true;

  const mount = () => {
    if (document.getElementById(PANEL_ID)) return;
    const style = document.createElement("style");
    style.textContent = STYLE;
    const panel = document.createElement("pre");
    panel.id = PANEL_ID;
    panel.setAttribute("aria-hidden", "true"); // decoration, not content
    document.head.appendChild(style);
    document.body.appendChild(panel);
  };
  if (document.body) mount();
  else document.addEventListener("DOMContentLoaded", mount, { once: true });

  let lastAt = performance.now();
  let lastSteps = stats.steps;
  let lastRenders = stats.renders;
  setInterval(() => {
    const panel = document.getElementById(PANEL_ID);
    if (!panel) return;
    const now = performance.now();
    const dt = Math.max(1, now - lastAt);
    const fps = ((stats.steps - lastSteps) * 1000) / dt;
    const draws = ((stats.renders - lastRenders) * 1000) / dt;
    lastAt = now;
    lastSteps = stats.steps;
    lastRenders = stats.renders;
    const list = [...document.querySelectorAll("amx-player")].filter((i) => i.isConnected);
    const lines = pageLines(fps, draws);
    for (const [i, inst] of list.entries()) lines.push(playerLine(inst, i));
    panel.textContent = lines.join("\n");
  }, UPDATE_MS);

  return document.getElementById(PANEL_ID);
}
