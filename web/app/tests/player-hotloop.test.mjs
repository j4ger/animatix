import { registerHooks } from "node:module";
import test from "node:test";
import assert from "node:assert/strict";

registerHooks({
  load(url, context, nextLoad) {
    if (!url.endsWith(".ftl")) return nextLoad(url, context);
    return {
      format: "module",
      shortCircuit: true,
      source: "export default {};",
    };
  },
});

async function loadPlayerModules() {
  const saved = new Map();
  const values = {
    HTMLElement: class extends EventTarget {},
    location: { search: "" },
    window: { matchMedia: () => ({ matches: false }), innerHeight: 0, devicePixelRatio: 1 },
    navigator: {},
    document: { visibilityState: "visible", addEventListener() {} },
    addEventListener() {},
    requestAnimationFrame: () => 0,
  };
  for (const [key, value] of Object.entries(values)) {
    saved.set(key, Object.getOwnPropertyDescriptor(globalThis, key));
    Object.defineProperty(globalThis, key, { value, writable: true, configurable: true });
  }
  try {
    const [core, playback, load, timeline] = await Promise.all([
      import("../../embed/src/player/core.js"),
      import("../../embed/src/player/playback.js"),
      import("../../embed/src/player/load.js"),
      import("../../embed/src/player/timeline.js"),
    ]);
    return {
      core,
      Playback: playback.AmxPlayerPlayback,
      Load: load.AmxPlayerLoad,
      timelineStyles: timeline.timelineStyles,
    };
  } finally {
    for (const key of Object.keys(values)) {
      const descriptor = saved.get(key);
      if (descriptor) Object.defineProperty(globalThis, key, descriptor);
      else delete globalThis[key];
    }
  }
}

function makeBudgetPlayer(Playback, { displayScale = 1.5, sceneW = 1280, sceneH = 720 } = {}) {
  const applied = [];
  const player = Object.create(Playback.prototype);
  Object.assign(player, {
    _state: "ready",
    _visible: true,
    _playing: true,
    _displayScale: displayScale,
    _qualityScale: 1,
    _pixelScale: 1,
    _spatialQualityStep: 0,
    _desiredFps: 60,
    _targetFps: 60,
    _costMs: 12,
    _scaleTrial: null,
    _scaleIneffectiveUntil: 0,
    _supersampleTrialPending: false,
    _scaleCleanWindows: 0,
    _player: {
      scene_width: () => sceneW,
      scene_height: () => sceneH,
    },
    _applyRenderScale() {
      applied.push(this._qualityScale);
    },
  });
  return { player, applied };
}

test("supersampling-first defense trims above-1x raster before cadence reduction and holds hysteresis", async () => {
  const { Playback } = await loadPlayerModules();
  const prevWin = Object.getOwnPropertyDescriptor(globalThis, "window");
  Object.defineProperty(globalThis, "window", { value: { devicePixelRatio: 1 }, configurable: true });
  try {
    const { player, applied } = makeBudgetPlayer(Playback, { displayScale: 1.5 });
    // First-line response trims supersampling down to 0.7 (1.5 * 0.7 = 1.05 >= 1.0)
    assert.equal(player._adaptSupersample(0.6), true);
    assert.equal(player._qualityScale, 0.7);
    assert.deepEqual(applied, [0.7]);

    // Same-window _adaptBudget must not evaluate the trial just created by _adaptSupersample
    player._adaptBudget(60, 810, 0, 1, 0.6, 1);
    assert.equal(player._qualityScale, 0.7);
    assert.ok(player._scaleTrial, "trial should remain active until the next window");
    assert.equal(player._why, "budget:raster");

    // Next window: pressure relieved -> trial succeeds, hysteresis holds scale for <3 clean windows
    assert.equal(player._adaptSupersample(0.0), false);
    assert.equal(player._scaleTrial, null);
    player._adaptBudget(60, 810, 0, 1, 0.0, 1);
    assert.equal(player._qualityScale, 0.7);

    // 2nd clean window: still holds at 0.7
    player._adaptBudget(60, 810, 0, 1, 0.0, 1);
    assert.equal(player._qualityScale, 0.7);

    // 3rd clean window: steps up one rung (0.7 -> 0.85)
    player._adaptBudget(60, 810, 0, 1, 0.0, 1);
    assert.equal(player._qualityScale, 0.85);
  } finally {
    if (prevWin) Object.defineProperty(globalThis, "window", prevWin);
    else delete globalThis.window;
  }
});

