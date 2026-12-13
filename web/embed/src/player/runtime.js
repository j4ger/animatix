// Shared loader for the single unified Animatix Wasm runtime with on-demand
// external fonts. The runtime module is page scoped; player instances remain element scoped.
import { playerError } from "./errors.js";
import { loadVideo } from "./video.js";

const state = (globalThis[Symbol.for("animatix.sdk.runtime")] ??= {
  manifestUrl: null, started: false, promise: null,
});
// These defaults are added rather than replacing the page-global object: a
// page may have loaded an older embed bundle before a newer one is evaluated.
state.backendPreference ??= "auto";
state.backendConfigured ??= false;
state.selectedBackend ??= null;
state.backendGeneration ??= 0;
state.backendSelection ??= null;
state.webgpuInitPromise ??= null;
state.webgpuInitialized ??= false;
state.backendLost ??= false;
state.backendLossCount ??= 0;
state.players ??= new Set();
state.lossBridgeInstalled ??= false;
state.loadStage ??= "idle";
const manifestPromises = new Map();
const FONT_BYTES = new Map();
const BACKENDS = new Set(["auto", "webgpu", "webgl2"]);
const WEBGPU_INIT_TIMEOUT_MS = 4_000;
const stageListeners = new Set();

function setRuntimeLoadStage(stage) {
  state.loadStage = stage;
  for (const listener of [...stageListeners]) {
    try {
      listener(stage);
    } catch (error) {
      console.warn("amx-player: runtime load stage listener failed", error);
    }
  }
}

export function onRuntimeLoadStage(listener) {
  if (typeof listener !== "function") return () => {};
  stageListeners.add(listener);
  return () => {
    stageListeners.delete(listener);
  };
}

export function runtimeLoadStage() {
  return state.loadStage;
}

/** Read-only inventory of this page's bounded, decoded font cache. */
export function debugRuntimeStats() {
  const entries = [...FONT_BYTES.values()];
  return {
    fontCacheEntries: entries.length,
    fontCacheRetainedBytes: entries.reduce((total, entry) => total + (entry.byteLength ?? 0), 0),
    fontCachePending: entries.filter(entry => !entry.settled).length,
    fontCacheConsumers: entries.reduce((total, entry) => total + entry.consumers, 0),
  };
}

function checkedFetch(url, kind = "bytes", signal) {
  // Cache decoded font promises and the runtime instance, never an unread
  // Response: Response.clone() would retain an unconsumed tee for every file.
  return fetch(url, { signal }).then(response => {
    if (!response.ok) throw playerError(new Error(`${kind} HTTP ${response.status}: ${url}`), "resource");
    return response;
  }).catch(error => { throw playerError(error, "resource"); });
}

export function configureRuntime(options = {}) {
  if (!options || typeof options !== "object" || Array.isArray(options)) {
    throw new TypeError("configureRuntime expects an options object");
  }
  const hasManifest = Object.hasOwn(options, "manifestUrl");
  const hasBackend = Object.hasOwn(options, "backend");
  if (!hasManifest && !hasBackend) {
    throw new TypeError("configureRuntime expects { manifestUrl } and/or { backend }");
  }
  let url = state.manifestUrl;
  if (hasManifest) {
    if (typeof options.manifestUrl !== "string") throw new TypeError("manifestUrl must be a string");
    url = new URL(options.manifestUrl, globalThis.document?.baseURI ?? import.meta.url).href;
  }
  let backend = state.backendPreference;
  if (hasBackend) {
    if (typeof options.backend !== "string" || !BACKENDS.has(options.backend)) {
      throw new TypeError("backend must be 'auto', 'webgpu' or 'webgl2'");
    }
    backend = options.backend;
  }
  if (state.started && ((hasManifest && state.manifestUrl !== url) || (hasBackend && backend !== state.backendPreference))) {
    throw new Error("runtime configuration is fixed after loading begins");
  }
  if (hasManifest) state.manifestUrl = url;
  if (hasBackend) {
    state.backendPreference = backend;
    state.backendConfigured = true;
  }
}

