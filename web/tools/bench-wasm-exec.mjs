#!/usr/bin/env node
// Host-side WASM execution timing micro-benchmark runner for `animatix_web.wasm`
// built with `--features wasm-bench`.
//
// Stubs unreferenced `wasm-bindgen` (`wbg`) imports dynamically so the exact
// compiled `wasm32-unknown-unknown` cdylib (before or after `wasm-opt -Oz/-O2/-O3`)
// executes pure-Rust build & frame-evaluation loops inside V8 SIMD128.

import { readFileSync } from 'node:fs';
import { performance } from 'node:perf_hooks';

const FIXTURES = [
  { id: 0, name: 'bar_chart_race', buildRuns: 5, frames: 60, evalPasses: 5 },
  { id: 1, name: 'falloff_duplicator', buildRuns: 3, frames: 40, evalPasses: 3 },
  { id: 2, name: 'plain_rects_1000', buildRuns: 3, frames: 40, evalPasses: 3 },
];

function median(values) {
  const sorted = [...values].sort((a, b) => a - b);
  const mid = Math.floor(sorted.length / 2);
  return sorted.length % 2 === 1
    ? sorted[mid]
    : (sorted[mid - 1] + sorted[mid]) * 0.5;
}

function buildStubImports(mod) {
  const imports = {};
  for (const entry of WebAssembly.Module.imports(mod)) {
    imports[entry.module] ??= {};
    if (entry.kind === 'function') {
      imports[entry.module][entry.name] = () => {
        throw new Error(`Unexpected host import call during pure WASM bench: ${entry.module}.${entry.name}`);
      };
    } else if (entry.kind === 'global') {
      imports[entry.module][entry.name] = new WebAssembly.Global({ value: 'i32', mutable: false }, 0);
    } else if (entry.kind === 'memory') {
      imports[entry.module][entry.name] = new WebAssembly.Memory({ initial: 32 });
    } else if (entry.kind === 'table') {
      imports[entry.module][entry.name] = new WebAssembly.Table({ initial: 1, element: 'externref' });
    }
  }
  return imports;
}

async function runBench(wasmPath, jsonMode) {
  const bytes = readFileSync(wasmPath);
  const mod = new WebAssembly.Module(bytes);
  const instance = new WebAssembly.Instance(mod, buildStubImports(mod));
  const { animatix_wasm_bench_build, animatix_wasm_bench_eval } = instance.exports;

  if (typeof animatix_wasm_bench_build !== 'function' || typeof animatix_wasm_bench_eval !== 'function') {
    throw new Error(
      `${wasmPath} does not export animatix_wasm_bench_build/eval (build with --features wasm-bench)`,
    );
  }

  const results = {};
  for (const fx of FIXTURES) {
    // Warmup build + eval
    const entities = animatix_wasm_bench_build(fx.id);
    if (!(entities > 0)) {
      throw new Error(`Fixture ${fx.name} failed to build inside WASM (code ${entities})`);
    }
    const warmChecksum = animatix_wasm_bench_eval(fx.id, 4);
    if (!(warmChecksum > 0)) {
      throw new Error(`Fixture ${fx.name} failed warmup eval inside WASM (code ${warmChecksum})`);
    }

    const buildSamplesMs = [];
    for (let i = 0; i < fx.buildRuns; i += 1) {
      const t0 = performance.now();
      const count = animatix_wasm_bench_build(fx.id);
      buildSamplesMs.push(performance.now() - t0);
      if (count !== entities) {
        throw new Error(`Entity count drift on ${fx.name}: ${count} vs ${entities}`);
      }
    }

    const evalSamplesUs = [];
    let checksum = 0;
    for (let p = 0; p < fx.evalPasses; p += 1) {
      const t0 = performance.now();
      checksum = animatix_wasm_bench_eval(fx.id, fx.frames);
      const elapsedUs = ((performance.now() - t0) * 1000.0) / fx.frames;
      evalSamplesUs.push(elapsedUs);
    }

    results[fx.name] = {
      entities,
      build_ms_p50: Number(median(buildSamplesMs).toFixed(2)),
      eval_us_p50: Number(median(evalSamplesUs).toFixed(2)),
      checksum: Number(checksum.toFixed(3)),
    };
  }

  if (jsonMode) {
    process.stdout.write(`${JSON.stringify(results)}\n`);
  } else {
    for (const [name, r] of Object.entries(results)) {
      process.stdout.write(
        `  ${name.padEnd(20)} ents=${String(r.entities).padStart(4)}  build_p50=${String(r.build_ms_p50).padStart(7)} ms  eval_p50=${String(r.eval_us_p50).padStart(7)} us/f  sum=${r.checksum}\n`,
      );
    }
  }
}

const args = process.argv.slice(2);
const jsonMode = args.includes('--json');
const wasmPath = args.find((a) => !a.startsWith('--'));
if (!wasmPath) {
  process.stderr.write('usage: node web/tools/bench-wasm-exec.mjs [--json] <path/to/animatix_web.wasm>\n');
  process.exit(2);
}

runBench(wasmPath, jsonMode).catch((err) => {
  process.stderr.write(`error: ${err.message}\n`);
  process.exit(1);
});
