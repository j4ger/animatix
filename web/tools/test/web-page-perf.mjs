#!/usr/bin/env node
// Measure page cadence through Chromium CDP after all players reach ready.
// A smoke pass does not establish pacing. Default to headed, native Vulkan
// on the host display; Dawn uses the ICD from VK_ICD_FILENAMES. SwiftShader
// results are incomparable with hardware and require explicit opt-in.
//
// Usage:
//   nix develop -c bash -lc 'DISPLAY=:0 \
//     VK_ICD_FILENAMES=/run/opengl-driver/share/vulkan/icd.d/nvidia_icd.json \
//     node web/tools/test/web-page-perf.mjs'
//   WPP_PAGE=/dev/multi-probe.html ... node web/tools/test/web-page-perf.mjs
//
// Env:
//   WPP_PAGE         page to measure (default /dev/multi-probe.html)
//   WPP_SECONDS      measurement window in seconds (default 5)
//   WPP_HEADED       1 (default) real window on $DISPLAY; 0 = --headless=new
//   WPP_SOFTWARE     1 = SwiftShader (CI/no-GPU); implies headless. Default 0.
//   WPP_SETTLE_MS    quiet time before the window (default 2000)
//   WPP_ALL_VISIBLE  1 = emulate a viewport tall enough to show every player
//                    (a stress run; default measures the natural viewport)
//   WPP_OUT          JSON output path (default target/perf/web-baseline.json)
//   WPP_WINDOW       WxH window (default 1440x900)
//   WPP_EXTRA_FLAGS  extra Chromium flags, whitespace separated
//   CHROME, PYTHON   override the binaries
//
// The default developer probe is not comparable with the retired public tour.
// Readiness centers each player and loads lazy scenes. The window stays at
// the last player unless WPP_ALL_VISIBLE is set. Hidden players idle, so
// interpret cadence alongside window.visible_players and adaptive state.
//
// rAF measures compositor cadence, capped by display refresh; hidden or
// headless tabs may lack callbacks (docs/performance_evaluation.md §3.7).
// For GPU frame cost use web/dev/perf-probe.html (debug_bench_frames +
// debug_gpu_drain).
//
// Stdout: one JSON object. Pretty copies: WPP_OUT and target/perf/pages/.
// Progress and diagnostics go to stderr.
//
// Exit 1 on load/player/adapter failure or unrequested SwiftShader.
//
// No third-party dependencies: Node 22+ has fetch and WebSocket.

import { execFileSync, spawn } from "node:child_process";
import { mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join, relative } from "node:path";
import { fileURLToPath } from "node:url";
import { digest, verify as verifySdk } from "../sdk.mjs";
import { Cdp } from "./cdp-client.mjs";
import { freePort, killGroup, waitFor } from "./webgpu-browser.mjs";

const ROOT = dirname(dirname(dirname(dirname(fileURLToPath(import.meta.url)))));
const CHROME = process.env.CHROME || "chromium";
const PYTHON = process.env.PYTHON || "python3";
const PAGE = process.env.WPP_PAGE || "/dev/multi-probe.html";
const SECONDS = Math.max(1, Number(process.env.WPP_SECONDS || 5));
const HEADED = process.env.WPP_HEADED !== "0";
const SOFTWARE = process.env.WPP_SOFTWARE === "1";
const SETTLE_MS = Math.max(0, Number(process.env.WPP_SETTLE_MS || 2000));
const ALL_VISIBLE = process.env.WPP_ALL_VISIBLE === "1";
const OUT = process.env.WPP_OUT || join(ROOT, "target/perf/web-baseline.json");
const WINDOW_SIZE = process.env.WPP_WINDOW || "1440x900";
const WEB_ROOT = join(ROOT, "web");
const SDK_ROOT = join(WEB_ROOT, "runtime");
const MANIFEST = join(SDK_ROOT, "runtime-manifest.json");
const PLAYER_TIMEOUT_MS = 120_000;

const sleep = (ms) => new Promise((resolve) => setTimeout(resolve, ms));
const log = (message) => process.stderr.write(`web-page-perf: ${message}\n`);

