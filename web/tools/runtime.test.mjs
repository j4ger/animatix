import { registerHooks } from "node:module";
import { fileURLToPath, pathToFileURL } from "node:url";
import { compileLabels } from "./fluent-labels.mjs";

import test from "node:test";
import assert from "node:assert/strict";
import { mkdtempSync, writeFileSync, readFileSync, rmSync } from "node:fs";
import { join } from "node:path";
import { tmpdir } from "node:os";
import { gzipSync } from "node:zlib";
import { bundleEngine } from "./bundle-engine.mjs";

import { configureRuntime, createRuntimePlayer, decodedWasmResponse, fetchOverlayFont, fetchPreparedAssets, fetchMissingModules, runtimeBackend, runtimeBackendGeneration, warmupRuntime } from "../embed/src/player/runtime.js";
import { buildDiagnosticError, cancellationError, dispatchPlayerError, mergeSourceDiagnostics, playerError, playerErrorDetail } from "../embed/src/player/errors.js";
import { loadVideo } from "../embed/src/player/video.js";
import { selectFontFaces } from "../embed/src/player/font-selection.js";

// The embed build compiles static Fluent resources before bundling. Use the
// same compiler when this suite imports unbundled player modules.
registerHooks({
  load(url, context, nextLoad) {
    if (!url.endsWith(".ftl")) return nextLoad(url, context);
    const labels = compileLabels(fileURLToPath(url));
    return {
      format: "module",
      shortCircuit: true,
      source: "export default " + JSON.stringify(labels),
    };
  },
});

test("plain build errors include imported source locations without changing structured messages", () => {
  const root = {severity: "error", line: 2, column: 16, message: "unterminated string"};
  const imported = {...root, file: "bad.amx", localized: [{locale: "zh-Hans", message: "字符串缺少结束引号"}]};
  const diagnostics = [{severity: "warning", message: "preceding warning"}, imported];
  const error = buildDiagnosticError(diagnostics);
  assert.equal(error.kind, "build");
  assert.equal(error.message, "bad.amx:2:16: unterminated string");
  const detail = playerErrorDetail("root.amx", error);
  assert.equal(detail.message, error.message);
  assert.deepEqual(detail.diagnostics, diagnostics);
  assert.equal(detail.diagnostics[1].message, "unterminated string");
  assert.equal(buildDiagnosticError([root]).message, root.message);
  assert.equal(buildDiagnosticError([{...imported, line: null}]).message, "bad.amx: unterminated string");
  assert.equal(buildDiagnosticError(undefined, "source analysis failed").message, "source analysis failed");
});

test("draft diagnostics add recovery issues without obscuring compiler locations", () => {
  const primary = {phase: "parse", line: 5, column: 2, message: "invalid syntax", localized: [{locale: "zh-Hans", message: "语法无效"}]};
  const duplicate = {...primary, localized: undefined};
  const downstream = {phase: "build", code: "unknown-callable", line: 8, column: 1, message: "Unknown callable"};
  const separate = {...duplicate, column: 8};
  assert.deepEqual(mergeSourceDiagnostics([primary], [duplicate, downstream, separate]), [primary, downstream, separate]);
});

test("collisions preserve scene and previous declaration when multiple instances share a source range", () => {
  const base = {phase: "build", code: "duplicate-label", file: "parts.amx", line: 9, column: 3, subject: "galaxy.disk"};
  const first = {...base, scene: "First", previous_declaration: {file: "left.amx", line: 2, column: 1}};
  const second = {...first, scene: "Second"};
  const otherParent = {...first, previous_declaration: {file: "right.amx", line: 2, column: 1}};
  assert.deepEqual(mergeSourceDiagnostics([first, second, otherParent, {...first}], [base]),
    [first, second, otherParent]);
});

test("standalone player labels and graphics failure explanation use the embed language", async () => {
  const { playerLabels } = await import("../embed/src/player/labels.js");
  const zh = playerLabels("zh-Hans");
  assert.equal(zh.playback, "播放控制");
  assert.equal(zh.timeline, "时间轴");
  assert.equal(zh.play, "播放");
  assert.equal(zh.retry, "重试");
  assert.equal(zh.graphicsUnavailable, "此浏览器无法启动 WebGPU 或 WebGL2。");
  assert.equal(playerLabels("fr").graphicsUnavailable, "This browser could not start WebGPU or WebGL2.");
});

async function loadPlaybackClass() {
  const saved = new Map();
  const values = {
    HTMLElement: class extends EventTarget {},
    location: { search: "" },
    window: { matchMedia: () => ({ matches: false }), innerHeight: 0 },
    navigator: {},
    document: { visibilityState: "visible", addEventListener() {} },
    addEventListener() {},
  };
  for (const [key, value] of Object.entries(values)) {
    saved.set(key, Object.getOwnPropertyDescriptor(globalThis, key));
    Object.defineProperty(globalThis, key, { value, writable: true, configurable: true });
  }
  try {
    return (await import("../embed/src/player/playback.js")).AmxPlayerPlayback;
  } finally {
    for (const key of Object.keys(values)) {
      const descriptor = saved.get(key);
      if (descriptor) Object.defineProperty(globalThis, key, descriptor);
      else delete globalThis[key];
    }
  }
}

test("the editor surfaces analyzer recovery diagnostics even when preparation fails", async () => {
  const Playback = await loadPlaybackClass();
  const player = Object.create(Playback.prototype);
  player.hasAttribute = (name) => name === "data-editor-diagnostics";
  player._loadedBundle = {
    sourceUrl: "https://example.test/project/main.amx",
    modules: new Map([["parts/lib.amx", "known module source"]]),
  };
  const parse = {severity: "error", phase: "parse", line: 5, column: 1, message: "parse failed"};
  const downstream = {severity: "error", phase: "build", line: 8, code: "unknown-callable", message: "unknown callable"};
  let freed = false;
  const runtime = {module: {
    prepare_source(_source, modules) {
      assert.deepEqual(modules, {}, "stale modules must not enter strict preparation");
      return {analysis: () => ({ok: false, diagnostics: [parse]}), free() { freed = true; }};
    },
    editor_diagnostics(source, modules) {
      assert.equal(source, "broken draft");
      assert.deepEqual(modules, {"parts/lib.amx": "known module source"});
      return [downstream];
    },
  }};
  const oldDocument = Object.getOwnPropertyDescriptor(globalThis, "document");
  try {
    Object.defineProperty(globalThis, "document", {value: {baseURI: "https://example.test/project/"}, configurable: true});
    await assert.rejects(player._prepareDocument(runtime, "broken draft", "main.amx", {}, null), (error) => {
      assert.deepEqual(error.diagnostics, [parse, downstream]);
      assert.equal(error.message, "parse failed");
      return true;
    });
  } finally {
    if (oldDocument) Object.defineProperty(globalThis, "document", oldDocument);
    else delete globalThis.document;
  }
  assert.equal(freed, true);
});

test("presentation UI uses the engine command and clock-crossing decisions", async () => {
  const Playback = await loadPlaybackClass();
  const player = Object.create(Playback.prototype);
  const calls = [];
  Object.assign(player, {
    _state: "ready", _time: 1, _playing: true, _visible: true, _cycle: 5, _duration: 5,
    _pausePoints: [2, 4], // The shell's HUD list does not drive transport decisions.
    _player: {
      presentation_step(time, playing, backward) {
        calls.push(["step", time, playing, backward]);
        return backward ? ["start", 0] : ["pause", 3];
      },
      presentation_crossed_pause(old, next) {
        calls.push(["cross", old, next]);
        return 3;
      },
    },
    seek(time) { calls.push(["seek", time]); this._time = time; },
    pause() { calls.push(["pause"]); this._playing = false; },
    _isPresentation: () => true,
    _looping: () => false,
    _triggerStepHud() { calls.push(["hud"]); },
    _triggerSkipHud() {},
    _renderScene() {},
  });
  player.stepNext();
  assert.deepEqual(calls.splice(0), [["step", 1, true, false], ["seek", 3], ["pause"], ["hud"]]);
  player.stepPrev();
  assert.deepEqual(calls.splice(0), [["step", 3, false, true], ["seek", 0], ["pause"]]);
  player._playing = true;
  assert.equal(player.advance(4), false);
  assert.equal(player._time, 3);
  assert.deepEqual(calls, [["cross", 0, 4], ["pause"], ["hud"]]);
});

test("spatial quality spends missed-frame budget without resizing the canvas", async () => {
  const Playback = await loadPlaybackClass();
  const player = Object.create(Playback.prototype);
  const quality = [];
  let hasSpace = false;
  Object.assign(player, {
    _player: {
      uses_spatial_raster: () => hasSpace,
      set_spatial_quality: (value) => quality.push(value),
      set_render_scale: () => assert.fail("changed the full canvas raster"),
    },
    _spatialQualityStep: 0,
    _costMs: 40,
    _lastRenderKey: "held",
  });
  assert.equal(player._adaptSpatialQuality(0.5, 0), false);
  assert.deepEqual(quality, []);
  hasSpace = true;
  assert.equal(player._adaptSpatialQuality(0.5, 0), true);
  assert.equal(player._lastRenderKey, null);
  assert.deepEqual(quality, [0.85]);
  player._costMs = 7;
  player._adaptSpatialQuality(0, 2);
  assert.deepEqual(quality, [0.85]);
  player._adaptSpatialQuality(0, 3);
  assert.deepEqual(quality, [0.85, 1]);
});

