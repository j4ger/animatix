import { AMX_EVENTS } from "./events.js";

export function isGraphicsBackendError(message) {
  return /no WebGPU adapter|no suitable graphics adapter|webgpu.*not.*support|WebGL2 canvas:|no supported graphics backend/i.test(message);
}

const KINDS = new Set(["resource", "capability", "version", "build", "cancel"]);

export function playerError(error, fallbackKind = "resource") {
  const kind = error?.name === "AbortError" ? "cancel"
    : (KINDS.has(error?.kind) ? error.kind : (KINDS.has(fallbackKind) ? fallbackKind : "resource"));
  let result = error;
  if (!(result instanceof Error)) result = new Error(String(error ?? "unknown player error"));
  try {
    result.kind = kind;
  } catch {
    const wrapped = new Error(result.message, { cause: result });
    wrapped.kind = kind;
    if (result.name === "AbortError") wrapped.name = "AbortError";
    result = wrapped;
  }
  if (result.diagnostics !== undefined && !Array.isArray(result.diagnostics)) {
    delete result.diagnostics;
  }
  return result;
}

export function buildDiagnosticError(diagnostics, fallback = "build failed") {
  const primary = diagnostics?.find((item) => item.severity === "error");
  let message = primary?.message ?? fallback;
  if (primary?.file && primary.message != null) {
    const line = primary.line ? `:${primary.line}` : "";
    const column = line && primary.column ? `:${primary.column}` : "";
    message = `${primary.file}${line}${column}: ${message}`;
  }
  const error = new Error(message);
  error.kind = "build";
  error.diagnostics = diagnostics ?? [];
  return error;
}

export function playerErrorDetail(src, error, fallbackKind = "resource") {
  const normalized = playerError(error, fallbackKind);
  const detail = {
    src: src ?? null,
    kind: normalized.kind,
    message: normalized.message,
    error: normalized,
  };
  if (Array.isArray(normalized.diagnostics)) detail.diagnostics = normalized.diagnostics;
  return detail;
}

export function dispatchPlayerError(target, src, error, fallbackKind = "resource") {
  const normalized = playerError(error, fallbackKind);
  if (normalized.kind === "cancel") return null;
  const event = new CustomEvent(AMX_EVENTS.ERROR, {
    bubbles: true,
    detail: playerErrorDetail(src, normalized, fallbackKind),
  });
  target.dispatchEvent(event);
  return event;
}

export function cancellationError(message = "Operation cancelled", cause) {
  const error = new DOMException(message, "AbortError");
  error.kind = "cancel";
  if (cause !== undefined) error.cause = cause;
  return error;
}

/// Prefer compiler diagnostics where the editor and build identify the same issue.
export function mergeSourceDiagnostics(build = [], editor = []) {
  const sourceKey = ({code, file, line, column, subject, message}) =>
    JSON.stringify([code, file ?? null, line, column, subject ?? message]);
  const compilerKeys = new Set(build.map(sourceKey));
  const seen = new Set();
  const at = ({line, column}) => `${line}:${column}`;
  const coveredParse = new Set(build.filter(item => item.phase === "parse" && !item.file).map(at));
  const extra = editor.filter(item => !compilerKeys.has(sourceKey(item)) &&
    (item.phase !== "parse" || !coveredParse.has(at(item))));
  return [...build, ...extra]
    .filter(item => {
      const prev = item.previous_declaration;
      const id = JSON.stringify([sourceKey(item), item.scene, prev?.file, prev?.line,
        prev?.column, prev?.end_line, prev?.end_column]);
      if (seen.has(id)) return false;
      seen.add(id);
      return true;
    });
}