test("failed supersample trial reverts, blocks retries, and falls back to cadence reduction", async () => {
  const { Playback } = await loadPlayerModules();
  const prevWin = Object.getOwnPropertyDescriptor(globalThis, "window");
  Object.defineProperty(globalThis, "window", { value: { devicePixelRatio: 2 }, configurable: true });
  try {
    const { player } = makeBudgetPlayer(Playback, { displayScale: 1.5 });
    // HiDPI floor keeps dpr >= 2 supersampling trim at 0.7 rather than dropping to 0.55.
    assert.equal(player._adaptSupersample(0.6), true);
    assert.equal(player._qualityScale, 0.7);
    player._adaptBudget(60, 810, 0, 1, 0.6, 1);

    // Next window: pressure did not drop by >=10% -> trial fails, reverts to 1.0, returns false
    assert.equal(player._adaptSupersample(0.58), false);
    assert.equal(player._qualityScale, 1);
    assert.equal(player._scaleTrial, null);
    assert.ok(player._scaleIneffectiveUntil > performance.now());

    // Subsequent pressure while blocked does not retry supersample reduction
    assert.equal(player._adaptSupersample(0.6), false);

    // Non-supersampled 1x embed skips supersample reduction immediately
    Object.defineProperty(globalThis, "window", { value: { devicePixelRatio: 1 }, configurable: true });
    const native1x = makeBudgetPlayer(Playback, { displayScale: 1.0 }).player;
    assert.equal(native1x._adaptSupersample(0.6), false);
    assert.equal(native1x._qualityScale, 1);
  } finally {
    if (prevWin) Object.defineProperty(globalThis, "window", prevWin);
    else delete globalThis.window;
  }
});