/** The backend selected for this page after the first player was created. */
export function runtimeBackend() {
  return state.selectedBackend;
}

/** Shared device generation, useful for diagnosing a loss and recovery. */
export function runtimeBackendGeneration() {
  return state.backendGeneration;
}

/** Return AMX syntax roles as [start, end, role] UTF-16 ranges. */
export async function highlightSource(source) {
  const { module } = await loadRuntime();
  return module.highlight_source(source);
}

/** Token-only UTF-16 ranges for immediate editor feedback. */
export async function highlightLexical(source) {
  const { module } = await loadRuntime();
  return module.highlight_lexical(source);
}

function backendCandidates(preference, availableBackends) {
  const requested = preference === "auto" ? ["webgpu", "webgl2"] : [preference];
  return availableBackends ? requested.filter((backend) => availableBackends.includes(backend)) : requested;
}

function playerFactory(module, backend) {
  if (typeof module.create_player_for_backend === "function") {
    return (canvas) => module.create_player_for_backend(canvas, backend);
  }
  if (backend === "webgpu" && typeof module.create_player === "function") {
    return (canvas) => module.create_player(canvas);
  }
  // Compatibility with the first opt-in WebGL2 trial. New SDKs use the single
  // create_player_for_backend export so backend policy has one wasm boundary.
  if (backend === "webgl2" && typeof module.create_webgl_player === "function") {
    return (canvas) => module.create_webgl_player(canvas);
  }
  throw new Error(`This SDK does not include the ${backend} renderer`);
}

async function initializeBackend(module, backend) {
  if (backend === "webgpu") {
    if (typeof module.init_engine === "function") await module.init_engine();
    else if (typeof module.create_player !== "function" && typeof module.create_player_for_backend !== "function") {
      throw new Error("This SDK does not expose WebGPU initialization");
    }
  } else if (typeof module.create_player_for_backend !== "function" && typeof module.create_webgl_player !== "function") {
    throw new Error("This SDK was built without the WebGL2 renderer");
  }
}

function backendError(error, backend) {
  const wrapped = error instanceof Error ? error : new Error(String(error));
  wrapped.kind ??= "capability";
  wrapped.backend ??= backend;
  return wrapped;
}

function announceBackendLoss(detail) {
  const eventGeneration = Number.isSafeInteger(detail?.generation) ? detail.generation : null;
  if (eventGeneration !== null && eventGeneration < state.backendGeneration) return;
  if (eventGeneration !== null) state.backendGeneration = eventGeneration;
  if (detail?.backend && state.selectedBackend && detail.backend !== state.selectedBackend) return;
  if (state.backendLost) return;
  state.backendLost = true;
  state.backendLossCount += 1;
  const lost = {
    backend: detail?.backend ?? state.selectedBackend,
    generation: state.backendGeneration,
    reason: detail?.reason ?? "device-lost",
    message: detail?.message ?? "The graphics device was lost",
  };
  // WebGPU is a shared page device: every embed must rebuild together. GL
  // devices are per canvas, so their context-lost event is routed only to its
  // owning player by the element's canvas listener.
  if (lost.backend === "webgpu") {
    state.selectedBackend = null;
    state.backendSelection = null;
    state.webgpuInitialized = false;
    state.webgpuInitPromise = null;
  }
  for (const player of [...state.players]) {
    try { player._handleBackendLost?.(lost); }
    catch (error) { console.error("amx-player: backend loss handler failed", error); }
  }
}

function installBackendLossBridge() {
  if (state.lossBridgeInstalled || typeof globalThis.addEventListener !== "function") return;
  state.lossBridgeInstalled = true;
  globalThis.addEventListener("animatixbackendlost", (event) => announceBackendLoss(event.detail ?? {}));
}