function runtimeInputPlayer(Playback, { playing = false } = {}) {
  const inputs = {};
  const calls = [];
  const draws = [];
  const wasm = {
    set_inputs(value) {
      if (!value || typeof value !== "object" || Array.isArray(value)) {
        throw new TypeError("set_inputs expects an object");
      }
      for (const [name, number] of Object.entries(value)) {
        if (!Number.isFinite(number)) throw new Error(`runtime input '${name}' must be finite`);
        if (!["phase", "gain"].includes(name)) throw new Error(`runtime input '${name}' is not whitelisted`);
      }
      for (const key of Object.keys(inputs)) delete inputs[key];
      Object.assign(inputs, value);
      calls.push({ method: "set", value: { ...value } });
    },
    clear_inputs() {
      for (const key of Object.keys(inputs)) delete inputs[key];
      calls.push({ method: "clear" });
    },
    render_frame(time) { draws.push(time); return true; },
  };
  const player = Object.create(Playback.prototype);
  Object.assign(player, {
    _destroyed: false,
    _state: "ready",
    _player: wasm,
    _canvas: { style: {} },
    _time: 0.75,
    _duration: 3,
    _restTime: 0.75,
    _playing: playing,
    _loop: false,
    _renderScale: 1,
    _renderRevision: 0,
    _lastRenderKey: null,
    _lastRenderWall: undefined,
    _lastAlpha: 1,
    hasAttribute: () => false,
  });
  return { player, inputs, calls, draws };
}

const acceptsTestFontBytes = (bytes) => {
  if (!(bytes instanceof Uint8Array) || bytes.byteLength === 0) throw new Error("font data contains no supported faces");
};
const testFontRuntime = { module: { validate_overlay_font: acceptsTestFontBytes } };

test("font selection keeps primary faces, adds only needed glyph fallbacks, and resolves axes", () => {
  const mono = { family: "Mono", weight: 400, style: "normal" };
  const monoVariable = { ...mono, axes: [{ tag: "wght", min: 300, max: 900 }] };
  const faces = [
    { id: "open-regular", family: "Open Sans", weight: 400, style: "normal", coverage: [[32, 126]] },
    { id: "open-bold", family: "Open Sans", weight: 700, style: "normal", coverage: [[32, 126]] },
    { id: "open-variable", family: "Open Sans", weight: 400, style: "normal", axes: [{ tag: "wght", min: 300, max: 900 }], coverage: [[32, 126]] },
    { id: "open-italic", family: "Open Sans", weight: 400, style: "italic", coverage: [[32, 126]] },
    { id: "noto-cjk", family: "Noto Sans SC", weight: 400, style: "normal", coverage: [[0x4e00, 0x9fff]] },
    { id: "serif-450", family: "Serif", weight: 450, style: "normal", coverage: [[32, 126]] },
    { id: "fira-math", family: "Fira Math", weight: 400, style: "normal", coverage: [[0x20, 0x22ff]] },
    { ...mono, id: "mono-static-first" },
    { ...mono, id: "mono-static-second" },
    { ...monoVariable, id: "mono-variable-first" },
    { ...monoVariable, id: "mono-variable-second" },
  ];
  const runtime = { manifest: { fonts: { faces, fallbacks: ["noto-cjk"] } } };
  const ids = (requirements) => selectFontFaces(runtime, requirements).map(({ id }) => id);

  assert.deepEqual(ids({ families: ["Open Sans"], weights: [400], styles: ["normal"], text: "你好" }), ["open-regular", "noto-cjk"]);
  assert.deepEqual(ids({ families: ["Open Sans"], weights: [400], styles: ["normal"], text: "Hello" }), ["open-regular"]);
  assert.deepEqual(ids({ families: ["Open Sans"], weights: [537], styles: ["normal"], text: "Hello" }), ["open-variable"]);
  assert.deepEqual(ids({ families: ["Open Sans"], weights: [400], styles: ["italic"], text: "Hello" }), ["open-italic"]);
  assert.deepEqual(ids({ families: ["Serif"], weights: [400], styles: ["normal"], text: "Hello" }), ["serif-450"]);
  assert.deepEqual(ids({ families: ["Serif"], weights: [400], styles: ["italic"], text: "Hello" }), ["serif-450"]);
  assert.deepEqual(ids({}), []);
  assert.deepEqual(ids({ families: ["Open Sans"], dynamic: true }), ["open-variable", "open-italic", "noto-cjk"]);
  assert.deepEqual(ids({ families: ["Open Sans", "Fira Math"], weights: [400], styles: ["normal"], text: "y = A sin(k x)" }), [
    "open-regular", "fira-math",
  ]);
  assert.deepEqual(ids({ families: ["Open Sans", "Fira Math"], weights: [400], styles: ["normal"], text: "y = x 中文" }), [
    "open-regular", "noto-cjk", "fira-math",
  ]);
  assert.deepEqual(ids({ families: ["Mono"], weights: [500, 400] }), ["mono-variable-first"]);
  assert.deepEqual(ids({ families: ["Mono"], weights: [400] }), ["mono-static-first"]);
  assert.deepEqual(ids({ families: ["Open Sans"], weights: [400, 700], styles: ["normal"], text: "Hello" }), [
    "open-regular", "open-bold",
  ]);
  assert.deepEqual(ids({ families: ["Open Sans"], weights: [400, 537], styles: ["normal", "italic"], text: "Hello" }), [
    "open-variable", "open-italic",
  ]);
});

test("setInputs replaces the full snapshot and redraws at the same time without changing playback", async () => {
  const Playback = await loadPlaybackClass();
  const paused = runtimeInputPlayer(Playback);
  paused.player.setInputs({ phase: 0.5, gain: 2 });
  assert.deepEqual(paused.inputs, { phase: 0.5, gain: 2 });
  assert.deepEqual(paused.draws, [0.75]);
  assert.equal(paused.player.time, 0.75);
  assert.equal(paused.player._playing, false);

  // A partial object is a new complete snapshot, not a merge with the previous
  // input set. Clearing it re-enables the engine's per-frame driver.
  paused.player.setInputs({ phase: 0.6 });
  assert.deepEqual(paused.inputs, { phase: 0.6 });
  assert.throws(() => paused.player.clearInputs("phase"), /clears the full input snapshot/);
  assert.deepEqual(paused.inputs, { phase: 0.6 });
  paused.player.clearInputs();
  assert.deepEqual(paused.inputs, {});
  assert.deepEqual(paused.calls.map(({ method }) => method), ["set", "set", "clear"]);
  assert.deepEqual(paused.draws, [0.75, 0.75, 0.75]);
  assert.equal(paused.player.time, 0.75);

  const playing = runtimeInputPlayer(Playback, { playing: true });
  playing.player.setInputs({ gain: 3 });
  assert.deepEqual(playing.draws, [0.75]);
  assert.equal(playing.player._playing, true);
  assert.equal(playing.player._time, 0.75);
});

test("rejected runtime inputs do not invalidate or redraw the last good frame", async () => {
  const Playback = await loadPlaybackClass();
  const { player, inputs, draws } = runtimeInputPlayer(Playback);
  player.setInputs({ phase: 0.25 });
  const revision = player._renderRevision;
  const lastGoodDraws = draws.slice();

  assert.throws(() => player.setInputs({ phase: Number.NaN }), /finite/);
  assert.throws(() => player.setInputs({ typo: 1 }), /whitelisted/);
  player._player.set_inputs = () => { throw new Error("runtime inputs are unsupported for multi-scene documents"); };
  assert.throws(() => player.setInputs({ phase: 0.75 }), /unsupported for multi-scene/);

  assert.deepEqual(inputs, { phase: 0.25 });
  assert.deepEqual(draws, lastGoodDraws);
  assert.equal(player._renderRevision, revision);
});

test("active cue is driven by submitted frames, not by the requested seek", async () => {
  const Playback = await loadPlaybackClass();
  const { player } = runtimeInputPlayer(Playback);
  const events = [];
  player.dispatchEvent = event => events.push(event);
  player._syncControls = () => {};
  player._setTimelineMarkers([
    { kind: "cue", id: "memory", t: 0.5 },
    { kind: "step", t: 1.25 },
    { kind: "cue", id: "writeback", t: 1.5 },
  ]);

  player._state = "loading";
  player._renderScene();
  assert.equal(player.activeCue, null);
  await Promise.resolve();
  assert.equal(events.length, 0);
  player._state = "ready";
  player._queueCueChange();
  await Promise.resolve();
  assert.equal(events[0].type, "amxcuechange");
  assert.equal(events[0].bubbles, true);
  assert.deepEqual(events[0].detail, { cue: { id: "memory", t: 0.5 }, time: 0.75 });
  assert.equal(Object.isFrozen(player.activeCue), true);

  player._player.render_frame = () => false;
  player.seek(1.5);
  await Promise.resolve();
  assert.equal(player.time, 1.5);
  assert.equal(player.activeCue.id, "memory");
  assert.equal(events.length, 1);
  assert.equal(player._lastRenderKey, null);

  player._player.render_frame = () => true;
  player._renderScene();
  await Promise.resolve();
  assert.deepEqual(events.at(-1).detail, { cue: { id: "writeback", t: 1.5 }, time: 1.5 });

  player.seek(1.6);
  await Promise.resolve();
  assert.equal(events.length, 2);
  player.seek(1.25);
  await Promise.resolve();
  assert.deepEqual(events.at(-1).detail, { cue: { id: "memory", t: 0.5 }, time: 1.25 });
  player.seek(0.25);
  await Promise.resolve();
  assert.deepEqual(events.at(-1).detail, { cue: null, time: 0.25 });
});