const children = [];
function killChildren() {
  for (const child of children) killGroup(child);
}
process.on("exit", killChildren);
for (const signal of ["SIGINT", "SIGTERM"]) {
  process.on(signal, () => {
    killChildren();
    process.exit(130);
  });
}

function evaluate(cdp, fn, args = [], timeoutMs) {
  const expression = `(${fn.toString()})(${args.map((arg) => JSON.stringify(arg) ?? "undefined").join(", ")})`;
  return cdp.evaluate(expression, timeoutMs);
}

function git(args) {
  try {
    return execFileSync("git", args, { cwd: ROOT, encoding: "utf8", stdio: ["ignore", "pipe", "ignore"] }).trim();
  } catch {
    return null;
  }
}

// ── page-side probes ────────────────────────────────────────────────────────

// Install before the SDK upgrades any players. Timestamps are relative to navigation.
function preDocumentProbe() {
  const phases = new WeakMap();
  const probe = window.__wpp = { errors: [], adapters: [], phases };
  addEventListener(
    "amxerror",
    (event) => {
      const detail = event.detail || {};
      let text = "amxerror";
      if (detail.message) text = String(detail.message);
      else if (detail.error) text = detail.error.message || String(detail.error);
      else if (detail.diagnostics) {
        try {
          text = JSON.stringify(detail.diagnostics).slice(0, 800);
        } catch {
          // keep the default text
        }
      }
      probe.errors.push(text);
    },
    true,
  );

  if (typeof GPUAdapter !== "undefined") {
    const requestDevice = GPUAdapter.prototype.requestDevice;
    GPUAdapter.prototype.requestDevice = async function (...args) {
      const device = await requestDevice.apply(this, args);
      const info = this.info || {};
      probe.adapters.push({
        vendor: info.vendor ?? null,
        architecture: info.architecture ?? null,
        device: info.device ?? null,
        description: info.description ?? null,
        fallback: this.isFallbackAdapter ?? info.isFallbackAdapter ?? null,
      });
      return device;
    };
  }

  const define = customElements.define;
  customElements.define = function (name, ctor, options) {
    if (name === "amx-player") {
      this.define = define;
      const proto = ctor.prototype;
      const { _startLoad, _prepareDocument, _presentFrame } = proto;
      proto._startLoad = function (...args) {
        if (this._state === "idle" && this.getAttribute("src") && !this._destroyed) {
          phases.set(this, { load_admitted_ms: performance.now() });
        }
        return _startLoad.apply(this, args);
      };
      proto._prepareDocument = async function (...args) {
        const timing = phases.get(this);
        if (timing && timing.prepare_started_ms === undefined) timing.prepare_started_ms = performance.now();
        const prepared = await _prepareDocument.apply(this, args);
        if (timing && timing.prepare_completed_ms === undefined) timing.prepare_completed_ms = performance.now();
        return prepared;
      };
      proto._presentFrame = function (...args) {
        const submitted = _presentFrame.apply(this, args);
        const timing = phases.get(this);
        if (submitted && timing && timing.first_draw_submitted_ms === undefined) {
          timing.first_draw_submitted_ms = performance.now();
          const engine = this._runtime?.module;
          Promise.resolve().then(() => engine.debug_gpu_drain()).then(() => {
            timing.first_draw_completed_ms = performance.now();
          }, error => {
            timing.error = `first frame GPU completion failed: ${error.message ?? error}`;
          });
        }
        return submitted;
      };
    }
    return define.call(this, name, ctor, options);
  };
}