async function initializeBackendOnce(module, backend, pageState = state) {
  if (backend !== "webgpu") return initializeBackend(module, backend);
  if (pageState.webgpuInitialized) return;
  if (!pageState.webgpuInitPromise) {
    pageState.webgpuInitPromise = initializeBackend(module, backend)
      .then(() => { pageState.webgpuInitialized = true; })
      .finally(() => { pageState.webgpuInitPromise = null; });
  }
  return pageState.webgpuInitPromise;
}

async function createPlayerForMode(module, backend, canvas, pageState = state) {
  // WebGPU initialization is page shared and single-flight; WebGL2 creation is
  // canvas-specific, so its wasm factory initializes the per-canvas device.
  await initializeBackendOnce(module, backend, pageState);
  return playerFactory(module, backend)(canvas);
}

function raceBackendTimeout(promise, timeoutMs, message) {
  let timer = null;
  let timedOut = false;
  const timeoutPromise = new Promise((_, reject) => {
    timer = setTimeout(() => {
      timedOut = true;
      reject(new Error(message));
    }, timeoutMs);
  });
  return Promise.race([promise, timeoutPromise]).then(
    (result) => result,
    (error) => {
      if (timedOut) {
        Promise.resolve(promise).then((late) => late?.free?.(), () => {});
      }
      throw error;
    },
  ).finally(() => {
    clearTimeout(timer);
  });
}

async function chooseBackend(
  module,
  canvas,
  replaceCanvas,
  preference,
  pageState,
  availableBackends,
  webgpuTimeoutMs = WEBGPU_INIT_TIMEOUT_MS,
) {
  const candidates = backendCandidates(preference, availableBackends);
  if (candidates.length === 0) {
    throw new Error(`This SDK was built without the requested ${preference} renderer`);
  }
  let activeCanvas = canvas;
  let lastError;
  for (let index = 0; index < candidates.length; index += 1) {
    const backend = candidates[index];
    try {
      const lossCount = pageState.backendLossCount ?? 0;
      const attempt = createPlayerForMode(module, backend, activeCanvas, pageState);
      const hasFallback = index + 1 < candidates.length;
      const player = backend === "webgpu" && hasFallback && Number.isFinite(webgpuTimeoutMs) && webgpuTimeoutMs > 0
        ? await raceBackendTimeout(attempt, webgpuTimeoutMs, "WebGPU initialization timed out")
        : await attempt;
      if (backend === "webgpu" && (pageState.backendLossCount ?? 0) !== lossCount) {
        player?.free?.();
        throw new Error("WebGPU device was lost during initialization");
      }
      pageState.selectedBackend = backend;
      pageState.backendLost = false;
      const wasmGeneration = Number(player?.backend_generation?.());
      if (backend === "webgpu" && Number.isSafeInteger(wasmGeneration) && wasmGeneration > 0) {
        pageState.backendGeneration = wasmGeneration;
      } else {
        pageState.backendGeneration += 1;
      }
      return { player, canvas: activeCanvas, backend, generation: pageState.backendGeneration, owner: replaceCanvas };
    } catch (error) {
      lastError = backendError(error, backend);
      if (index + 1 < candidates.length && typeof replaceCanvas === "function") {
        // A failed WebGPU surface creation can already have claimed the
        // HTMLCanvasElement's context type. A fresh canvas is required before
        // asking wgpu for a WebGL2 surface.
        activeCanvas = replaceCanvas();
      }
    }
  }
  throw lastError ?? new Error("No supported graphics backend is available");
}