test("only accepted draws update a retimed or removed cue", async (t) => {
  t.mock.method(console, "warn", () => {});
  const Playback = await loadPlaybackClass();
  const { player } = runtimeInputPlayer(Playback);
  const events = [];
  player.dispatchEvent = event => { if (event.type === "amxcuechange") events.push(event.detail); };
  player._syncControls = () => {};
  player._setTimelineMarkers([{ kind: "cue", id: "middle", t: 0.5 }]);
  player.seek(1);
  await Promise.resolve();

  player._setTimelineMarkers([{ kind: "cue", id: "middle", t: 0.75 }]);
  player._player.render_frame = () => { throw new Error("draw failed"); };
  player.seek(1);
  await Promise.resolve();
  assert.equal(player.activeCue.t, 0.5);
  assert.equal(events.length, 1);

  player._player.render_frame = () => true;
  player.seek(1);
  await Promise.resolve();
  assert.deepEqual(events.at(-1), { cue: { id: "middle", t: 0.75 }, time: 1 });

  player._setTimelineMarkers([]);
  player.seek(1);
  await Promise.resolve();
  assert.deepEqual(events.at(-1), { cue: null, time: 1 });
});

test("a rapid video scrub presents only the newest pending seek", async () => {
  const Playback = await loadPlaybackClass();
  const { player } = runtimeInputPlayer(Playback);
  player._syncControls = () => {};
  const events = [];
  player.dispatchEvent = event => events.push(event.detail);
  player._setTimelineMarkers([
    { kind: "cue", id: "first", t: 0.1 },
    { kind: "cue", id: "missed", t: 0.2 },
    { kind: "cue", id: "latest", t: 0.3 },
  ]);
  const sampled = [];
  const draws = [];
  const pixels = new Uint8ClampedArray(4);
  let finishFirst;
  player._loadedBundle = { videos: new Map([["clip.mp4", {
    sample(time) {
      sampled.push(time);
      if (sampled.length === 1) return new Promise(resolve => { finishFirst = resolve; });
      return Promise.resolve(pixels);
    },
  }]]) };
  player._player.video_frame_requests = time => [["clip.mp4", time, false]];
  player._player.render_video_frame = (time, frames) => {
    assert.equal(frames[0], pixels);
    draws.push(time);
    return true;
  };

  const first = player.seek(0.1);
  const intermediate = player.seek(0.2);
  const latest = player.seek(0.3);
  assert.equal(await intermediate, false);
  finishFirst(pixels);
  assert.equal(await first, false);
  assert.equal(await latest, true);
  assert.deepEqual(sampled, [0.1, 0.3]);
  assert.deepEqual(draws, [0.3]);
  assert.deepEqual(events, [{ cue: { id: "latest", t: 0.3 }, time: 0.3 }]);
});

test("video sampling waits past seeked when the previous frame is still presented", async () => {
  let callback;
  let drawn = 0;
  let color = 255;
  const video = Object.assign(new EventTarget(), {
    videoWidth: 1,
    videoHeight: 1,
    duration: 2,
    readyState: 4,
    seekable: { length: 1, start: () => 0, end: () => 2 },
    requestVideoFrameCallback(next) { callback = next; return 1; },
    cancelVideoFrameCallback() {},
    removeAttribute() {},
    load() {},
  });
  Object.defineProperty(video, "src", {
    set() { queueMicrotask(() => video.dispatchEvent(new Event("loadeddata"))); },
  });
  Object.defineProperty(video, "currentTime", {
    get: () => 1.5,
    set() { queueMicrotask(() => video.dispatchEvent(new Event("seeked"))); },
  });
  const canvas = {
    getContext: () => ({
      drawImage() { drawn += 1; },
      getImageData: () => ({ data: new Uint8ClampedArray([color, 0, 0, 255]) }),
    }),
  };
  const globals = {
    document: { createElement: tag => tag === "video" ? video : canvas },
    requestAnimationFrame: () => 1,
    cancelAnimationFrame: () => {},
  };
  const saved = Object.keys(globals).map(name => [name, Object.getOwnPropertyDescriptor(globalThis, name)]);
  let source;
  try {
    Object.assign(globalThis, globals);
    source = await loadVideo("https://scene.example/clip.mp4");
    const frame = source.sample(0.6, false);
    await new Promise(resolve => setImmediate(resolve));
    assert.equal(drawn, 0);
    callback(0, { presentationTime: performance.now(), mediaTime: 1.375 });
    assert.equal(drawn, 0);
    color = 0;
    callback(0, { presentationTime: performance.now(), mediaTime: 0.5 });
    assert.deepEqual(await frame, new Uint8ClampedArray([0, 0, 0, 255]));
    assert.equal(drawn, 1);
  } finally {
    source?.release();
    for (const [name, descriptor] of saved) {
      if (descriptor) Object.defineProperty(globalThis, name, descriptor);
      else delete globalThis[name];
    }
  }
});

test("runtime input methods require a ready, live player", async () => {
  const Playback = await loadPlaybackClass();
  const { player, calls, draws } = runtimeInputPlayer(Playback);
  player._state = "loading";
  assert.throws(() => player.setInputs({ phase: 0.4 }), /requires a loaded scene/);
  assert.throws(() => player.clearInputs(), /requires a loaded scene/);
  assert.deepEqual(calls, []);
  assert.deepEqual(draws, []);

  player._state = "ready";
  player._destroyed = true;
  assert.throws(() => player.setInputs({ phase: 0.4 }), /Player destroyed/);
  assert.throws(() => player.clearInputs(), /Player destroyed/);
  assert.deepEqual(calls, []);
});

test("runtime input snapshots survive a failed rebuild and are dropped by successful replacement and destroy", async () => {
  const Playback = await loadPlaybackClass();
  const { player, inputs } = runtimeInputPlayer(Playback);
  player._vars = {};
  player._committedVars = {};
  player._varsWaiters = [];
  player._runtime = {};
  player._operationGeneration = 0;
  player._operationController = null;
  player._loadedBundle = { sourceUrl: "https://scene.example/scene.amx", prepared: { free() {} } };
  player._prepareDocument = async (_runtime, text, sourceUrl, vars) => ({
    ok: text === "good",
    sourceUrl,
    vars,
    prepared: { free() {} },
  });
  player._buildPrepared = (wasm, candidate) => {
    if (!candidate.ok) return { ok: false, diagnostics: [{ severity: "error", message: "build failed" }] };
    // A successful WasmPreparedProgram.build calls install_built, which swaps
    // the target and resets the Rust-owned RuntimeInputs snapshot.
    wasm.install_built = () => {
      for (const key of Object.keys(inputs)) delete inputs[key];
    };
    wasm.install_built();
    return { ok: true, duration_s: 1, width: 640, height: 360, markers: [], pause_points: [] };
  };
  player._installDocument = (result) => {
    player._duration = result.duration_s;
    player._invalidateRestFrame();
  };

  player.setInputs({ phase: 0.5 });
  await assert.rejects(player.applySource("bad"), /build failed/);
  assert.deepEqual(inputs, { phase: 0.5 }, "failed candidate replaced the last-good runtime inputs");

  await player.applySource("good");
  assert.deepEqual(inputs, {}, "successful target replacement retained inputs from the previous document");

  player.setInputs({ phase: 0.75 });
  let freed = false;
  player._player.free = () => {
    freed = true;
    for (const key of Object.keys(inputs)) delete inputs[key];
  };
  player._canvas = { width: 640, height: 360 };
  player.shadowRoot = { replaceChildren() {} };
  player.pause = () => { player._playing = false; };
  player.destroy();
  assert.equal(freed, true);
  assert.equal(player._player, null);
  assert.equal(player._state, "destroyed");
  assert.deepEqual(inputs, {});
});

test("player errors have a stable kind and amxerror detail shape", () => {
  const target = new EventTarget();
  let received;
  target.addEventListener("amxerror", (event) => { received = event.detail; });
  const diagnostics = [{ severity: "error", code: "parse", message: "bad scene" }];
  const error = new Error("bad scene");
  error.kind = "build";
  error.diagnostics = diagnostics;
  dispatchPlayerError(target, "./scene.amx", error, "resource");
  assert.deepEqual(Object.keys(received).sort(), ["diagnostics", "error", "kind", "message", "src"]);
  assert.equal(received.src, "./scene.amx");
  assert.equal(received.kind, "build");
  assert.equal(received.message, "bad scene");
  assert.equal(received.error, error);
  assert.equal(received.diagnostics, diagnostics);
});