// Use the smoke gate's readiness sequence one player at a time, so the driver
// can report progress and enforce a global deadline.
async function ensurePlayer(index, timeoutMs) {
  const sleep = (ms) => new Promise((resolve) => setTimeout(resolve, ms));
  const players = [...document.querySelectorAll("amx-player")];
  const player = players[index];
  if (!player) return { error: `player ${index} disappeared from the page` };
  const src = player.getAttribute("src") || `#${index}`;
  const deadline = Date.now() + timeoutMs;
  const { phases, errors } = window.__wpp;
  player.scrollIntoView({ block: "center", behavior: "instant" });
  if (player._state === "idle" && typeof player.loadNow === "function") player.loadNow();
  for (;;) {
    if (errors.length) {
      return { error: `amxerror on ${src}: ${errors[0]}`, states: players.map((p) => p._state) };
    }
    if (player._state === "error") {
      return { error: `player error on ${src}`, states: players.map((p) => p._state) };
    }
    const timing = phases.get(player);
    if (timing?.error) return { error: `${src}: ${timing.error}` };
    if (player._state === "ready" && timing?.first_draw_completed_ms !== undefined) {
      const canvas = player.shadowRoot?.querySelector("canvas");
      if (!canvas) return { error: `${src}: no canvas in the player's shadow root` };
      return {
        src, width: canvas.width, height: canvas.height, timing,
        build_id: player._runtime?.manifest?.build_id,
        backend: player._runtime?.backend?.(),
      };
    }
    if (Date.now() > deadline) {
      return {
        error: `timed out waiting for ${src} to be ready and complete a frame (state: ${player._state})`,
        states: players.map((p) => p._state),
      };
    }
    await sleep(100);
  }
}

function probeCaps() {
  return {
    webgpu: Boolean(navigator.gpu),
    adapters: window.__wpp.adapters,
    user_agent: navigator.userAgent,
    device_pixel_ratio: window.devicePixelRatio,
    hardware_concurrency: navigator.hardwareConcurrency,
    visibility_state: document.visibilityState,
  };
}

// Read current/legacy player spellings; report absent raster pixels as null,
// never estimate them from the canvas.
function snapshotPlayers() {
  const finite = (value) => (typeof value === "number" && Number.isFinite(value) ? value : null);
  const call = (player, name) => {
    try {
      return typeof player[name] === "function" ? player[name]() : null;
    } catch {
      return null;
    }
  };
  const read = (player, name) => {
    try {
      return player[name];
    } catch {
      return undefined;
    }
  };
  return [...document.querySelectorAll("amx-player")].map((player, index) => {
    const canvas = (player.shadowRoot && player.shadowRoot.querySelector("canvas")) || null;
    let rasterPixels = null;
    for (const name of ["rasterPixels", "_rasterPixels"]) {
      const value = call(player, name);
      if (value !== null && value !== undefined) {
        rasterPixels = finite(value) ?? null;
        break;
      }
    }
    return {
      index,
      src: player.getAttribute("src") || null,
      state: player._state ?? null,
      visible: player._visible ?? null,
      // `playing` is a draw in the window; `parked` is the page-level
      // concurrency cap holding this embed off the clock
      // (`window.__amxMaxPlaying`), which is not the same as an idle/offscreen
      // player. Reading both is what makes "vis 7, play 1" interpretable.
      playing: player._playing ?? null,
      parked: player._parkedFromPage ?? null,
      render_scale: finite(read(player, "renderScale") ?? read(player, "_renderScale")),
      pressure: finite(read(player, "pressure") ?? read(player, "_pressure")),
      target_fps: finite(read(player, "_targetFps") ?? read(player, "targetFps")),
      raster_pixels: rasterPixels,
      canvas_pixels: canvas ? canvas.width * canvas.height : null,
      canvas_css: canvas ? { width: canvas.clientWidth, height: canvas.clientHeight } : null,
    };
  });
}