export async function createRuntimePlayer(
  module,
  canvas,
  replaceCanvas,
  preference = state.backendPreference,
  pageState = state,
  availableBackends = null,
  webgpuTimeoutMs = WEBGPU_INIT_TIMEOUT_MS,
) {
  installBackendLossBridge();
  if (pageState.selectedBackend && !pageState.backendLost) {
    try {
      const lossCount = pageState.backendLossCount ?? 0;
      const player = await createPlayerForMode(module, pageState.selectedBackend, canvas, pageState);
      if (pageState.selectedBackend === "webgpu" && (pageState.backendLossCount ?? 0) !== lossCount) {
        player?.free?.();
        throw new Error("WebGPU device was lost during initialization");
      }
      return { player, backend: pageState.selectedBackend, generation: pageState.backendGeneration };
    } catch (error) {
      throw backendError(error, pageState.selectedBackend);
    }
  }

  if (!pageState.backendSelection) {
    pageState.backendSelection = chooseBackend(
      module, canvas, replaceCanvas, preference, pageState, availableBackends, webgpuTimeoutMs,
    )
      .finally(() => { pageState.backendSelection = null; });
  }
  const selected = await pageState.backendSelection;
  if (selected.canvas === canvas || selected.owner === replaceCanvas) return selected;
  const player = await createPlayerForMode(module, selected.backend, canvas, pageState);
  return { player, backend: selected.backend, generation: selected.generation };
}

function registerRuntimePlayer(player) {
  state.players.add(player);
  const canvas = player._canvas;
  const onContextLost = (event) => {
    event.preventDefault();
    player._handleBackendLost?.({
      backend: "webgl2",
      generation: state.backendGeneration,
      reason: "webglcontextlost",
      message: "The WebGL2 context was lost",
      local: true,
    });
  };
  if (state.selectedBackend === "webgl2") canvas?.addEventListener?.("webglcontextlost", onContextLost);
  return () => {
    state.players.delete(player);
    canvas?.removeEventListener?.("webglcontextlost", onContextLost);
  };
}

function validateManifest(manifest) {
  if (!manifest || manifest.schema_version !== 1) {
    throw playerError(new Error(`unsupported Animatix runtime manifest schema ${manifest?.schema_version}`), "version");
  }
  if (typeof manifest.build_id !== "string" || !manifest.build_id) {
    throw playerError(new Error("runtime manifest has no build_id"), "version");
  }
  if (!manifest.entry || typeof manifest.entry !== "string") {
    throw playerError(new Error("runtime manifest has no entry module"), "version");
  }
  if (!manifest.files || typeof manifest.files !== "object") {
    throw playerError(new Error("runtime manifest has no files table"), "version");
  }
  if (manifest.render_backends !== undefined) {
    const backends = JSON.stringify(manifest.render_backends);
    if (!['["webgpu"]', '["webgpu","webgl2"]'].includes(backends)) {
      throw playerError(new Error("runtime manifest has an invalid render backend inventory"), "version");
    }
  }
  return manifest;
}