test("syncControls uses compositor transform for cursorTrack and throttles aria-valuenow to 100ms during playback", async () => {
  const { Load, timelineStyles } = await loadPlayerModules();
  assert.match(timelineStyles, /\.amx-cursor-track\s*\{/);
  assert.match(timelineStyles, /\.amx-cursor-track\s*>\s*\.amx-cursor\s*\{\s*left:\s*0;/);

  const ariaWrites = [];
  const cursorLeftWrites = [];
  const cursorTrack = { style: { transform: "" } };
  const cursor = {
    style: {
      set left(v) { cursorLeftWrites.push(v); },
    },
  };
  const fill = { style: { transform: "" } };
  const track = {
    setAttribute(name, value) {
      if (name === "aria-valuenow") ariaWrites.push(value);
    },
  };
  const playToggle = { innerHTML: "", setAttribute() {} };
  const chip = { textContent: "", classList: { toggle() {} } };

  const player = Object.create(Load.prototype);
  Object.assign(player, {
    _time: 1.0,
    _duration: 10.0,
    _playing: true,
    _scrubbing: false,
    _debugFrame: false,
    _looping: () => false,
    _controls: {
      track,
      fill,
      cursor,
      cursorTrack,
      playToggle,
      chip,
      labels: { play: "Play", pause: "Pause", replay: "Replay" },
    },
  });

  // First sync initializes readout and aria-valuenow
  player._syncControls();
  assert.equal(cursorTrack.style.transform, "translateX(10%)");
  assert.deepEqual(cursorLeftWrites, []);
  assert.deepEqual(ariaWrites, ["1"]);

  // Next 60 Hz tick within 100ms updates compositor transforms only, skipping aria-valuenow
  player._time = 1.016;
  player._syncControls();
  assert.equal(cursorTrack.style.transform, "translateX(10.16%)");
  assert.deepEqual(cursorLeftWrites, []);
  assert.deepEqual(ariaWrites, ["1"]);

  // Immediate seek updates aria-valuenow right away even while playing
  player._time = 4.0;
  player._syncControls({ immediate: true });
  assert.deepEqual(ariaWrites, ["1", "4"]);

  // Pausing updates aria-valuenow immediately
  player._playing = false;
  player._time = 4.5;
  player._syncControls();
  assert.deepEqual(ariaWrites, ["1", "4", "4.5"]);
});

test("advance avoids WASM presentation_crossed_pause on non-crossing ticks and matches exact boundary semantics", async () => {
  const { Playback } = await loadPlayerModules();
  const wasmCalls = [];
  const player = Object.create(Playback.prototype);
  Object.assign(player, {
    _state: "ready",
    _time: 0,
    _restTime: 0,
    _playing: true,
    _visible: true,
    _scrubbing: false,
    _backendSuspended: false,
    _cycle: 10,
    _duration: 10,
    _pausePoints: [0, 2, 5],
    _player: {
      presentation_crossed_pause(oldTime, nextTime) {
        wasmCalls.push([oldTime, nextTime]);
        return this._pauseReturn ?? 2;
      },
    },
    _isPresentation: () => true,
    _looping: () => false,
    pause() { this._playing = false; },
    _renderScene() {},
    _triggerStepHud() {},
  });

  // Boundary check: _crossedPausePoint matches Rust (old, next] semantics
  assert.equal(player._crossedPausePoint(0, 1.999), undefined);
  assert.equal(player._crossedPausePoint(0, 2.0), 2);
  assert.equal(player._crossedPausePoint(0, 5.0), 2);
  assert.equal(player._crossedPausePoint(2, 2), undefined);
  assert.equal(player._crossedPausePoint(2, 1), undefined);
  assert.equal(player._crossedPausePoint(5, 8), undefined);

  // Normal 60 Hz ticks between pauses make zero WASM calls
  assert.equal(player.advance(0.5), true);
  assert.equal(player.advance(0.5), true);
  assert.equal(player.advance(0.5), true);
  assert.deepEqual(wasmCalls, []);

  // Crossing tick (1.5 -> 2.1) invokes WASM and stops at the pause point
  assert.equal(player.advance(0.6), false);
  assert.equal(player._time, 2);
  assert.equal(player._playing, false);
  assert.deepEqual(wasmCalls, [[1.5, 2.1]]);

  // After the final pause point (5.0), subsequent ticks make zero WASM calls
  player._time = 5.0;
  player._playing = true;
  assert.equal(player.advance(1.0), true);
  assert.deepEqual(wasmCalls, [[1.5, 2.1]]);
});

test("core tick keeps 60 FPS cadence when supersample trimming engages, then falls back to cadence", async () => {
  const { core, Playback } = await loadPlayerModules();
  const prevWin = Object.getOwnPropertyDescriptor(globalThis, "window");
  const prevDoc = Object.getOwnPropertyDescriptor(globalThis, "document");
  const prevRaf = Object.getOwnPropertyDescriptor(globalThis, "requestAnimationFrame");
  Object.defineProperty(globalThis, "window", { value: { devicePixelRatio: 1, innerHeight: 720 }, configurable: true });
  Object.defineProperty(globalThis, "document", { value: { visibilityState: "visible" }, configurable: true });
  Object.defineProperty(globalThis, "requestAnimationFrame", { value: () => 0, configurable: true });
  try {
    const { player } = makeBudgetPlayer(Playback, { displayScale: 1.5 });
    player.advance = () => true;
    player._wantRender = false;
    player._dueRender = () => false;
    player._reseedClock = () => {};
    core.instances.add(player);

    // Seed tick(t) and drive >500ms of missed-vsync 30ms frames (pressure = 1.0)
    let t = 1000;
    core.tick(t);
    for (let i = 0; i < 18; i += 1) {
      t += 30;
      core.tick(t);
    }
    // First 500ms window trimmed supersampling (1.0 -> 0.7) while keeping 60 FPS cadence!
    assert.equal(player._qualityScale, 0.7);
    assert.equal(core.CADENCE_STEPS[core.cadenceStep], 60);

    // Second 500ms window of continued high pressure: trial fails, reverts to 1.0, falls back to 50 FPS
    for (let i = 0; i < 18; i += 1) {
      t += 30;
      core.tick(t);
    }
    assert.equal(player._qualityScale, 1);
    assert.equal(core.CADENCE_STEPS[core.cadenceStep], 50);

    core.instances.delete(player);
  } finally {
    if (prevWin) Object.defineProperty(globalThis, "window", prevWin);
    else delete globalThis.window;
    if (prevDoc) Object.defineProperty(globalThis, "document", prevDoc);
    else delete globalThis.document;
    if (prevRaf) Object.defineProperty(globalThis, "requestAnimationFrame", prevRaf);
    else delete globalThis.requestAnimationFrame;
  }
});
