import { initSync, activate_capabilities } from './animatix_web.js';

const manifest = __SPLIT_MANIFEST__;
const chunks = new Map(manifest.chunks.map(chunk => [chunk.id, chunk]));
const pending = new Map();
const shared = {};
const errorMessage = err => err?.message || err?.cause?.message || String(err);

async function loadWasmBytes(file) {
  const response = await fetch(new URL(`${file}.gz`, import.meta.url));
  if (!response.ok) throw new Error(`capability HTTP ${response.status}: ${file}`);
  let raw;
  try {
    raw = new Uint8Array(await response.arrayBuffer());
  } catch (err) {
    throw new Error(`capability download failed (${file}): ${errorMessage(err)}`);
  }
  if (raw.length >= 2 && raw[0] === 0x1f && raw[1] === 0x8b) {
    if (typeof DecompressionStream !== 'function') {
      throw new Error(`gzip capability decoding is unavailable: ${file}`);
    }
    try {
      const stream = new Blob([raw]).stream().pipeThrough(new DecompressionStream('gzip'));
      return new Uint8Array(await new Response(stream).arrayBuffer());
    } catch (err) {
      throw new Error(`capability compile failed (${file}): ${errorMessage(err)}`);
    }
  }
  return raw;
}

function load(id) {
  if (!pending.has(id)) {
    const chunk = chunks.get(id);
    if (!chunk) return Promise.reject(new Error(`unknown capability chunk: ${id}`));
    pending.set(id, (async () => {
      await Promise.all(chunk.dependencies.map(load));
      const base = initSync();
      const imports = { env: { memory: base.memory }, __wasm_split: { ...base, ...shared } };
      const bytes = await loadWasmBytes(chunk.file);
      let compiled;
      try {
        compiled = await WebAssembly.compile(bytes);
      } catch (err) {
        throw new Error(`capability compile failed (${chunk.file}): ${errorMessage(err)}`);
      }
      const instance = await WebAssembly.instantiate(compiled, imports);
      Object.assign(shared, instance.exports);
    })().catch(error => { pending.delete(id); throw error; }));
  }
  return pending.get(id);
}

function callbackLoader(id) {
  return async (index, data) => {
    const base = initSync();
    try {
      await load(id);
      if (index !== undefined) base.__indirect_function_table.get(index)(data, true);
    } catch (error) {
      if (index !== undefined) base.__indirect_function_table.get(index)(data, false);
      throw error;
    }
  };
}

export async function ensure_capabilities(required) {
  if (!Number.isInteger(required) || required < 0 || (required & ~14) !== 0) {
    throw new Error(`unsupported capability mask: ${required}`);
  }
  const needed = Object.entries(manifest.capabilities)
    .filter(([, cap]) => (required & cap.mask) !== 0)
    .map(([id]) => load(id));
  // Never start a Rust once-cell loader until every network request succeeded;
  // a transient HTTP failure therefore remains retryable on the same page.
  await Promise.all(needed);
  await activate_capabilities(required);
}