export async function loadRuntime() {
  if (!state.backendConfigured && typeof globalThis.location?.search === "string") {
    // Preserve the opt-in WebGL2 query used by the original trial while the
    // supported page-level configuration is rolled out.
    if (new URLSearchParams(globalThis.location.search).get("amx-backend") === "webgl2") {
      state.backendPreference = "webgl2";
    }
  }
  state.manifestUrl ??= new URL("./runtime-manifest.json", import.meta.url).href;
  state.started = true;
  const manifestUrl = state.manifestUrl;
  const root = new URL("./", manifestUrl).href;
  let pending = state.promise;
  if (!pending) {
    pending = (async () => {
      setRuntimeLoadStage("manifest");
      let manifestPromise = manifestPromises.get(manifestUrl);
      if (!manifestPromise) {
        manifestPromise = checkedFetch(manifestUrl, "runtime manifest")
          .then((response) => response.json())
          .then(validateManifest)
          .catch((error) => {
            manifestPromises.delete(manifestUrl);
            throw error;
          });
        manifestPromises.set(manifestUrl, manifestPromise);
      }
      const manifest = await manifestPromise;
      const entry = new URL(manifest.entry, manifestUrl).href;
      setRuntimeLoadStage("entry-script");
      let module;
      try {
        module = await import(entry);
      } catch (error) { throw playerError(error, "resource"); }
      const wasmDescriptor = manifest.files?.[manifest.wasm];
      if (!wasmDescriptor?.url) {
        throw playerError(new Error(`runtime manifest has no file '${manifest.wasm}'`), "version");
      }
      const wasmUrl = new URL(wasmDescriptor.gzip_url ?? wasmDescriptor.url, manifestUrl).href;
      setRuntimeLoadStage("base-wasm-fetch");
      const wasmResponse = await checkedFetch(wasmUrl, "runtime wasm");
      setRuntimeLoadStage("base-wasm-compile");
      let compiled;
      if (typeof WebAssembly.compileStreaming === "function") {
        try {
          const decoded = await decodedWasmResponse(wasmResponse);
          compiled = await WebAssembly.compileStreaming(decoded);
        } catch (error) {
          if (error?.kind === "capability") throw error;
          try {
            compiled = await compileWasmBuffered(wasmUrl);
          } catch (fallbackError) {
            if (fallbackError?.kind === "capability") throw fallbackError;
            const detail = fallbackError?.message || fallbackError?.cause?.message || String(fallbackError);
            throw playerError(new Error(`runtime wasm compile failed: ${detail}`), "resource");
          }
        }
      } else {
        try {
          await wasmResponse.body?.cancel?.().catch(() => {});
          compiled = await compileWasmBuffered(wasmUrl);
        } catch (error) {
          if (error?.kind === "capability") throw error;
          const detail = error?.message || error?.cause?.message || String(error);
          throw playerError(new Error(`runtime wasm compile failed: ${detail}`), "resource");
        }
      }
      setRuntimeLoadStage("base-wasm-init");
      await module.default({ module_or_path: compiled });
      const runtimeBuildId = module.runtime_build_id?.();
      if (runtimeBuildId !== undefined && String(runtimeBuildId) !== manifest.build_id) {
        throw playerError(new Error(
          `runtime build mismatch (manifest ${manifest.build_id}, wasm ${runtimeBuildId})`,
        ), "version");
      }
      installBackendLossBridge();
      setRuntimeLoadStage("ready");
      return {
        root,
        manifest,
        module,
        backendPreference: () => state.backendPreference,
        backend: runtimeBackend,
        backendGeneration: runtimeBackendGeneration,
        createPlayer: async (canvas, replaceCanvas) => {
          const selected = await createRuntimePlayer(
            module, canvas, replaceCanvas, state.backendPreference, state, manifest.render_backends ?? null,
          );
          return selected.player;
        },
        registerPlayer: registerRuntimePlayer,
        recoverBackend: async () => {
          if (!state.backendLost) return state.selectedBackend;
          // The next createPlayer call negotiates once and shares its result
          // among every embed recovering from this loss.
          return null;
        },
        initEngine: async () => {
          try {
            await initializeBackendOnce(module, "webgpu", state);
          } catch (error) {
            throw playerError(error, "capability");
          }
        },
      };
    })().catch((error) => {
      state.promise = null;
      setRuntimeLoadStage(`error:${state.loadStage}`);
      throw playerError(error, "version");
    });
    state.promise = pending;
  }
  return pending;
}

async function compileWasmBuffered(url) {
  const response = await checkedFetch(url, "runtime wasm");
  const raw = new Uint8Array(await response.arrayBuffer());
  let bytes = raw;
  if (raw.length >= 2 && raw[0] === 0x1f && raw[1] === 0x8b) {
    if (typeof DecompressionStream !== "function") {
      throw playerError(new Error("gzip Wasm decoding is unavailable"), "capability");
    }
    const stream = new Blob([raw]).stream().pipeThrough(new DecompressionStream("gzip"));
    bytes = new Uint8Array(await new Response(stream).arrayBuffer());
  }
  return WebAssembly.compile(bytes);
}

