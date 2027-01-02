// Shared loader for the single unified Animatix Wasm runtime with on-demand
// external fonts. The runtime module is page scoped; player instances remain element scoped.
import { AMX_EVENTS } from "./events.js";
import { playerError } from "./errors.js";
import { loadVideo } from "./video.js";
import {
  WEBGPU_INIT_TIMEOUT_MS,
  checkedFetch,
  backendError,
  initializeBackendOnce,
  createPlayerForMode,
  chooseBackend,
  validateManifest,
  compileWasmBuffered,
  compileWasmResponse,
  decodedWasmResponse,
  readWebgpuFallback,
} from "./runtime-backend.js";

export { decodedWasmResponse };

const state = (globalThis[Symbol.for("animatix.sdk.runtime")] ??= {
  manifestUrl: null, started: false, promise: null,
});
// These defaults are added rather than replacing the page-global object: a
// page may have loaded an older embed bundle before a newer one is evaluated.
state.backendPreference ??= "auto";
state.backendConfigured ??= false;
state.wasmTransport ??= "gzip-twin";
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
const WASM_TRANSPORTS = new Set(["gzip-twin", "native"]);
const stageListeners = new Set();

function resolveAllowedUrl(rawUrl, baseUrl, { allowBlob = false, sameOriginAs = null, label = "URL" } = {}) {
  const parsed = new URL(rawUrl, baseUrl);
  const isNodeTestEnv = typeof globalThis.location === "undefined";
  const allowTestScheme = isNodeTestEnv && (parsed.protocol === "file:" || parsed.protocol === "data:");
  const allowed = parsed.protocol === "https:"
    || parsed.protocol === "http:"
    || (allowBlob && parsed.protocol === "blob:")
    || allowTestScheme;
  if (!allowed) {
    throw new TypeError(`${label} must use http: or https: (got ${parsed.protocol})`);
  }
  if (sameOriginAs && !allowTestScheme) {
    const expected = new URL(sameOriginAs);
    if (parsed.origin !== expected.origin) {
      throw new Error(`${label} must stay on the same origin as the runtime manifest`);
    }
  }
  return parsed.href;
}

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

export function configureRuntime(options = {}) {
  if (!options || typeof options !== "object" || Array.isArray(options)) {
    throw new TypeError("configureRuntime expects an options object");
  }
  const hasManifest = Object.hasOwn(options, "manifestUrl");
  const hasBackend = Object.hasOwn(options, "backend");
  const hasWasmTransport = Object.hasOwn(options, "wasmTransport");
  if (!hasManifest && !hasBackend && !hasWasmTransport) {
    throw new TypeError("configureRuntime expects { manifestUrl }, { backend }, and/or { wasmTransport }");
  }
  let url = state.manifestUrl;
  if (hasManifest) {
    if (typeof options.manifestUrl !== "string") throw new TypeError("manifestUrl must be a string");
    url = resolveAllowedUrl(options.manifestUrl, globalThis.document?.baseURI ?? import.meta.url, { label: "manifestUrl" });
  }
  let backend = state.backendPreference;
  if (hasBackend) {
    if (typeof options.backend !== "string" || !BACKENDS.has(options.backend)) {
      throw new TypeError("backend must be 'auto', 'webgpu' or 'webgl2'");
    }
    backend = options.backend;
  }
  let wasmTransport = state.wasmTransport;
  if (hasWasmTransport) {
    if (typeof options.wasmTransport !== "string" || !WASM_TRANSPORTS.has(options.wasmTransport)) {
      throw new TypeError("wasmTransport must be 'gzip-twin' or 'native'");
    }
    wasmTransport = options.wasmTransport;
  }
  if (
    state.started
    && (
      (hasManifest && state.manifestUrl !== url)
      || (hasBackend && backend !== state.backendPreference)
      || (hasWasmTransport && wasmTransport !== state.wasmTransport)
    )
  ) {
    throw new Error("runtime configuration is fixed after loading begins");
  }
  if (hasManifest) state.manifestUrl = url;
  if (hasBackend) {
    state.backendPreference = backend;
    state.backendConfigured = true;
  }
  if (hasWasmTransport) state.wasmTransport = wasmTransport;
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
  if (lost.backend !== "webgpu") return;
  state.selectedBackend = null;
  state.backendSelection = null;
  state.webgpuInitialized = false;
  state.webgpuInitPromise = null;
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
  try {
    const lossCount = pageState.backendLossCount ?? 0;
    const player = await createPlayerForMode(module, selected.backend, canvas, pageState);
    if (selected.backend === "webgpu" && (pageState.backendLossCount ?? 0) !== lossCount) {
      player?.free?.();
      throw new Error("WebGPU device was lost during initialization");
    }
    return { player, backend: selected.backend, generation: selected.generation };
  } catch (error) {
    throw backendError(error, selected.backend);
  }
}