test("cancellation is recognizable on promise errors and never emits amxerror", () => {
  const target = new EventTarget();
  let events = 0;
  target.addEventListener("amxerror", () => { events += 1; });
  const error = cancellationError("superseded");
  assert.equal(playerError(error, "build").kind, "cancel");
  assert.equal(dispatchPlayerError(target, "./scene.amx", error), null);
  assert.equal(events, 0);
});

test("runtime resource failures carry the resource kind", async () => {
  const previousFetch = globalThis.fetch;
  globalThis.fetch = async () => new Response("missing", { status: 404 });
  try {
    await assert.rejects(
      fetchPreparedAssets({ root: "https://sdk.example/runtime/" }, [
        { id: "picture", url: "https://scene.example/picture.png", kind: "image" },
      ]),
      (error) => error.kind === "resource" && error.message.includes("HTTP 404"),
    );
  } finally {
    globalThis.fetch = previousFetch;
  }
});

test("resource body failures keep the resource kind", async () => {
  const previousFetch = globalThis.fetch;
  globalThis.fetch = async () => ({
    ok: true,
    arrayBuffer: async () => { throw new TypeError("connection reset while reading body"); },
  });
  try {
    await assert.rejects(
      fetchPreparedAssets({ root: "https://sdk.example/runtime/" }, [
        { id: "picture", url: "https://scene.example/picture.bin", kind: "image" },
      ]),
      (error) => error.kind === "resource" && error.message.includes("connection reset"),
    );
  } finally {
    globalThis.fetch = previousFetch;
  }
});

test("invalid resource URLs keep the resource kind", async () => {
  await assert.rejects(
    fetchPreparedAssets({ root: "https://sdk.example/runtime/" }, [
      { id: "picture", url: "http://[invalid", kind: "image" },
    ]),
    (error) => error.kind === "resource",
  );
});

test("gzip Wasm without DecompressionStream is a capability failure", async () => {
  const previousDecompressionStream = globalThis.DecompressionStream;
  globalThis.DecompressionStream = undefined;
  try {
    await assert.rejects(
      decodedWasmResponse(new Response(new Uint8Array([0x1f, 0x8b, 0x00]))),
      (error) => error.kind === "capability" && error.message.includes("gzip Wasm decoding"),
    );
  } finally {
    globalThis.DecompressionStream = previousDecompressionStream;
  }
});

test("prepared asset payload type follows the Rust resource kind, not its URL suffix", async () => {
  const previousFetch = globalThis.fetch;
  const requested = [];
  globalThis.fetch = async (url) => {
    requested.push(String(url));
    if (String(url).includes("as-svg.png")) {
      return new Response("<svg/>", { status: 200 });
    }
    return new Response(new Uint8Array([1, 2, 3]), { status: 200 });
  };
  try {
    const assets = await fetchPreparedAssets(
      { root: "https://sdk.example/runtime/" },
      [
        { id: "vector-resource", url: "https://scene.example/as-svg.png", kind: "svg" },
        { id: "raster-resource", url: "https://scene.example/as-image.svg?rev=3", kind: "image" },
      ],
    );
    assert.equal(assets[0].id, "vector-resource");
    assert.equal(assets[0].payload, "<svg/>");
    assert.equal(assets[1].id, "raster-resource");
    assert.deepEqual([...assets[1].payload], [1, 2, 3]);
    assert.deepEqual(requested, [
      "https://scene.example/as-svg.png",
      "https://scene.example/as-image.svg?rev=3",
    ]);
  } finally {
    globalThis.fetch = previousFetch;
  }
});

test("shared font fetches return independent readable response bodies", async () => {
  const previousFetch = globalThis.fetch;
  let count = 0;
  globalThis.fetch = async () => {
    count += 1;
    return new Response(new Uint8Array([9, 8, 7]), { status: 200 });
  };
  try {
    const url = `https://fonts.example/${crypto.randomUUID()}.ttf`;
    const [first, second] = await Promise.all([
      fetchOverlayFont(testFontRuntime, url), fetchOverlayFont(testFontRuntime, url),
    ]);
    assert.equal(count, 1);
    assert.deepEqual([...first], [9, 8, 7]);
    assert.deepEqual([...second], [9, 8, 7]);
  } finally {
    globalThis.fetch = previousFetch;
  }
});

test("HTTP 200 invalid overlay font is rejected, evicted, and retried from the same URL", async () => {
  const previousFetch = globalThis.fetch;
  const valid = new Uint8Array([9, 8, 7]);
  let requests = 0;
  const runtime = {
    module: {
      validate_overlay_font(bytes) {
        if (bytes.length !== valid.length || bytes.some((byte, index) => byte !== valid[index])) {
          throw new Error("font data contains no supported faces");
        }
      },
    },
  };
  globalThis.fetch = async () => {
    requests += 1;
    return new Response(requests === 1 ? "<html>not a font</html>" : valid, { status: 200 });
  };
  try {
    const url = `https://fonts.example/${crypto.randomUUID()}.ttf`;
    await assert.rejects(
      fetchOverlayFont(runtime, url),
      (error) => error.kind === "resource" && error.message.includes("no supported faces"),
    );
    assert.deepEqual([...await fetchOverlayFont(runtime, url)], [...valid]);
    assert.equal(requests, 2, "failed validation remained cached instead of fetching the repaired same URL");
  } finally {
    globalThis.fetch = previousFetch;
  }
});

test("cancelling one font consumer preserves a shared download, while the last cancellation aborts it", async () => {
  const previousFetch = globalThis.fetch;
  let requests = 0;
  let aborted = 0;
  const pending = [];
  globalThis.fetch = (_url, { signal }) => {
    requests += 1;
    return new Promise((resolve, reject) => {
      pending.push(() => resolve(new Response(new Uint8Array([4, 5, 6]))));
      signal.addEventListener("abort", () => { aborted += 1; reject(new DOMException("aborted", "AbortError")); }, { once: true });
    });
  };
  try {
    const url = `https://fonts.example/${crypto.randomUUID()}.ttf`;
    const first = new AbortController();
    const second = new AbortController();
    const a = fetchOverlayFont(testFontRuntime, url, first.signal);
    const b = fetchOverlayFont(testFontRuntime, url, second.signal);
    first.abort();
    await assert.rejects(a, { name: "AbortError" });
    assert.equal(aborted, 0);
    pending[0]();
    assert.deepEqual([...await b], [4, 5, 6]);
    assert.equal(requests, 1);
    const last = new AbortController();
    const c = fetchOverlayFont(testFontRuntime, `${url}?other`, last.signal);
    last.abort();
    await assert.rejects(c, { name: "AbortError" });
    assert.equal(aborted, 1);
  } finally {
    globalThis.fetch = previousFetch;
  }
});

test("runtime inventory reports pending and bounded decoded font bytes", async () => {
  const runtime = await import("../embed/src/player/runtime.js?inventory-isolated");
  const previousFetch = globalThis.fetch;
  let resolvePending;
  globalThis.fetch = async (_url, { signal }) => {
    if (String(_url).endsWith("pending.ttf")) {
      return new Promise((resolve, reject) => {
        resolvePending = () => resolve(new Response(new Uint8Array([1, 2, 3, 4])));
        signal.addEventListener("abort", () => reject(new DOMException("aborted", "AbortError")), { once: true });
      });
    }
    return new Response(new Uint8Array([7, 8, 9, 10]), { status: 200 });
  };
  try {
    const pending = runtime.fetchOverlayFont(testFontRuntime, "https://fonts.example/pending.ttf");
    assert.deepEqual(runtime.debugRuntimeStats(), {
      fontCacheEntries: 1,
      fontCacheRetainedBytes: 0,
      fontCachePending: 1,
      fontCacheConsumers: 1,
    });
    resolvePending();
    await pending;
    for (let index = 0; index < 70; index += 1) {
      await runtime.fetchOverlayFont(testFontRuntime, `https://fonts.example/unique-${index}.ttf`);
    }
    assert.deepEqual(runtime.debugRuntimeStats(), {
      fontCacheEntries: 64,
      fontCacheRetainedBytes: 256,
      fontCachePending: 0,
      fontCacheConsumers: 0,
    });
  } finally {
    globalThis.fetch = previousFetch;
  }
});

test("decodedWasmResponse streams gzipped and raw Wasm modules and rejects truncated gzip", async () => {
  const validWasm = new Uint8Array([0x00, 0x61, 0x73, 0x6d, 0x01, 0x00, 0x00, 0x00]);
  const gz = gzipSync(validWasm);
  const compiledGz = await WebAssembly.compileStreaming(await decodedWasmResponse(new Response(gz)));
  assert.ok(compiledGz instanceof WebAssembly.Module);
  const compiledRaw = await WebAssembly.compileStreaming(await decodedWasmResponse(new Response(validWasm)));
  assert.ok(compiledRaw instanceof WebAssembly.Module);
  const truncated = gz.subarray(0, gz.length - 4);
  await assert.rejects(
    WebAssembly.compileStreaming(await decodedWasmResponse(new Response(truncated))),
  );
});