// Use gaps between consecutive rAF callbacks and nearest-rank (ceil)
// percentiles, as in the render probes.
async function measureFrames(seconds) {
  const windowMs = Math.max(1, seconds) * 1000;
  const stamps = [];
  const start = performance.now();
  await new Promise((resolve) => {
    const tick = (timestamp) => {
      stamps.push(timestamp);
      if (timestamp - start < windowMs) requestAnimationFrame(tick);
      else resolve();
    };
    requestAnimationFrame(tick);
  });

  const intervals = [];
  for (let i = 1; i < stamps.length; i += 1) intervals.push(stamps[i] - stamps[i - 1]);
  const sorted = [...intervals].sort((a, b) => a - b);
  const round = (value) => (value === null || value === undefined ? null : Math.round(value * 100) / 100);
  const percentile = (p) => {
    if (!sorted.length) return null;
    const rank = Math.ceil((p / 100) * sorted.length);
    return sorted[Math.min(sorted.length - 1, Math.max(0, rank - 1))];
  };
  const span = stamps.length > 1 ? stamps[stamps.length - 1] - stamps[0] : 0;
  const mean = intervals.length ? intervals.reduce((sum, value) => sum + value, 0) / intervals.length : null;
  return {
    count: stamps.length,
    duration_ms: round(span),
    fps: span > 0 ? round(((stamps.length - 1) / span) * 1000) : 0,
    min_ms: round(sorted[0] ?? null),
    mean_ms: round(mean),
    p50_ms: round(percentile(50)),
    p95_ms: round(percentile(95)),
    p99_ms: round(percentile(99)),
    max_ms: round(sorted[sorted.length - 1] ?? null),
    long_33: intervals.filter((value) => value > 33).length,
    long_50: intervals.filter((value) => value > 50).length,
    long_100: intervals.filter((value) => value > 100).length,
  };
}

// Snapshot on-screen players; hidden embeds pause by design.
function visiblePlayers() {
  return [...document.querySelectorAll("amx-player")].filter((player) => player._visible === true).length;
}

// ── Chromium launch ─────────────────────────────────────────────────────────

function chromeFlags({ cdpPort, profile, headed }) {
  const flags = [
    "--no-sandbox",
    "--disable-dev-shm-usage",
    "--disable-gpu-sandbox",
    "--no-first-run",
    "--no-default-browser-check",
    "--mute-audio",
    "--disable-background-networking",
    "--disable-extensions",
    // A baseline must not be throttled because the window lost focus.
    "--disable-backgrounding-occluded-windows",
    "--disable-renderer-backgrounding",
    "--disable-background-timer-throttling",
    `--window-size=${WINDOW_SIZE}`,
    `--remote-debugging-port=${cdpPort}`,
    `--user-data-dir=${profile}`,
    "about:blank",
  ];

  if (SOFTWARE) {
    // Expose the bundled SwiftShader ICD for CI/no-GPU runs.
    flags.unshift("--headless=new");
    flags.push(
      "--enable-unsafe-webgpu",
      "--enable-unsafe-swiftshader",
      "--use-gl=angle",
      "--use-angle=swiftshader",
      "--use-vulkan=swiftshader",
      "--disable-vulkan-surface",
      "--enable-features=Vulkan",
      "--ignore-gpu-blocklist",
    );
  } else {
    // Dawn uses VK_ICD_FILENAMES. Omit --enable-unsafe-webgpu here to avoid
    // selecting SwiftShader for a hardware baseline.
    flags.push("--use-vulkan=native", "--enable-features=Vulkan,WebGPUService", "--ignore-gpu-blocklist");
    if (!headed) {
      // Headless has no Vulkan surface; point the ANGLE compositor at Vulkan.
      flags.unshift("--headless=new", "--disable-vulkan-surface", "--use-gl=angle", "--use-angle=vulkan");
    }
  }

  if (process.env.WPP_EXTRA_FLAGS) {
    flags.push(...process.env.WPP_EXTRA_FLAGS.split(/\s+/).filter(Boolean));
  }
  return flags;
}

function adapterLooksSoftware(adapter) {
  if (!adapter) return false;
  const haystack = [adapter.vendor, adapter.architecture, adapter.device, adapter.description]
    .filter(Boolean)
    .join(" ")
    .toLowerCase();
  return adapter.fallback === true || /swiftshader|llvmpipe|softpipe|software/.test(haystack);
}

// ── main ────────────────────────────────────────────────────────────────────