export async function decodedWasmResponse(response) {
  const reader = response.body.getReader();
  const first = await reader.read();
  let prefix = first.value || new Uint8Array();
  let done = first.done;
  while (prefix.length < 2 && !done) {
    const next = await reader.read();
    if (next.done) {
      done = true;
      break;
    }
    const merged = new Uint8Array(prefix.length + next.value.length);
    merged.set(prefix);
    merged.set(next.value, prefix.length);
    prefix = merged;
  }
  const stream = new ReadableStream({
    start(controller) {
      if (prefix.length) controller.enqueue(prefix);
      if (done) controller.close();
    },
    async pull(controller) {
      const next = await reader.read();
      if (next.done) controller.close();
      else controller.enqueue(next.value);
    },
    cancel(reason) { return reader.cancel(reason); },
  });
  let body = stream;
  if (prefix.length >= 2 && prefix[0] === 0x1f && prefix[1] === 0x8b) {
    if (typeof DecompressionStream !== "function") {
      await reader.cancel().catch(() => {});
      throw playerError(new Error("gzip Wasm decoding is unavailable"), "capability");
    }
    body = stream.pipeThrough(new DecompressionStream("gzip"));
  }
  return new Response(body, { headers: { "Content-Type": "application/wasm" } });
}

function sharedFont(key, signal, load) {
  if (signal?.aborted) return Promise.reject(new DOMException("Operation cancelled", "AbortError"));
  let entry = FONT_BYTES.get(key);
  if (!entry) {
    const controller = new AbortController();
    entry = { controller, consumers: 0, settled: false, promise: null };
    const current = entry;
    entry.promise = load(controller.signal).then(bytes => {
      current.settled = true;
      current.byteLength = bytes?.byteLength ?? 0;
      return bytes;
    }, error => {
      current.settled = true;
      if (FONT_BYTES.get(key) === current) FONT_BYTES.delete(key);
      throw error;
    });
    cacheFont(key, entry);
  }
  const current = entry;
  current.consumers += 1;
  return new Promise((resolve, reject) => {
    let done = false;
    function finish(error, bytes) {
      if (done) return;
      done = true;
      signal?.removeEventListener("abort", cancel);
      current.consumers -= 1;
      if (!current.settled && current.consumers === 0) {
        if (FONT_BYTES.get(key) === current) FONT_BYTES.delete(key);
        current.controller.abort();
      }
      if (error) reject(error); else resolve(bytes);
    }
    function cancel() { finish(new DOMException("Operation cancelled", "AbortError")); }
    signal?.addEventListener("abort", cancel, { once: true });
    current.promise.then(bytes => finish(null, bytes), error => finish(error));
    if (signal?.aborted) cancel();
  });
}

export async function fetchFontFace(runtime, face, signal) {
  const id = face.id;
  if (!id || typeof face.url !== "string") throw playerError(new Error("invalid font face in runtime manifest"), "version");
  const manifestUrl = state.manifestUrl || new URL("runtime-manifest.json", runtime.root);
  const descriptor = runtime.manifest.files?.[face.url];
  let url;
  try { url = new URL(descriptor?.url ?? face.url, manifestUrl).href; } catch (error) { throw playerError(error, "version"); }
  return sharedFont(`${runtime.manifest.build_id}:${id}`, signal, async sharedSignal => {
    const response = await checkedFetch(url, `font '${id}'`, sharedSignal);
    let buffer;
    try { buffer = await response.arrayBuffer(); } catch (error) { throw playerError(error, "resource"); }
    const raw = new Uint8Array(buffer);
    let bytes;
    if (raw.length < 2 || raw[0] !== 0x1f || raw[1] !== 0x8b) {
      bytes = raw;
    } else {
      if (typeof DecompressionStream !== "function") throw playerError(new Error("gzip font decoding is unavailable"), "capability");
      try {
        const stream = new Blob([raw]).stream().pipeThrough(new DecompressionStream("gzip"));
        bytes = new Uint8Array(await new Response(stream).arrayBuffer());
      } catch (error) {
        throw playerError(error, "resource");
      }
    }
    if (face.size_bytes !== undefined && bytes.byteLength !== face.size_bytes) throw playerError(new Error(`font '${id}' size mismatch: expected ${face.size_bytes}, got ${bytes.byteLength}`), "version");
    return bytes;
  });
}

