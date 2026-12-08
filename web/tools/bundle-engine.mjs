import { renameSync, rmSync } from 'node:fs';
import { join } from 'node:path';
import * as esbuild from 'esbuild';

// Bundle animatix_web.js and __wasm_split.js into one ESM module. Keeping
// the output at the SDK root makes import.meta.url in wasm-bindgen glue
// continue to resolve the adjacent Wasm.
export async function bundleEngine(directory) {
  const output = join(directory, '.animatix-sdk-entry.bundle.mjs');
  const entry = join(directory, 'animatix_web.js');
  try {
    await esbuild.build({
      entryPoints: [entry], outfile: output, bundle: true, format: 'esm',
      platform: 'browser', target: 'es2022', sourcemap: false, metafile: true,
      minify: true, legalComments: 'eof',
    });
    renameSync(output, entry);
  } finally {
    rmSync(output, { force: true });
  }
}