async function run() {
  const commit = git(["rev-parse", "HEAD"]);
  const worktreeDirty = Boolean(git(["status", "--porcelain", "--untracked-files=no"]));
  let sdk, manifestHash;
  try {
    manifestHash = digest(readFileSync(MANIFEST));
    sdk = verifySdk(SDK_ROOT, { current: true });
  } catch (error) {
    throw new Error(`The current SDK must verify before measuring. Build it with web/tools/build/ensure-web-pkg.sh (or pass --dev for a development SDK). ${error.message}`);
  }
  if (!Number.isFinite(SECONDS) || !Number.isFinite(SETTLE_MS)) throw new Error("WPP_SECONDS and WPP_SETTLE_MS must be finite numbers");

  const sitePort = await freePort();
  const cdpPort = await freePort();
  const base = `http://127.0.0.1:${sitePort}`;
  const profile = mkdtempSync(join(tmpdir(), "amx-page-perf-"));
  const headed = HEADED && !SOFTWARE;

  let serverLog = "";
  let chromeLog = "";
  let consoleLog = "";

  const server = spawn(PYTHON, [join(ROOT, "web/tools/dev/serve-web.py"), String(sitePort), WEB_ROOT, "--host", "127.0.0.1"], {
    cwd: ROOT,
    env: { ...process.env, SERVE_BASE: "/" },
    detached: true,
    stdio: ["ignore", "pipe", "pipe"],
  });
  children.push(server);
  server.stdout.on("data", (chunk) => (serverLog += chunk));
  server.stderr.on("data", (chunk) => (serverLog += chunk));

  const chrome = spawn(CHROME, chromeFlags({ cdpPort, profile, headed }), {
    detached: true,
    stdio: ["ignore", "pipe", "pipe"],
  });
  children.push(chrome);
  chrome.stdout.on("data", (chunk) => (chromeLog += chunk));
  chrome.stderr.on("data", (chunk) => (chromeLog += chunk));

  let cdp;
  try {
    await waitFor("the local site server", 20000, async () => (await fetch(`${base}/`)).ok);
    const pageResponse = await fetch(`${base}${PAGE}`);
    if (!pageResponse.ok) {
      throw new Error(`${PAGE} returned HTTP ${pageResponse.status} from the local server`);
    }
    await waitFor("Chromium's CDP endpoint", 30000, async () => {
      const response = await fetch(`http://127.0.0.1:${cdpPort}/json/version`);
      return response.ok;
    });

    // Install the document-start probe before navigating away from about:blank.
    let response = await fetch(`http://127.0.0.1:${cdpPort}/json/new?${encodeURIComponent("about:blank")}`, {
      method: "PUT",
    });
    if (!response.ok) {
      response = await fetch(`http://127.0.0.1:${cdpPort}/json/new?${encodeURIComponent("about:blank")}`);
    }
    if (!response.ok) throw new Error(`could not create a CDP target (HTTP ${response.status})`);
    const target = await response.json();

    cdp = new Cdp(target.webSocketDebuggerUrl, { openTimeoutMs: 8_000 });
    cdp.onEvent = (message) => {
      if (message.method === "Runtime.consoleAPICalled") {
        const args = (message.params.args || [])
          .map((arg) => arg.value ?? arg.description ?? arg.type ?? "")
          .join(" ");
        consoleLog += `[${message.params.type}] ${args}\n`;
      } else if (message.method === "Runtime.exceptionThrown") {
        const details = message.params.exceptionDetails || {};
        consoleLog += `[exception] ${details.text || ""} ${details.exception?.description || ""}\n`;
      }
    };
    await cdp.open();
    await cdp.send("Page.enable");
    await cdp.send("Runtime.enable");
    await cdp.send("Page.addScriptToEvaluateOnNewDocument", { source: `(${preDocumentProbe.toString()})()` });

    const navigation = await cdp.send("Page.navigate", { url: `${base}${PAGE}` });
    if (navigation.errorText) throw new Error(`${PAGE} failed to load: ${navigation.errorText}`);
    await waitFor(`load of ${PAGE}`, 60_000, async () => await cdp.evaluate("document.readyState") === "complete");

    if (!await evaluate(cdp, () => Boolean(navigator.gpu))) throw new Error("WebGPU is unavailable in Chromium");
    const count = await evaluate(cdp, () => document.querySelectorAll("amx-player").length);
    log(`${PAGE}: ${count} <amx-player> element(s)`);
    if (!count) throw new Error(`${PAGE}: no <amx-player> element on the page`);

    const startup = [];
    const globalDeadline = Date.now() + 600_000;
    for (let index = 0; index < count; index += 1) {
      const budget = Math.min(PLAYER_TIMEOUT_MS, globalDeadline - Date.now());
      if (budget <= 0) throw new Error(`${PAGE}: timed out waiting for players to become ready`);
      const outcome = await evaluate(cdp, ensurePlayer, [index, budget], budget + 2_000);
      if (outcome.error) {
        const error = new Error(`${PAGE}: ${outcome.error}`);
        error.states = outcome.states;
        throw error;
      }
      if (outcome.build_id !== sdk.build_id) {
        throw new Error(`${outcome.src} loaded SDK ${outcome.build_id ?? "unknown"}; expected ${sdk.build_id}`);
      }
      if (outcome.backend !== "webgpu") throw new Error(`${outcome.src} selected ${outcome.backend ?? "an unknown backend"}; expected WebGPU`);
      startup.push(outcome);
      log(`ready ${index + 1}/${count} (${outcome.src}, canvas ${outcome.width}x${outcome.height})`);
    }

    const caps = await evaluate(cdp, probeCaps);
    log(`mode=${SOFTWARE ? "software" : headed ? "gpu-headed" : "gpu-headless"} adapters=${JSON.stringify(caps.adapters)}`);
    if (!caps.adapters.length || (!SOFTWARE && caps.adapters.some(adapterLooksSoftware))) {
      const error = new Error(caps.adapters.length
        ? "WebGPU used a software device; set WPP_SOFTWARE=1 to measure software"
        : "No WebGPU device creation was observed");
      error.caps = caps;
      throw error;
    }

    const pageErrors = await evaluate(cdp, () => (window.__wpp && window.__wpp.errors) || []);
    if (pageErrors.length) throw new Error(`${PAGE}: amxerror: ${pageErrors[0]}`);

    if (ALL_VISIBLE) {
      const [width = 1440, initialHeight = 900] = WINDOW_SIZE.split("x").map(Number);
      const maxHeight = 20_000;
      const dpr = await evaluate(cdp, () => window.devicePixelRatio || 1);
      let height = Math.min(initialHeight || 900, maxHeight);
      for (;;) {
        await cdp.send("Emulation.setDeviceMetricsOverride", {
          width: width || 1440, height, deviceScaleFactor: dpr, mobile: false,
        });
        // Width and viewport-height CSS units can move the last player after resizing.
        const bottom = await evaluate(cdp, () => Math.ceil(Math.max(
          ...[...document.querySelectorAll("amx-player")].map(player => player.getBoundingClientRect().bottom + window.scrollY),
        )));
        if (bottom <= height) break;
        if (height === maxHeight) throw new Error(`${PAGE}: could not fit all players into a ${maxHeight}px viewport`);
        height = Math.min(Math.max(bottom, Math.ceil(height * 1.25)), maxHeight);
      }
      await evaluate(cdp, () => {
        window.scrollTo(0, 0);
        // The page may leave figures paused until scrolled into view (or until
        // the user interacts). The page-raster budget only allocates over
        // *playing* embeds, so a stress run must actually play them; otherwise
        // it measures an idle compositor and the budget never engages.
        for (const player of document.querySelectorAll("amx-player")) {
          if (player._state === "ready" && !player._playing) player.play?.();
        }
        return true;
      });
      await waitFor("all players to be visible", 10_000, async () => await evaluate(cdp, visiblePlayers) === count);
      log(`all-visible: emulated viewport ${width || 1440}x${height}`);
    }

    await sleep(SETTLE_MS);
    const frame = await evaluate(cdp, measureFrames, [SECONDS], Math.max(30_000, SECONDS * 1_000 + 5_000));
    if (frame.count < 2) {
      // Fewer than two callbacks cannot establish cadence.
      throw new Error(
        `${PAGE}: the rAF window collected ${frame.count} frame(s) — the tab was not rendering; ` +
          "rerun headed on the host display (docs/performance_evaluation.md §3.7)",
      );
    }
    const players = await evaluate(cdp, snapshotPlayers);
    const visible = await evaluate(cdp, visiblePlayers);
    if (ALL_VISIBLE && visible !== count) throw new Error(`${PAGE}: only ${visible} of ${count} players remained visible`);
    const viewport = await evaluate(cdp, () => ({
      width: window.innerWidth,
      height: window.innerHeight,
      device_pixel_ratio: window.devicePixelRatio,
      scroll_y: Math.round(window.scrollY),
    }));

    if (digest(readFileSync(MANIFEST)) !== manifestHash) throw new Error("The SDK manifest changed during measurement");
    const consoleErrors = consoleLog
      .split("\n")
      .filter((line) => line.startsWith("[error]") || line.startsWith("[exception]"));
    if (consoleErrors.length) {
      log(`warning: ${consoleErrors.length} page console error(s), first: ${consoleErrors[0]}`);
    }

    const result = {
      created_utc: new Date().toISOString(),
      commit,
      worktree_dirty: worktreeDirty,
      page: PAGE,
      players,
      startup,
      frame,
      render_scales: players.map((player) => player.render_scale),
      mode: SOFTWARE ? "software-headless" : headed ? "gpu-headed" : "gpu-headless",
      adapter: caps.adapters[0],
      adapters: caps.adapters,
      caps: {
        webgpu: caps.webgpu,
        user_agent: caps.user_agent,
        hardware_concurrency: caps.hardware_concurrency,
        visibility_state: caps.visibility_state,
      },
      window: {
        seconds: SECONDS,
        settle_ms: SETTLE_MS,
        all_visible: ALL_VISIBLE,
        visible_players: visible,
        viewport,
      },
      launch: {
        headed,
        software: SOFTWARE,
        chrome: CHROME,
        flags: chromeFlags({ cdpPort, profile, headed }).filter(
          (flag) => !flag.startsWith("--user-data-dir") && !flag.startsWith("--remote-debugging-port"),
        ),
      },
      sdk: {
        build_id: sdk.build_id,
        source_commit: sdk.build.source_commit,
        input_digest: sdk.build.input_digest,
        profile: sdk.build.profile,
        manifest_sha256: manifestHash,
        entry: sdk.entry,
      },
    };

    mkdirSync(dirname(OUT), { recursive: true });
    writeFileSync(OUT, `${JSON.stringify(result, null, 2)}\n`);
    const slug = PAGE.replace(/^\/+|\/+$/g, "").replace(/[^A-Za-z0-9._-]+/g, "-") || "index";
    const snapshot = join(ROOT, "target/perf/pages", `${slug}.json`);
    mkdirSync(dirname(snapshot), { recursive: true });
    writeFileSync(snapshot, `${JSON.stringify(result, null, 2)}\n`);

    process.stdout.write(`${JSON.stringify(result)}\n`);
    log(
      `${PAGE}: ${frame.count} frames in ${frame.duration_ms}ms → ${frame.fps} fps, ` +
        `p50 ${frame.p50_ms}ms, p95 ${frame.p95_ms}ms, p99 ${frame.p99_ms}ms, ` +
        `max ${frame.max_ms}ms, long>33 ${frame.long_33}, long>50 ${frame.long_50}, ` +
        `${visible} visible player(s), mode ${result.mode}`,
    );
    log(`wrote ${relative(ROOT, OUT)} and ${relative(ROOT, snapshot)}`);
    return result;
  } catch (error) {
    if (error.caps) log(`caps: ${JSON.stringify(error.caps)}`);
    if (error.states) log(`player states: ${error.states.join(",")}`);
    if (consoleLog) log(`page console:\n${consoleLog.slice(-4000)}`);
    if (chromeLog) log(`chromium:\n${chromeLog.slice(-2000)}`);
    if (serverLog) log(`serve-web.py:\n${serverLog.slice(-1000)}`);
    throw error;
  } finally {
    if (cdp) cdp.close();
    killGroup(chrome);
    killGroup(server);
    await sleep(200);
    rmSync(profile, { recursive: true, force: true });
  }
}

run().catch((error) => {
  process.stderr.write(`web-page-perf: FAILED: ${error.message}\n`);
  process.exitCode = 1;
});