test("SDK entry bundling removes external JS imports and preserves import.meta.url", async (t) => {
  const dir = mkdtempSync(join(tmpdir(), "animatix-sdk-bundle-"));
  t.after(() => rmSync(dir, { recursive: true, force: true }));
  writeFileSync(join(dir, "animatix_web.js"), `import { helper } from './helper.js';\nexport const value = helper();\nexport const wasmUrl = new URL('animatix_web_bg.wasm', import.meta.url).href;\n`);
  writeFileSync(join(dir, "helper.js"), `export const helper = () => 'ready';\n`);
  const other = mkdtempSync(join(tmpdir(), "animatix-sdk-another-stage-"));
  t.after(() => rmSync(other, { recursive: true, force: true }));
  for (const name of ["animatix_web.js", "helper.js"]) {
    writeFileSync(join(other, name), readFileSync(join(dir, name)));
  }
  await bundleEngine(dir);
  await bundleEngine(other);
  const bundle = readFileSync(join(dir, "animatix_web.js"), "utf8");
  assert.equal(readFileSync(join(other, "animatix_web.js"), "utf8"), bundle,
    "same SDK source must produce deterministic entry across staging directories");
  assert.doesNotMatch(bundle, /^\s*import\s/m);
  assert.match(bundle, /import\.meta\.url/);
  const mod = await import(pathToFileURL(join(dir, "animatix_web.js")).href);
  assert.equal(mod.value, "ready");
  assert.ok(mod.wasmUrl.endsWith("/animatix_web_bg.wasm"));
  assert.equal(readFileSync(join(dir, "helper.js"), "utf8").includes("helper"), true);
});


test("explicit modules load once relative to scene URLs without shadowing supplied sources", async t => {
  const original = globalThis.fetch;
  t.after(() => { globalThis.fetch = original; });
  const urls = [];
  globalThis.fetch = async url => { urls.push(url); return new Response("pub let value = 1"); };
  for (const prefix of ["/", "/animatix/"]) {
    const sourceUrl = `https://site.test${prefix}examples/demo.amx`;
    const modules = new Map([["../lib/custom.amx", "offline custom source"]]);
    const before = urls.length;
    await fetchMissingModules([], sourceUrl, modules);
    assert.equal(urls.length, before, "self-contained scenes make no module request");
    await fetchMissingModules(["../lib/custom.amx", "parts/first.amx", "parts/first.amx"], sourceUrl, modules);
    assert.equal(modules.get("../lib/custom.amx"), "offline custom source");
    assert.equal(urls.at(-1), `https://site.test${prefix}examples/parts/first.amx`);
    assert.equal(urls.length, before + 1);
    await fetchMissingModules(["parts/first.amx", "parts/nested.amx"], sourceUrl, modules);
    assert.equal(urls.length, before + 2, "later rounds reuse registered source modules");
  }
});

test("module failures and cancellation do not partially install sources", async t => {
  const original = globalThis.fetch;
  t.after(() => { globalThis.fetch = original; });
  const modules = new Map([["custom.amx", "offline"]]);
  globalThis.fetch = async url => new Response("source", { status: url.endsWith("bad.amx") ? 404 : 200 });
  await assert.rejects(fetchMissingModules(["ok.amx", "bad.amx"], "https://site.test/main.amx", modules), /HTTP 404/);
  assert.deepEqual([...modules], [["custom.amx", "offline"]]);
  const controller = new AbortController();
  globalThis.fetch = async (_url, {signal}) => {
    assert.equal(signal, controller.signal);
    controller.abort();
    return new Response("late result");
  };
  await assert.rejects(fetchMissingModules(["late.amx"], "https://site.test/main.amx", modules, controller.signal), { name: "AbortError" });
  assert.deepEqual([...modules], [["custom.amx", "offline"]]);
  globalThis.fetch = () => { throw new Error("cancelled request must not start"); };
  await assert.rejects(fetchMissingModules(["late.amx"], "https://site.test/main.amx", modules, controller.signal), { name: "AbortError" });
});

test("default backend fallback replaces a canvas after WebGPU setup fails", async () => {
  const state = { selectedBackend: null, backendLost: false, backendGeneration: 0, backendSelection: null };
  const originalCanvas = { id: "webgpu" };
  const replacementCanvas = { id: "webgl2" };
  const calls = [];
  const module = {
    async init_engine() { calls.push("webgpu:init"); throw new Error("adapter unavailable"); },
    async create_webgl_player(canvas) { calls.push(`webgl:create:${canvas.id}`); return { canvas }; },
  };
  const result = await createRuntimePlayer(module, originalCanvas, () => replacementCanvas, undefined, state);
  assert.equal(result.backend, "webgl2");
  assert.equal(result.player.canvas, replacementCanvas);
  assert.equal(result.generation, 1);
  assert.deepEqual(calls, ["webgpu:init", "webgl:create:webgl2"]);
});

test("explicit runtime configuration validates the supported modes", () => {
  assert.equal(runtimeBackend(), null);
  assert.equal(runtimeBackendGeneration(), 0);
  assert.throws(() => configureRuntime({ backend: "webgl" }), /backend must be 'auto', 'webgpu' or 'webgl2'/);
  assert.throws(() => configureRuntime({ wasmTransport: "brotli" }), /wasmTransport must be 'gzip-twin' or 'native'/);
  assert.throws(() => configureRuntime({}), /manifestUrl.*backend/);
  assert.doesNotThrow(() => configureRuntime({ backend: "auto" }));
  assert.doesNotThrow(() => configureRuntime({ backend: "webgpu" }));
  assert.doesNotThrow(() => configureRuntime({ wasmTransport: "native" }));
  assert.doesNotThrow(() => configureRuntime({ wasmTransport: "gzip-twin" }));
  assert.doesNotThrow(() => configureRuntime({ manifestUrl: "/sdk/runtime-manifest.json" }));
});

test("explicit backend selection never falls back to another backend", async () => {
  const state = { selectedBackend: null, backendLost: false, backendGeneration: 0, backendSelection: null };
  let replacements = 0;
  const module = { async init_engine() { throw new Error("requested WebGPU is unavailable"); } };
  await assert.rejects(createRuntimePlayer(module, {}, () => { replacements += 1; return {}; }, "webgpu", state), /requested WebGPU is unavailable/);
  assert.equal(replacements, 0);
  assert.equal(state.selectedBackend, null);
});

test("auto selection respects the SDK manifest backend inventory", async () => {
  const state = { selectedBackend: null, backendLost: false, backendGeneration: 0, backendSelection: null };
  const calls = [];
  const module = {
    async init_engine() { calls.push("webgpu:init"); throw new Error("adapter unavailable"); },
    async create_player_for_backend(_canvas, backend) { calls.push(`create:${backend}`); return {}; },
  };
  await assert.rejects(
    createRuntimePlayer(module, {}, null, "auto", state, ["webgpu"]),
    /adapter unavailable/,
  );
  assert.deepEqual(calls, ["webgpu:init"], "runtime tried a renderer absent from the package inventory");
});

test("page-shared WebGPU initialization is reused for later canvas players", async () => {
  const state = { selectedBackend: null, backendLost: false, backendGeneration: 0, backendSelection: null };
  const calls = [];
  const module = {
    async init_engine() { calls.push("init"); },
    async create_player(canvas) { calls.push(`player:${canvas.id}`); return { canvas, backend_generation: () => 7 }; },
  };
  const first = await createRuntimePlayer(module, { id: "first" }, null, "webgpu", state);
  const second = await createRuntimePlayer(module, { id: "second" }, null, "webgpu", state);
  assert.equal(first.generation, 7);
  assert.equal(second.generation, 7);
  assert.deepEqual(calls, ["init", "player:first", "player:second"]);
});

test("auto backend selection falls back to WebGL2 when WebGPU initialization stalls and frees late players", async () => {
  const state = { selectedBackend: null, backendLost: false, backendGeneration: 0, backendSelection: null };
  let freed = 0;
  let resolveLateWebgpu;
  const lateWebgpu = new Promise((resolve) => { resolveLateWebgpu = resolve; });
  const module = {
    async create_player() {
      await lateWebgpu;
      return { id: "late-webgpu", free() { freed += 1; } };
    },
    async create_webgl_player(canvas) {
      return { id: "webgl2", canvas };
    },
  };
  const originalCanvas = { id: "webgpu" };
  const replacementCanvas = { id: "webgl2" };
  const result = await createRuntimePlayer(module, originalCanvas, () => replacementCanvas, "auto", state, null, 25);
  assert.equal(result.backend, "webgl2");
  assert.equal(result.player.canvas, replacementCanvas);
  assert.equal(state.selectedBackend, "webgl2");

  resolveLateWebgpu();
  await new Promise((resolve) => setTimeout(resolve, 0));
  assert.equal(freed, 1, "late WebGPU player resolving after timeout fallback was not freed");
});

