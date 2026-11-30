import { buildDiagnosticError, cancellationError, mergeSourceDiagnostics, playerError } from "./errors.js";
import { fetchMissingModules, loadRuntime } from "./runtime.js";

// Close the source graph once, using the same Wasm preparation and import
// protocol for live players and CPU-only editor checks. No renderer or fonts.
export async function prepareSourceGraph(module, source, sourceUrl, vars, signal, {
  initialModules, previousModules, diagnostics = false,
} = {}) {
  const modules = new Map(initialModules ?? []);
  let prepared;
  let analysis;
  for (let round = 0; round < 32; round += 1) {
    if (signal?.aborted) throw cancellationError();
    try {
      prepared = module.prepare_source(source, Object.fromEntries(modules), vars, sourceUrl);
    } catch (error) {
      throw playerError(error, "build");
    }
    try {
      analysis = prepared.analysis();
    } catch (error) {
      prepared.free?.();
      throw playerError(error, "build");
    }
    const missing = analysis.missing_imports ?? [];
    if (!missing.length) break;
    const pending = missing.filter((path) => !modules.has(path));
    if (!pending.length) {
      prepared.free?.();
      throw playerError(new Error(`import analysis did not close: ${pending.join(", ") || missing.join(", ")}`), "build");
    }
    try {
      await fetchMissingModules(pending, sourceUrl, modules, signal);
    } catch (error) {
      prepared.free?.();
      throw playerError(error, "resource");
    }
    prepared.free?.();
    prepared = null;
  }
  if (!prepared || analysis?.missing_imports?.length) {
    prepared?.free?.();
    throw playerError(new Error("import graph exceeded the 32-module preparation limit"), "build");
  }
  let editorDiagnostics = [];
  if (diagnostics) {
    // The last successful snapshot can provide imports while the draft
    // contains a parse error; it must never substitute for actual fetches.
    const knownModules = Object.fromEntries([...(previousModules ?? []), ...modules]);
    try {
      editorDiagnostics = module.editor_diagnostics(source, knownModules);
    } catch (error) {
      prepared.free?.();
      throw playerError(error, "build");
    }
  }
  if (!analysis.ok) {
    const error = buildDiagnosticError(mergeSourceDiagnostics(analysis.diagnostics, editorDiagnostics), "source analysis failed");
    prepared.free?.();
    throw playerError(error, "resource");
  }
  return {prepared, analysis, editorDiagnostics, modules, vars};
}

export function snapshotSourceProject(module, source, bundle, relocatedEntry) {
  const prepared = module.prepare_source(
    source, Object.fromEntries(bundle.modules), bundle.vars, relocatedEntry,
  );
  try {
    const relocated = prepared.analysis();
    if (!relocated.ok || relocated.missing_imports?.length) return null;
    const payloads = new Map((bundle.assets ?? []).map(asset => [asset.id, asset.bytes ?? asset.payload]));
    return {
      modules: [...bundle.modules],
      assets: (bundle.analysis.assets ?? []).map(({id, url, kind}) => {
        const payload = payloads.get(id);
        const data = payload instanceof Uint8Array
          ? {byteLength: payload.byteLength, copyBytes: () => payload.slice()} : undefined;
        return {url, kind, data};
      }),
      relocatedAssets: (relocated.assets ?? []).map(({url, kind}) => ({url, kind})),
    };
  } finally {
    prepared.free?.();
  }
}

/// Check a draft without starting a player. ZIP export downloads the exact
/// authored dependency bytes later, through the existing bounded packager.
export async function checkSourceProject(source, sourceUrl, signal, previousModules) {
  const {module} = await loadRuntime();
  return inspectSourceProject(module, source, sourceUrl, signal, previousModules);
}

export async function inspectSourceProject(module, source, sourceUrl, signal, previousModules) {
  const graph = await prepareSourceGraph(module, source, sourceUrl, {}, signal, {
    diagnostics: true, previousModules,
  });
  const {prepared, ...bundle} = graph;
  prepared.free?.();
  return {
    diagnostics: mergeSourceDiagnostics(bundle.analysis.diagnostics, bundle.editorDiagnostics),
    dependencies: {modules: [...bundle.modules.keys()], assets: (bundle.analysis.assets ?? []).map(asset => asset.url)},
    modules: bundle.modules,
    project: relocatedEntry => snapshotSourceProject(module, source, bundle, relocatedEntry),
  };
}
