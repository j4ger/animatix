// Stateless backend negotiation, manifest validation, and Wasm streaming helpers
// shared by runtime.js without holding module-level mutable state.
import { playerError } from "./errors.js";

export const WEBGPU_INIT_TIMEOUT_MS = 2_000;
const WEBGPU_FALLBACK_STORAGE_KEY = "animatix.webgpu.fallback";
const WEBGPU_FALLBACK_TTL_MS = 5 * 60 * 1000;

export function readWebgpuFallback() {
  try {
    const raw = globalThis.sessionStorage?.getItem(WEBGPU_FALLBACK_STORAGE_KEY);
    if (!raw) return false;
    if (raw === "1") return true;
    const timestamp = Number(raw);
    if (!Number.isFinite(timestamp) || Date.now() - timestamp > WEBGPU_FALLBACK_TTL_MS) {
      globalThis.sessionStorage?.removeItem(WEBGPU_FALLBACK_STORAGE_KEY);
      return false;
    }
    return true;
  } catch {
    return false;
  }
}

function writeWebgpuFallback() {
  try {
    globalThis.sessionStorage?.setItem(WEBGPU_FALLBACK_STORAGE_KEY, String(Date.now()));
  } catch {
    // Ignore storage access errors in restricted contexts.
  }
}

export function checkedFetch(url, kind = "bytes", signal) {
  // Cache decoded font promises and the runtime instance, never an unread
  // Response: Response.clone() would retain an unconsumed tee for every file.
  return fetch(url, { signal }).then(response => {
    if (!response.ok) throw playerError(new Error(`${kind} HTTP ${response.status}: ${url}`), "resource");
    return response;
  }).catch(error => { throw playerError(error, "resource"); });
}

export function backendCandidates(preference, availableBackends) {
  const requested = preference === "auto" ? ["webgpu", "webgl2"] : [preference];
  return availableBackends ? requested.filter((backend) => availableBackends.includes(backend)) : requested;
}

export function playerFactory(module, backend) {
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

export async function initializeBackend(module, backend) {
  if (backend === "webgpu") {
    if (typeof module.init_engine === "function") await module.init_engine();
    else if (typeof module.create_player !== "function" && typeof module.create_player_for_backend !== "function") {
      throw new Error("This SDK does not expose WebGPU initialization");
    }
  } else if (typeof module.create_player_for_backend !== "function" && typeof module.create_webgl_player !== "function") {
    throw new Error("This SDK was built without the WebGL2 renderer");
  }
}

export function backendError(error, backend) {
  const wrapped = error instanceof Error ? error : new Error(String(error));
  wrapped.kind ??= "capability";
  wrapped.backend ??= backend;
  return wrapped;
}

export async function initializeBackendOnce(module, backend, pageState) {
  if (backend !== "webgpu") return initializeBackend(module, backend);
  if (pageState.webgpuInitialized) return;
  if (!pageState.webgpuInitPromise) {
    const abortEpoch = pageState.webgpuFallbackEpoch ?? 0;
    pageState.webgpuInitPromise = initializeBackend(module, backend)
      .then(() => {
        if ((pageState.webgpuFallbackEpoch ?? 0) === abortEpoch) {
          pageState.webgpuInitialized = true;
        }
      })
      .finally(() => { pageState.webgpuInitPromise = null; });
  }
  return pageState.webgpuInitPromise;
}

export async function createPlayerForMode(module, backend, canvas, pageState) {
  // WebGPU initialization is page shared and single-flight; WebGL2 creation is
  // canvas-specific, so its wasm factory initializes the per-canvas device.
  await initializeBackendOnce(module, backend, pageState);
  return playerFactory(module, backend)(canvas);
}

export function raceBackendTimeout(promise, timeoutMs, message) {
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

export async function chooseBackend(
  module,
  canvas,
  replaceCanvas,
  preference,
  pageState,
  availableBackends,
  webgpuTimeoutMs = WEBGPU_INIT_TIMEOUT_MS,
) {
  const allCandidates = backendCandidates(preference, availableBackends);
  if (allCandidates.length === 0) {
    throw new Error(`This SDK was built without the requested ${preference} renderer`);
  }
  const candidates = preference === "auto" && allCandidates.includes("webgl2") && readWebgpuFallback()
    ? allCandidates.filter((backend) => backend !== "webgpu")
    : allCandidates;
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
      if (backend === "webgpu" && index + 1 < candidates.length) {
        pageState.webgpuFallbackEpoch = (pageState.webgpuFallbackEpoch ?? 0) + 1;
        pageState.webgpuInitPromise = null;
        writeWebgpuFallback();
      }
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

export function validateManifest(manifest) {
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

export async function compileWasmResponse(response) {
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

export async function compileWasmBuffered(url) {
  const response = await checkedFetch(url, "runtime wasm");
  return compileWasmResponse(response);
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