test("_setLoadStage dispatches amxloadstage with runtime stage delegation", async () => {
  const Playback = await loadPlaybackClass();
  const events = [];
  const player = Object.create(Playback.prototype);
  player._loadStage = "idle";
  player.dispatchEvent = (event) => events.push({ type: event.type, bubbles: event.bubbles, detail: event.detail });

  player._setLoadStage("runtime");
  player._setLoadStage("prepare:graph");
  player._setLoadStage("ready");

  assert.equal(events.length, 3);
  assert.equal(events[0].type, "amxloadstage");
  assert.equal(events[0].bubbles, true);
  assert.match(events[0].detail.stage, /^runtime:/);
  assert.deepEqual(events.slice(1).map((e) => e.detail.stage), ["prepare:graph", "ready"]);
});

test("loadScene updates src, vars, and time in place while reusing _player", async () => {
  const Playback = await loadPlaybackClass();
  const { player, draws } = runtimeInputPlayer(Playback);
  let freed = 0;
  let resets = 0;
  const attrs = new Map([["src", "scene-a.amx"], ["data-vars", '{"a":1}']]);
  const skeletonTitle = { textContent: "Scene A" };
  player.getAttribute = (name) => attrs.get(name) ?? null;
  player.setAttribute = (name, value) => {
    const val = String(value);
    attrs.set(name, val);
    player.attributeChangedCallback(name);
  };
  player.removeAttribute = (name) => {
    attrs.delete(name);
    player.attributeChangedCallback(name);
  };
  player.hasAttribute = (name) => attrs.has(name);
  player._resetForReload = () => { resets += 1; };
  player._applyFit = () => {};
  player._skeleton = { querySelector: () => skeletonTitle };
  player._player.free = () => { freed += 1; };
  const originalWasm = player._player;
  player._vars = { a: 1 };
  player._committedVars = { a: 1 };
  player._varsWaiters = [];
  player._runtime = {};
  player._operationGeneration = 0;
  player._operationController = null;
  player._initialized = true;
  player._loadedSource = "scene a";
  player._loadedBundle = { sourceUrl: "https://scene.example/scene-a.amx", prepared: { free() {} } };

  const preparedCalls = [];
  player._prepareDocument = async (_runtime, text, sceneSrc, vars, _signal, options) => {
    preparedCalls.push({ text, sceneSrc, vars, editorDiagnostics: options?.editorDiagnostics });
    return {
      sourceUrl: sceneSrc,
      vars,
      editorDiagnostics: [],
      prepared: { free() {} },
    };
  };
  player._buildPrepared = () => ({ ok: true, duration_s: 4, width: 800, height: 600, markers: [], pause_points: [] });
  player._installDocument = (result) => {
    player._duration = result.duration_s;
    player._invalidateRestFrame();
  };

  await player.loadScene({
    src: "https://scene.example/scene-b.amx",
    source: "scene b",
    vars: { b: 2 },
    time: 1.5,
    title: "Scene B",
    aspect: "4:3",
    editorDiagnostics: false,
  });

  assert.equal(player._player, originalWasm);
  assert.equal(freed, 0);
  assert.equal(resets, 0, "loadScene must suppress attributeChangedCallback reload");
  assert.equal(attrs.get("src"), "https://scene.example/scene-b.amx");
  assert.equal(attrs.get("title"), "Scene B");
  assert.equal(attrs.get("aspect"), "4:3");
  assert.equal(attrs.get("data-vars"), '{"b":2}');
  assert.equal(skeletonTitle.textContent, "Scene B");
  assert.deepEqual(player._committedVars, { b: 2 });
  assert.equal(player.time, 1.5);
  assert.equal(player._restTime, 1.5);
  assert.equal(player._editorDiagnosticsLoaded, false);
  assert.deepEqual(draws, [1.5]);
  assert.deepEqual(preparedCalls[0], {
    text: "scene b",
    sceneSrc: "https://scene.example/scene-b.amx",
    vars: { b: 2 },
    editorDiagnostics: false,
  });

  await player.loadScene({
    src: "https://scene.example/scene-c.amx",
    source: "scene c",
    vars: {},
    time: 99,
  });
  assert.equal(attrs.has("data-vars"), false);
  assert.deepEqual(player._vars, {});
  assert.equal(player.time, 4);
  assert.equal(freed, 0);
  assert.equal(resets, 0);
});

test("ensureEditorDiagnostics runs lazily once and merges diagnostics without re-querying", async () => {
  const Playback = await loadPlaybackClass();
  const player = Object.create(Playback.prototype);
  let calls = 0;
  const compilerDiag = { severity: "warning", phase: "build", line: 2, column: 1, message: "warn" };
  const editorDiag = { severity: "warning", phase: "analyze", line: 4, column: 3, code: "unused", message: "unused" };
  Object.assign(player, {
    _destroyed: false,
    _editorDiagnosticsLoaded: false,
    _editorDiagnosticsPromise: null,
    _loadedSource: "scene source",
    _loadedBundle: { modules: new Map([["parts/a.amx", "pub let x = 1"]]) },
    _buildDiagnostics: [compilerDiag],
    _runtime: {
      module: {
        editor_diagnostics(source, modules) {
          calls += 1;
          assert.equal(source, "scene source");
          assert.deepEqual(modules, { "parts/a.amx": "pub let x = 1" });
          return [editorDiag];
        },
      },
    },
  });

  const [first, second] = await Promise.all([
    player.ensureEditorDiagnostics(),
    player.ensureEditorDiagnostics(),
  ]);
  assert.equal(calls, 1);
  assert.equal(player._editorDiagnosticsLoaded, true);
  assert.deepEqual(first, [compilerDiag, editorDiag]);
  assert.deepEqual(second, [compilerDiag, editorDiag]);

  const third = await player.ensureEditorDiagnostics();
  assert.equal(calls, 1);
  assert.deepEqual(third, [compilerDiag, editorDiag]);
});

test("_displayGeometry uses subpixel rect and _applyRenderScale suppresses 1px ready jitter", async () => {
  const Playback = await loadPlaybackClass();
  const { player, draws } = runtimeInputPlayer(Playback);
  let scaleCalls = 0;
  Object.assign(player, {
    isConnected: true,
    _state: "loading",
    _deviceBox: null,
    _spatialQualityStep: 0,
    _qualityScale: 1,
    _pixelScale: 1,
    _renderScale: undefined,
    _appliedEffectiveScale: undefined,
    _canvas: {
      width: 1280,
      height: 720,
      clientWidth: 998,
      clientHeight: 561,
      style: {},
      getBoundingClientRect: () => ({ width: 997.5, height: 561.09375 }),
    },
    _stage: { clientWidth: 998, clientHeight: 561 },
  });
  player._player.scene_width = () => 1280;
  player._player.scene_height = () => 720;
  player._player.set_render_scale = (scale) => {
    scaleCalls += 1;
    return scale;
  };
  player._player.set_spatial_quality = () => {};

  player._applyRenderScale(true, { redraw: false });
  assert.equal(scaleCalls, 1);
  assert.equal(player._canvas.width, 998);
  assert.equal(player._canvas.height, 561);
  assert.equal(draws.length, 0);

  player._state = "ready";
  player._lastRenderKey = "cached";
  player._deviceBox = { w: 998, h: 561 };
  player._applyRenderScale(true);
  assert.equal(scaleCalls, 1, "1px subpixel ResizeObserver rounding must not re-invoke set_render_scale");
  assert.equal(player._lastRenderKey, "cached", "rest frame must remain cached on 1px jitter");
  assert.equal(draws.length, 0);

  player._qualityScale = 0.85;
  player._applyRenderScale(true);
  assert.equal(scaleCalls, 2, "budget quality scale change must still update render scale");
  assert.equal(draws.length, 1);
});

test("onRuntimeLoadStage notifies subscribers on stage transitions and supports unsubscribe", async () => {
  const sym = Symbol.for("animatix.sdk.runtime");
  const runtimeState = globalThis[sym];
  const snapshot = runtimeState ? { ...runtimeState } : null;
  const previousFetch = globalThis.fetch;
  try {
    const rt = await import("../embed/src/player/runtime.js?stage-isolated");
    const stages = [];
    const unsubscribe = rt.onRuntimeLoadStage((stage) => stages.push(stage));
    globalThis.fetch = async () => new Response("missing", { status: 404 });
    rt.configureRuntime({ manifestUrl: `https://sdk.example/${crypto.randomUUID()}/runtime-manifest.json` });
    await assert.rejects(rt.loadRuntime(), (err) => err.kind === "resource");
    assert.deepEqual(stages, ["manifest", "error:manifest"]);

    unsubscribe();
    await assert.rejects(rt.loadRuntime(), (err) => err.kind === "resource");
    assert.deepEqual(stages, ["manifest", "error:manifest"]);
  } finally {
    globalThis.fetch = previousFetch;
    if (snapshot && runtimeState) Object.assign(runtimeState, snapshot);
  }
});