export async function fetchOverlayFont(runtime, url, signal) {
  const validate = runtime?.module?.validate_overlay_font;
  if (typeof validate !== "function") {
    throw playerError(new Error("runtime does not support custom font validation"), "capability");
  }
  return sharedFont(`overlay:${url}`, signal, async sharedSignal => {
    const response = await checkedFetch(url, "custom font", sharedSignal);
    let bytes;
    try {
      bytes = new Uint8Array(await response.arrayBuffer());
    } catch (error) {
      throw playerError(error, "resource");
    }
    try {
      validate.call(runtime.module, bytes);
    } catch (error) {
      throw playerError(new Error(`custom font validation failed: ${error?.message ?? error}`), "resource");
    }
    return bytes;
  });
}

export async function fetchPreparedAssets(runtime, assets, signal, videos = new Map(), keepSourceBytes = false) {
  // A failed sibling must also stop media requests that have yet to finish.
  const pendingVideoLoads = new AbortController();
  const cancelVideoLoads = () => pendingVideoLoads.abort();
  if (signal?.aborted) cancelVideoLoads();
  else signal?.addEventListener("abort", cancelVideoLoads, { once: true });
  try {
    return await Promise.all((assets ?? []).map(async (asset) => {
      if (!asset?.id || typeof asset.url !== "string" || typeof asset.kind !== "string") {
        throw playerError(new Error("invalid prepared asset descriptor"), "resource");
      }
      const url = new URL(asset.url, runtime.root).href;
      if (asset.kind === "video") {
        const video = await loadVideo(url, pendingVideoLoads.signal);
        if (pendingVideoLoads.signal.aborted) {
          video.release();
          throw new DOMException("Operation cancelled", "AbortError");
        }
        videos.set(asset.id, video);
        return { id: asset.id, payload: video.metadata };
      }
      const response = await fetch(url, { signal });
      if (!response.ok) throw new Error(`asset '${asset.id}' HTTP ${response.status}: ${url}`);
      const textual = asset.kind === "text" || asset.kind === "source-text" || asset.kind === "svg";
      if (textual && !keepSourceBytes) return { id: asset.id, payload: await response.text() };
      const bytes = new Uint8Array(await response.arrayBuffer());
      return textual
        ? { id: asset.id, payload: new TextDecoder().decode(bytes), bytes }
        : { id: asset.id, payload: bytes };
    }));
  } catch (error) {
    cancelVideoLoads();
    throw playerError(error, "resource");
  } finally {
    signal?.removeEventListener("abort", cancelVideoLoads);
  }
}

export async function fetchSource(url, signal) {
  let response;
  try { response = await fetch(url, { signal }); } catch (error) { throw playerError(error, "resource"); }
  if (!response.ok) throw playerError(new Error(`HTTP ${response.status}: ${url}`), "resource");
  try { return await response.text(); } catch (error) { throw playerError(error, "resource"); }
}

export async function fetchModule(url, signal) {
  let response;
  try { response = await fetch(url, { signal }); } catch (error) { throw playerError(error, "resource"); }
  if (!response.ok) throw playerError(new Error(`HTTP ${response.status}: ${url}`), "resource");
  try { return await response.text(); } catch (error) { throw playerError(error, "resource"); }
}


/** Fetch only missing explicit scene modules. There is no implicit SDK library.
 * The caller retains source-map keys; URLs resolve against the authored scene.
 * Commit the batch only after it succeeds and still owns its cancellation token.
 */
export async function fetchMissingModules(paths, sourceUrl, modules, signal) {
  const cancelled = () => {
    if (signal?.aborted) throw new DOMException("Operation cancelled", "AbortError");
  };
  cancelled();
  const pending = [...new Set(paths)].filter(path => !modules.has(path));
  const entries = await Promise.all(pending.map(async path => [
    path, await fetchModule(new URL(path, sourceUrl).href, signal),
  ]));
  cancelled();
  for (const [path, source] of entries) modules.set(path, source);
}


function cacheFont(key, promise) {
  if (FONT_BYTES.size >= 64) FONT_BYTES.delete(FONT_BYTES.keys().next().value);
  FONT_BYTES.set(key, promise);
}