function registerRuntimePlayer(player) {
  state.players.add(player);
  const canvas = player._canvas;
  let handledLocalLoss = false;
  const notifyLocalWebglLoss = (reason, message) => {
    if (handledLocalLoss) return;
    handledLocalLoss = true;
    player._handleBackendLost?.({
      backend: "webgl2",
      generation: state.backendGeneration,
      reason,
      message,
      local: true,
    });
  };
  const onContextLost = (event) => {
    event.preventDefault?.();
    notifyLocalWebglLoss("webglcontextlost", "The WebGL2 context was lost");
  };
  const onDeviceLost = (event) => {
    const detail = event?.detail ?? {};
    notifyLocalWebglLoss(
      detail.reason ?? "device-lost",
      detail.message ?? "The WebGL2 device was lost",
    );
  };
  if (state.selectedBackend === "webgl2") {
    canvas?.addEventListener?.("webglcontextlost", onContextLost);
    canvas?.addEventListener?.(AMX_EVENTS.WEBGL2_DEVICE_LOST, onDeviceLost);
    if (canvas?.__amxWebglLost) {
      queueMicrotask(() => notifyLocalWebglLoss("device-lost", "The WebGL2 device was lost during initialization"));
    }
  }
  return () => {
    state.players.delete(player);
    canvas?.removeEventListener?.("webglcontextlost", onContextLost);
    canvas?.removeEventListener?.(AMX_EVENTS.WEBGL2_DEVICE_LOST, onDeviceLost);
  };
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
      const entry = resolveAllowedUrl(manifest.entry, manifestUrl, { sameOriginAs: manifestUrl, label: "runtime entry" });
      setRuntimeLoadStage("entry-script");
      let module;
      try {
        module = await import(entry);
      } catch (error) { throw playerError(error, "resource"); }
      const wasmDescriptor = manifest.files?.[manifest.wasm];
      if (!wasmDescriptor?.url) {
        throw playerError(new Error(`runtime manifest has no file '${manifest.wasm}'`), "version");
      }
      const wasmPath = state.wasmTransport === "native"
        ? wasmDescriptor.url
        : (wasmDescriptor.gzip_url ?? wasmDescriptor.url);
      const wasmUrl = resolveAllowedUrl(wasmPath, manifestUrl, { sameOriginAs: manifestUrl, label: "runtime wasm" });
      setRuntimeLoadStage("base-wasm-fetch");
      const wasmResponse = await checkedFetch(wasmUrl, "runtime wasm");
      setRuntimeLoadStage("base-wasm-compile");
      let compiled;
      if (typeof WebAssembly.compileStreaming === "function") {
        try {
          const contentType = (wasmResponse.headers?.get?.("content-type") || "").toLowerCase();
          const canCompileDirect = !wasmUrl.endsWith(".gz")
            && (contentType === "application/wasm" || contentType.startsWith("application/wasm;"));
          const compileSource = canCompileDirect
            ? wasmResponse
            : await decodedWasmResponse(wasmResponse);
          compiled = await WebAssembly.compileStreaming(compileSource);
        } catch (error) {
          if (error?.kind === "capability") throw error;
          try {
            const canReuseResponse = !wasmResponse.bodyUsed && !wasmResponse.body?.locked;
            if (!canReuseResponse) {
              await wasmResponse.body?.cancel?.().catch(() => {});
            }
            compiled = canReuseResponse
              ? await compileWasmResponse(wasmResponse)
              : await compileWasmBuffered(wasmUrl);
          } catch (fallbackError) {
            if (fallbackError?.kind === "capability") throw fallbackError;
            const detail = fallbackError?.message || fallbackError?.cause?.message || String(fallbackError);
            throw playerError(new Error(`runtime wasm compile failed: ${detail}`), "resource");
          }
        }
      } else {
        try {
          compiled = await compileWasmResponse(wasmResponse);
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
        warmupWebGpu: () => maybeWarmupWebGpu(manifest, module),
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

function maybeWarmupWebGpu(manifest, module) {
  if (state.backendPreference === "webgl2" || state.selectedBackend === "webgl2") return null;
  if (manifest.render_backends && !manifest.render_backends.includes("webgpu")) return null;
  if (!globalThis.navigator?.gpu) return null;
  if (state.backendPreference === "auto" && readWebgpuFallback()) return null;
  if (state.webgpuInitialized || state.webgpuInitPromise) return state.webgpuInitPromise;
  const promise = initializeBackendOnce(module, "webgpu", state);
  promise.catch(() => {});
  return promise;
}

/** Preload the Wasm runtime and optionally start single-flight WebGPU setup. */
export function warmupRuntime({ initGpu = false } = {}) {
  const promise = loadRuntime();
  if (initGpu) {
    return promise.then(
      (runtime) => {
        runtime.warmupWebGpu?.();
        return runtime;
      },
      () => null,
    );
  }
  return promise.catch(() => null);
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
      const url = resolveAllowedUrl(asset.url, runtime.root, { allowBlob: true, label: `asset '${asset.id}'` });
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
  let resolved;
  try {
    resolved = resolveAllowedUrl(url, globalThis.document?.baseURI ?? import.meta.url, { allowBlob: true, label: "scene src" });
  } catch (error) { throw playerError(error, "resource"); }
  let response;
  try { response = await fetch(resolved, { signal }); } catch (error) { throw playerError(error, "resource"); }
  if (!response.ok) throw playerError(new Error(`HTTP ${response.status}: ${resolved}`), "resource");
  try { return await response.text(); } catch (error) { throw playerError(error, "resource"); }
}

export async function fetchModule(url, signal) {
  let resolved;
  try {
    resolved = resolveAllowedUrl(url, globalThis.document?.baseURI ?? import.meta.url, { allowBlob: true, label: "module URL" });
  } catch (error) { throw playerError(error, "resource"); }
  let response;
  try { response = await fetch(resolved, { signal }); } catch (error) { throw playerError(error, "resource"); }
  if (!response.ok) throw playerError(new Error(`HTTP ${response.status}: ${resolved}`), "resource");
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