test("_startLoad consumes _initialSource once, overlaps createPlayer, honors initial-time, and renders once", async (t) => {
  const Playback = await loadPlaybackClass();
  const sym = Symbol.for("animatix.sdk.runtime");
  const runtimeState = globalThis[sym];
  const stateSnapshot = runtimeState ? { ...runtimeState } : null;
  const saved = new Map();
  const mockGlobals = {
    document: { baseURI: "https://scene.example/", visibilityState: "visible", addEventListener() {} },
    window: { matchMedia: () => ({ matches: false }), innerHeight: 0, devicePixelRatio: 1 },
    navigator: {},
    ResizeObserver: class { observe() {} disconnect() {} },
  };
  for (const [key, value] of Object.entries(mockGlobals)) {
    saved.set(key, Object.getOwnPropertyDescriptor(globalThis, key));
    Object.defineProperty(globalThis, key, { value, writable: true, configurable: true });
  }
  const previousFetch = globalThis.fetch;
  const warnings = [];
  t.mock.method(console, "warn", (...args) => warnings.push(args));

  try {
    const manifestUrl = `https://sdk.example/${crypto.randomUUID()}/runtime-manifest.json`;
    const stages = [];
    const renderSizes = [];
    const callOrder = [];
    const validWasm = new Uint8Array([0x00, 0x61, 0x73, 0x6d, 0x01, 0x00, 0x00, 0x00]);

    globalThis.__testWasmState = {
      renderSizes,
      callOrder,
      warnings,
    };
    const entryCode = `
      export default async function init() {}
      export function runtime_build_id() { return "test-build"; }
      export function prepare_source(source) {
        globalThis.__testWasmState.callOrder.push("prepare_source:" + source);
        return {
          analysis: () => ({ ok: true, missing_imports: [], assets: [], fonts: { project_only: true } }),
          build: () => ({
            ok: true,
            duration_s: 3,
            width: 1280,
            height: 720,
            markers: [],
            pause_points: [],
            diagnostics: [{ severity: "info", message: "informational note" }],
          }),
          free() {},
        };
      }
      export async function create_player_for_backend(_canvas, backend) {
        globalThis.__testWasmState.callOrder.push("create_player:" + backend);
        return {
          _scale: 1,
          scene_width: () => 1280,
          scene_height: () => 720,
          set_render_scale(s) { this._scale = s; return s; },
          set_spatial_quality() {},
          render_frame(time) {
            globalThis.__testWasmState.renderSizes.push({ time, scale: this._scale });
            return true;
          },
          frame_diagnostics: () => [],
          free() {},
        };
      }
    `;
    const entryUrl = `data:text/javascript;base64,${Buffer.from(entryCode).toString("base64")}`;
    const wasmUrl = new URL("animatix_web_bg.wasm", manifestUrl).href;
    const fetchedUrls = [];
    globalThis.fetch = async (url) => {
      const str = String(url);
      fetchedUrls.push(str);
      if (str === manifestUrl) {
        return new Response(JSON.stringify({
          schema_version: 1,
          build_id: "test-build",
          entry: entryUrl,
          wasm: "animatix_web_bg.wasm",
          render_backends: ["webgpu", "webgl2"],
          files: { "animatix_web_bg.wasm": { url: wasmUrl } },
        }), { status: 200 });
      }
      if (str === wasmUrl) {
        return new Response(validWasm, { status: 200, headers: { "Content-Type": "application/wasm" } });
      }
      throw new Error(`unexpected fetch: ${str}`);
    };
    configureRuntime({ manifestUrl, backend: "webgl2" });

    const player = Object.create(Playback.prototype);
    const attrs = new Map([
      ["src", "https://scene.example/demo.amx"],
      ["initial-time", "1.25"],
    ]);
    const events = [];
    Object.assign(player, {
      _state: "idle",
      _loadStage: "idle",
      _destroyed: false,
      _operationGeneration: 0,
      _operationController: null,
      _playing: false,
      _loop: false,
      _time: 0,
      _duration: 0,
      _restTime: 0,
      _lastAlpha: 1,
      _renderFailures: 0,
      _vars: null,
      _varsWaiters: [],
      _markers: [],
      _namedCues: [],
      _pausePoints: [],
      _renderRevision: 0,
      _lastRenderKey: null,
      _lastRenderWall: undefined,
      _initialSource: { src: "https://scene.example/demo.amx", text: "preloaded scene" },
      _editorDiagnosticsLoaded: false,
      _editorDiagnosticsPromise: null,
      isConnected: true,
      shadowRoot: { querySelector: () => null },
      _stage: { style: {}, appendChild() {}, clientWidth: 640, clientHeight: 360 },
      _canvas: {
        width: 1280,
        height: 720,
        hidden: true,
        style: {},
        clientWidth: 640,
        clientHeight: 360,
        getBoundingClientRect: () => ({ width: 640, height: 360 }),
      },
      _veil: { className: "", isConnected: true, replaceChildren() {} },
      _playbtn: { classList: { add() {}, remove() {} } },
      _skeleton: { classList: { add() {} }, isConnected: false, remove() {} },
      _frameDiagnosticStatus: { hidden: true, textContent: "" },
      getAttribute: (name) => attrs.get(name) ?? null,
      hasAttribute: (name) => attrs.has(name),
      dispatchEvent(event) {
        events.push(event);
        if (event.type === "amxloadstage") stages.push(event.detail.stage);
      },
    });

    await player._startLoad();

    assert.equal(player._state, "ready");
    assert.equal(player._initialSource, null, "_initialSource must be cleared once consumed");
    assert.equal(fetchedUrls.includes("https://scene.example/demo.amx"), false, "preloaded source must skip fetchSource");
    assert.equal(player.time, 1.25);
    assert.equal(player._restTime, 1.25);
    assert.equal(player._editorDiagnosticsLoaded, false);
    assert.deepEqual(renderSizes, [{ time: 1.25, scale: 0.5 }], "first frame must render exactly once at viewport scale");
    assert.equal(warnings.length, 0, "info-only diagnostics must not trigger console.warn");
    assert.ok(stages.includes("runtime:manifest"));
    assert.ok(stages.includes("first-frame"));
    assert.equal(stages.at(-1), "ready");
    assert.equal(events.at(-1).type, "amxready");
    player._renderScaleObserver?.disconnect?.();
    clearTimeout(player._renderScaleRetry);
    player._backendUnregister?.();
  } finally {
    delete globalThis.__testWasmState;
    globalThis.fetch = previousFetch;
    if (stateSnapshot && runtimeState) Object.assign(runtimeState, stateSnapshot);
    for (const [key, descriptor] of saved) {
      if (descriptor) Object.defineProperty(globalThis, key, descriptor);
      else delete globalThis[key];
    }
  }
});

test("native wasm transport compiles streaming directly without wrapping the response", async () => {
  const validWasm = new Uint8Array([0x00, 0x61, 0x73, 0x6d, 0x01, 0x00, 0x00, 0x00]);
  const runtimeState = globalThis[Symbol.for("animatix.sdk.runtime")];
  const stateSnapshot = runtimeState ? { ...runtimeState } : null;
  const previousFetch = globalThis.fetch;
  const previousCompileStreaming = WebAssembly.compileStreaming;
  const previousNavigator = Object.getOwnPropertyDescriptor(globalThis, "navigator");
  const previousLocation = Object.getOwnPropertyDescriptor(globalThis, "location");
  let compileArg = null;
  let wasmResponse = null;
  let fetchedUrls = [];
  let initCalls = 0;

  try {
    delete globalThis.location;
    Object.assign(runtimeState, {
      manifestUrl: null,
      started: false,
      promise: null,
      backendPreference: "auto",
      backendConfigured: false,
      wasmTransport: "gzip-twin",
      selectedBackend: null,
      webgpuInitPromise: null,
      webgpuInitialized: false,
      backendLost: false,
      loadStage: "idle",
    });
    const manifestUrl = "https://native.example/runtime/runtime-manifest.json";
    const wasmUrl = "https://native.example/runtime/engine.wasm";
    const gzipUrl = "https://native.example/runtime/engine.wasm.gz";
    const entryCode = `
      export default async function init() {}
      export function runtime_build_id() { return "native-test"; }
      export async function init_engine() { globalThis.__nativeInitCalls += 1; }
    `;
    globalThis.__nativeInitCalls = 0;
    const entryUrl = `data:text/javascript;base64,${Buffer.from(entryCode).toString("base64")}`;
    Object.defineProperty(globalThis, "navigator", { configurable: true, value: { gpu: {} } });
    globalThis.fetch = async (url) => {
      const str = String(url);
      fetchedUrls.push(str);
      if (str === manifestUrl) {
        return new Response(JSON.stringify({
          schema_version: 1,
          build_id: "native-test",
          entry: entryUrl,
          wasm: "engine.wasm",
          render_backends: ["webgpu", "webgl2"],
          files: { "engine.wasm": { url: wasmUrl, gzip_url: gzipUrl } },
        }), { status: 200 });
      }
      if (str === wasmUrl) {
        wasmResponse = new Response(validWasm, { status: 200, headers: { "Content-Type": "application/wasm" } });
        return wasmResponse;
      }
      throw new Error(`unexpected fetch: ${str}`);
    };
    WebAssembly.compileStreaming = async (source) => {
      compileArg = source;
      return WebAssembly.compile(await source.arrayBuffer());
    };

    configureRuntime({ manifestUrl, wasmTransport: "native" });
    const runtime = await warmupRuntime({ initGpu: true });
    assert.ok(runtime);
    await new Promise((resolve) => setTimeout(resolve, 0));
    initCalls = globalThis.__nativeInitCalls;

    assert.ok(fetchedUrls.includes(wasmUrl));
    assert.equal(fetchedUrls.includes(gzipUrl), false);
    assert.equal(compileArg, wasmResponse, "compileStreaming must receive the original Response for V8 code caching");
    assert.equal(initCalls, 1, "warmupRuntime({ initGpu: true }) should start single-flight WebGPU init");
    assert.doesNotThrow(() => configureRuntime({ wasmTransport: "native" }));
    assert.throws(() => configureRuntime({ wasmTransport: "gzip-twin" }), /runtime configuration is fixed/);
  } finally {
    delete globalThis.__nativeInitCalls;
    globalThis.fetch = previousFetch;
    WebAssembly.compileStreaming = previousCompileStreaming;
    if (previousNavigator) Object.defineProperty(globalThis, "navigator", previousNavigator);
    else delete globalThis.navigator;
    if (previousLocation) Object.defineProperty(globalThis, "location", previousLocation);
    else delete globalThis.location;
    if (stateSnapshot && runtimeState) Object.assign(runtimeState, stateSnapshot);
  }
});

test("warmupRuntime skips WebGPU when navigator.gpu is undefined or webgl2 is requested", async () => {
  const validWasm = new Uint8Array([0x00, 0x61, 0x73, 0x6d, 0x01, 0x00, 0x00, 0x00]);
  const runtimeState = globalThis[Symbol.for("animatix.sdk.runtime")];
  const stateSnapshot = runtimeState ? { ...runtimeState } : null;
  const previousFetch = globalThis.fetch;
  const previousNavigator = Object.getOwnPropertyDescriptor(globalThis, "navigator");
  const previousLocation = Object.getOwnPropertyDescriptor(globalThis, "location");

  async function runCase({ navValue, backend }) {
    delete globalThis.location;
    Object.assign(runtimeState, {
      manifestUrl: null,
      started: false,
      promise: null,
      backendPreference: "auto",
      backendConfigured: false,
      wasmTransport: "gzip-twin",
      selectedBackend: null,
      webgpuInitPromise: null,
      webgpuInitialized: false,
      backendLost: false,
      loadStage: "idle",
    });
    const manifestUrl = `https://warmup-${Math.random().toString(36).slice(2)}.example/runtime-manifest.json`;
    const wasmUrl = new URL("engine.wasm", manifestUrl).href;
    globalThis.__warmupInitCalls = 0;
    const entryCode = `
      export default async function init() {}
      export function runtime_build_id() { return "warmup-test"; }
      export async function init_engine() { globalThis.__warmupInitCalls += 1; }
    `;
    const entryUrl = `data:text/javascript;base64,${Buffer.from(entryCode).toString("base64")}`;
    Object.defineProperty(globalThis, "navigator", { configurable: true, value: navValue });
    globalThis.fetch = async (url) => {
      if (String(url) === manifestUrl) {
        return new Response(JSON.stringify({
          schema_version: 1,
          build_id: "warmup-test",
          entry: entryUrl,
          wasm: "engine.wasm",
          render_backends: ["webgpu", "webgl2"],
          files: { "engine.wasm": { url: wasmUrl } },
        }), { status: 200 });
      }
      return new Response(validWasm, { status: 200, headers: { "Content-Type": "application/wasm" } });
    };
    const opts = { manifestUrl, ...(backend ? { backend } : {}) };
    configureRuntime(opts);
    const runtime = await warmupRuntime({ initGpu: true });
    assert.ok(runtime, "warmupRuntime must resolve the runtime object in test cases");
    await new Promise((resolve) => setTimeout(resolve, 0));
    return globalThis.__warmupInitCalls;
  }

  try {
    assert.equal(await runCase({ navValue: { gpu: undefined } }), 0);
    assert.equal(await runCase({ navValue: { gpu: {} }, backend: "webgl2" }), 0);

    // Query parameter ?amx-backend=webgl2 must flip backendPreference before warmupWebGpu runs.
    Object.assign(runtimeState, {
      manifestUrl: "https://query.example/runtime-manifest.json",
      started: false,
      promise: null,
      backendPreference: "auto",
      backendConfigured: false,
    });
    Object.defineProperty(globalThis, "location", { configurable: true, value: { search: "?amx-backend=webgl2" } });
    globalThis.fetch = async () => new Response("nope", { status: 500 });
    assert.equal(await warmupRuntime({ initGpu: true }), null);
    assert.equal(runtimeState.backendPreference, "webgl2");
  } finally {
    delete globalThis.__warmupInitCalls;
    globalThis.fetch = previousFetch;
    if (previousNavigator) Object.defineProperty(globalThis, "navigator", previousNavigator);
    else delete globalThis.navigator;
    if (previousLocation) Object.defineProperty(globalThis, "location", previousLocation);
    else delete globalThis.location;
    if (stateSnapshot && runtimeState) Object.assign(runtimeState, stateSnapshot);
  }
});

test("compileStreaming rejection or absence reuses unconsumed response without a second network fetch", async () => {
  const validWasm = new Uint8Array([0x00, 0x61, 0x73, 0x6d, 0x01, 0x00, 0x00, 0x00]);
  const runtimeState = globalThis[Symbol.for("animatix.sdk.runtime")];
  const stateSnapshot = runtimeState ? { ...runtimeState } : null;
  const previousFetch = globalThis.fetch;
  const previousCompileStreaming = WebAssembly.compileStreaming;
  let wasmFetchCount = 0;

  try {
    Object.assign(runtimeState, {
      manifestUrl: null,
      started: false,
      promise: null,
      backendPreference: "auto",
      backendConfigured: false,
      wasmTransport: "gzip-twin",
      selectedBackend: null,
      webgpuInitPromise: null,
      webgpuInitialized: false,
      backendLost: false,
      loadStage: "idle",
    });
    const manifestUrl = `https://fallback-${Math.random().toString(36).slice(2)}.example/runtime-manifest.json`;
    const wasmUrl = new URL("engine.wasm", manifestUrl).href;
    const entryCode = `
      export default async function init({ module_or_path }) {
        if (!(module_or_path instanceof WebAssembly.Module)) throw new Error("expected compiled module");
      }
      export function runtime_build_id() { return "fallback-1"; }
    `;
    const entryUrl = `data:text/javascript;base64,${Buffer.from(entryCode).toString("base64")}`;

    globalThis.fetch = async (url) => {
      if (String(url) === manifestUrl) {
        return new Response(JSON.stringify({
          schema_version: 1,
          build_id: "fallback-1",
          entry: entryUrl,
          wasm: "engine.wasm",
          files: { "engine.wasm": { url: wasmUrl } },
        }), { status: 200 });
      }
      if (String(url) === wasmUrl) {
        wasmFetchCount += 1;
        return new Response(validWasm, { status: 200, headers: { "Content-Type": "application/wasm" } });
      }
      throw new Error(`unexpected fetch: ${url}`);
    };
    WebAssembly.compileStreaming = async () => {
      throw new TypeError("simulated streaming rejection before consuming body");
    };

    configureRuntime({ manifestUrl, wasmTransport: "native" });
    const runtime = await warmupRuntime({ initGpu: false });
    assert.ok(runtime);
    assert.equal(wasmFetchCount, 1, "streaming fallback must reuse cloned response without a second fetch");
  } finally {
    globalThis.fetch = previousFetch;
    WebAssembly.compileStreaming = previousCompileStreaming;
    if (stateSnapshot && runtimeState) Object.assign(runtimeState, stateSnapshot);
  }
});

test("late WebGPU warmup completion after timeout fallback to WebGL2 does not mark webgpuInitialized", async () => {
  const { chooseBackend } = await import("../embed/src/player/runtime-backend.js");
  let resolveWarmup;
  const pageState = {
    selectedBackend: null,
    webgpuInitPromise: null,
    webgpuInitialized: false,
    webgpuFallbackEpoch: 0,
    backendGeneration: 0,
    backendLost: false,
  };
  const fakeModule = {
    init_engine: () => new Promise((resolve) => { resolveWarmup = resolve; }),
    create_player_for_backend: (_canvas, backend) => ({
      backend,
      backend_generation: () => 1,
      free() {},
    }),
  };

  // Start warmup before chooseBackend races timeout.
  const selectedPromise = chooseBackend(
    fakeModule,
    {},
    () => ({}),
    "auto",
    pageState,
    ["webgpu", "webgl2"],
    15,
  );
  const selected = await selectedPromise;
  assert.equal(selected.backend, "webgl2");
  assert.equal(pageState.selectedBackend, "webgl2");
  assert.equal(pageState.webgpuInitialized, false);

  // Now let the slow in-flight WebGPU init finish after fallback happened.
  resolveWarmup();
  await new Promise((resolve) => setTimeout(resolve, 10));
  assert.equal(pageState.webgpuInitialized, false, "timed-out warmup must not flip webgpuInitialized after webgl2 fallback");
});
