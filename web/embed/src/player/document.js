import { playerLabels } from "./labels.js";
import { releasePreparedBundle } from "./video.js";
import {
  buildDiagnosticError, cancellationError, dispatchPlayerError, mergeSourceDiagnostics, playerError,
} from "./errors.js";
import {
  fetchFontFace, fetchOverlayFont, fetchPreparedAssets, fetchSource,
} from "./runtime.js";
import { prepareSourceGraph, snapshotSourceProject } from "./source-project.js";
import { selectFontFaces } from "./font-selection.js";

// Debounce build-time overrides so slider drags do not repeatedly block on
// synchronous WASM rebuilds.
const VARS_DEBOUNCE_MS = 150;

/// Warn on malformed data-vars and build with the scene's own defaults.
function parseVarsAttribute(raw) {
  if (!raw) return {};
  let parsed;
  try {
    parsed = JSON.parse(raw);
  } catch (err) {
    console.warn(`amx-player: data-vars is not valid JSON (${err.message})`);
    return {};
  }
  if (!parsed || typeof parsed !== "object" || Array.isArray(parsed)) {
    console.warn("amx-player: data-vars must be a JSON object of name -> number|string");
    return {};
  }
  return parsed;
}

/// Reject unsupported scalars here so authors see a console warning instead
/// of an engine tracing warning the browser would drop.
function scalarVars(vars) {
  const scalars = {};
  for (const [name, value] of Object.entries(vars)) {
    const usable =
      typeof value === "number"
        ? Number.isFinite(value)
        : typeof value === "string" || typeof value === "boolean";
    if (usable) {
      scalars[name] = value;
    } else {
      console.warn(
        `amx-player: var '${name}' is not a finite number, string or boolean — dropped`,
      );
    }
  }
  return scalars;
}

export const documentMethods = {
  async _prepareDocument(runtime, source, sceneSrc, vars, signal, optionsOrInitialModules = null, maybeOptions = {}) {
    let options = maybeOptions;
    let initialModules = null;
    if (optionsOrInitialModules instanceof Map || Array.isArray(optionsOrInitialModules)) {
      initialModules = optionsOrInitialModules;
    } else if (optionsOrInitialModules && typeof optionsOrInitialModules === "object") {
      options = optionsOrInitialModules;
      initialModules = options.initialModules ?? null;
    }
    const {
      onGraphReady = null,
      editorDiagnostics = this.hasAttribute("data-editor-diagnostics"),
    } = options ?? {};

    const sourceUrl = new URL(sceneSrc, document.baseURI).href;
    vars = scalarVars(vars ?? {});
    const previousModules = this._loadedBundle?.sourceUrl === sourceUrl ? this._loadedBundle.modules : null;
    this._setLoadStage?.("prepare:graph");
    const graph = await prepareSourceGraph(runtime.module, source, sourceUrl, vars, signal, {
      initialModules, previousModules, diagnostics: editorDiagnostics,
    });
    const { prepared, editorDiagnostics: graphEditorDiagnostics, modules } = graph;
    let { analysis } = graph;

    const videos = new Map();
    try {
      onGraphReady?.(graph);
      this._setLoadStage?.("prepare:assets");
      const assets = await fetchPreparedAssets(
        runtime, analysis.assets ?? [], signal, videos, this.hasAttribute("data-project-export"),
      );
      const textAssets = (analysis.assets ?? []).filter((asset) => asset?.kind === "text" || asset?.kind === "source-text");
      if (textAssets.length) {
        this._setLoadStage?.("prepare:transcripts");
        if (typeof prepared.prepare_transcripts !== "function") {
          throw playerError(
            new Error("runtime does not support external transcript preparation; rebuild the SDK"),
            "version",
          );
        }
        const assetsById = new Map(assets.map((asset) => [asset.id, asset.payload]));
        const transcriptIds = textAssets.map((asset) => asset.id);
        const transcriptTexts = transcriptIds.map((id) => {
          const text = assetsById.get(id);
          if (typeof text !== "string") {
            throw playerError(new Error(`transcript asset '${id}' was not downloaded as text`), "resource");
          }
          return text;
        });
        try {
          prepared.prepare_transcripts(transcriptIds, transcriptTexts);
          analysis = prepared.analysis();
        } catch (error) {
          throw playerError(error, "resource");
        }
        if (!analysis?.ok) {
          const error = new Error(
            analysis?.diagnostics?.find((diagnostic) => diagnostic.severity === "error")?.message
              ?? "transcript analysis failed",
          );
          error.diagnostics = analysis?.diagnostics ?? [];
          throw playerError(error, "resource");
        }
      }
      this._setLoadStage?.("prepare:fonts");
      const projectFontsOnly = analysis.fonts?.project_only === true;
      const fontFaces = projectFontsOnly ? [] : selectFontFaces(runtime, analysis.fonts ?? {});
      const overlayUrls = projectFontsOnly ? [] : this._fontUrls();
      const [defaultFonts, overlayFonts] = await Promise.all([
        Promise.all(fontFaces.map((face) => fetchFontFace(runtime, face, signal))),
        Promise.all(overlayUrls.map((url) => fetchOverlayFont(runtime, url, signal))),
      ]);
      return {
        prepared,
        analysis,
        editorDiagnostics: graphEditorDiagnostics,
        assets,
        videos,
        fontBytes: [...defaultFonts, ...overlayFonts],
        sourceUrl,
        modules,
        vars,
      };
    } catch (error) {
      releasePreparedBundle({ prepared, videos });
      const normalized = playerError(error, "resource");
      if (graphEditorDiagnostics.length && normalized.kind !== "cancel") {
        normalized.diagnostics = mergeSourceDiagnostics(normalized.diagnostics, graphEditorDiagnostics);
      }
      throw normalized;
    }
  },

  _buildPrepared(player, bundle) {
    const assetIds = bundle.assets.map((asset) => asset.id);
    const assetPayloads = bundle.assets.map((asset) => asset.payload);
    return bundle.prepared.build(player, assetIds, assetPayloads, bundle.fontBytes, this._quality());
  },

  /// Replace the scene from edited text and return build diagnostics.
  /// Reuse the player/resources; failures carry .diagnostics and leave the
  /// previous document playing.
  async _reloadFromAttributes(reason) {
    const operation = this._beginOperation();
    const { generation, controller } = operation;
    clearTimeout(this._varsTimer);
    this._varsTimer = null;
    try {
      const src = reason === "src" ? this.getAttribute("src") : this._loadedBundle.sourceUrl;
      if (!src) throw playerError(new Error("scene src is required"), "resource");
      const text = reason === "src" ? await fetchSource(src, controller.signal) : this._loadedSource;
      if (!this._isCurrentOperation(generation)) throw cancellationError("Operation superseded");
      const diagnostics = await this._applySource(text, src, operation);
      if (!this._isCurrentOperation(generation)) throw cancellationError("Operation superseded");
      this.dispatchEvent(new CustomEvent("amxready", { bubbles: true }));
      return diagnostics;
    } catch (error) {
      if (!this._isCurrentOperation(generation)) throw cancellationError("Operation superseded", error);
      const normalized = playerError(error, "resource");
      if (normalized.kind !== "cancel") this._settleVarsWaiters(normalized);
      throw normalized;
    } finally {
      if (generation === this._operationGeneration) this._operationController = null;
    }
  },

  /// A detached copy of the most recent successful source build diagnostics.
  get buildDiagnostics() {
    return structuredClone(this._buildDiagnostics ?? []);
  },

  /// Compute and merge editor analyzer diagnostics once per installed document.
  async ensureEditorDiagnostics() {
    if (
      this._destroyed ||
      this._editorDiagnosticsLoaded ||
      !this._runtime?.module?.editor_diagnostics ||
      !this._loadedBundle ||
      this._loadedSource === null
    ) {
      return this.buildDiagnostics;
    }
    if (this._editorDiagnosticsPromise) {
      return this._editorDiagnosticsPromise;
    }
    const targetSource = this._loadedSource;
    const targetBundle = this._loadedBundle;
    let settled = false;
    const promise = (async () => {
      try {
        const modules = targetBundle.modules instanceof Map
          ? Object.fromEntries(targetBundle.modules)
          : { ...(targetBundle.modules ?? {}) };
        const editorDiags = await this._runtime.module.editor_diagnostics(targetSource, modules);
        if (
          !this._destroyed &&
          this._loadedSource === targetSource &&
          this._loadedBundle === targetBundle
        ) {
          this._buildDiagnostics = mergeSourceDiagnostics(this._buildDiagnostics, editorDiags);
          this._editorDiagnosticsLoaded = true;
        }
      } catch (error) {
        console.warn("amx-player: editor diagnostics check failed", error);
      } finally {
        settled = true;
        if (this._editorDiagnosticsPromise === promise) {
          this._editorDiagnosticsPromise = null;
        }
      }
      return this.buildDiagnostics;
    })();
    if (!settled) this._editorDiagnosticsPromise = promise;
    return promise;
  },

  /// Files resolved for the last successfully installed source. Bundled SDK fonts
  /// are not scene dependencies; authored fonts are listed among the assets.
  get sourceDependencies() {
    const bundle = this._loadedBundle;
    if (!bundle) return null;
    return {
      modules: [...bundle.modules.keys()],
      assets: (bundle.analysis.assets ?? []).map(asset => asset.url),
    };
  },

  /// Snapshot the installed source graph for a caller relocating the document.
  /// Re-analyze at the new URL so absolute asset references cannot masquerade
  /// as files that will work from a different project directory.
  sourceProject(source, relocatedEntry) {
    const bundle = this._loadedBundle;
    if (!bundle || !this.hasAttribute("data-project-export") || source !== this._loadedSource) return null;
    return snapshotSourceProject(this._runtime.module, source, bundle, relocatedEntry);
  },

  async applySource(text) {
    return this._applySource(text, this._loadedBundle?.sourceUrl ?? this.getAttribute("src"));
  },

  async loadScene({
    src,
    source,
    vars = null,
    time = undefined,
    title = undefined,
    aspect = undefined,
    editorDiagnostics = undefined,
  } = {}) {
    if (this._destroyed) throw cancellationError("Player destroyed");
    if (this._state !== "ready" || !this._player) {
      throw playerError(new Error("the player has not finished loading yet"), "build");
    }
    if (vars !== null && (typeof vars !== "object" || Array.isArray(vars))) {
      throw playerError(new TypeError("loadScene vars must be an object or null"), "build");
    }
    const sceneSrc = typeof src === "string" && src
      ? src
      : (this._loadedBundle?.sourceUrl ?? this.getAttribute?.("src"));
    if (!sceneSrc) {
      throw playerError(new Error("scene src is required"), "resource");
    }
    clearTimeout(this._varsTimer);
    this._varsTimer = null;
    const operation = this._beginOperation();
    const { generation, controller } = operation;
    const nextVars = vars !== null ? scalarVars(vars) : undefined;
    let committed = false;
    const hasTime = typeof time === "number" && Number.isFinite(time);
    const applyMetadata = () => {
      committed = true;
      if (hasTime && this._playing) this.pause?.();
      this._suppressAttrReload = true;
      try {
        if (typeof src === "string" && src && this.getAttribute?.("src") !== src) {
          this.setAttribute?.("src", src);
        }
        if (title !== undefined) {
          if (title === null || title === "") this.removeAttribute?.("title");
          else this.setAttribute?.("title", String(title));
          const titleEl = this._skeleton?.querySelector?.(".skeleton-title");
          if (titleEl) titleEl.textContent = title ? String(title) : playerLabels(this.lang).scene;
        }
        if (aspect !== undefined) {
          const prevAspect = this.getAttribute?.("aspect");
          if (aspect === null || aspect === "") this.removeAttribute?.("aspect");
          else this.setAttribute?.("aspect", String(aspect));
          if (this.getAttribute?.("aspect") !== prevAspect) {
            this._deviceBox = null;
            this._applyFit?.();
          }
        }
        if (vars !== null) {
          this._vars = nextVars;
          if (Object.keys(nextVars).length === 0) this.removeAttribute?.("data-vars");
          else this.setAttribute?.("data-vars", JSON.stringify(nextVars));
        }
      } finally {
        this._suppressAttrReload = false;
      }
    };
    try {
      const text = typeof source === "string"
        ? source
        : await fetchSource(sceneSrc, controller.signal);
      if (!this._isCurrentOperation(generation)) throw cancellationError("Operation superseded");
      const diags = await this._applySource(text, sceneSrc, operation, {
        vars: nextVars,
        time,
        editorDiagnostics,
        onCommit: applyMetadata,
      });
      if (!this._isCurrentOperation(generation)) throw cancellationError("Operation superseded");
      if (!committed) applyMetadata();
      return diags;
    } catch (error) {
      if (!this._isCurrentOperation(generation)) throw cancellationError("Operation superseded", error);
      const normalized = playerError(error, typeof source === "string" ? "build" : "resource");
      if (normalized.kind !== "cancel") this._settleVarsWaiters(normalized);
      throw normalized;
    } finally {
      if (generation === this._operationGeneration) this._operationController = null;
    }
  },

  async _applySource(text, sceneSrc, operation = null, options = {}) {
    if (this._destroyed) throw cancellationError("Player destroyed");
    if (this._state !== "ready" || !this._player) {
      throw playerError(new Error("the player has not finished loading yet"), "build");
    }
    clearTimeout(this._varsTimer);
    this._varsTimer = null;
    const { generation, controller } = operation ?? this._beginOperation();
    const runtime = this._runtime;
    const editorDiagnostics = options.editorDiagnostics ?? (this.hasAttribute("data-editor-diagnostics") || this._editorDiagnosticsLoaded);
    let candidate;
    try {
      const vars = scalarVars(options.vars !== undefined ? (options.vars ?? {}) : this._varsObject());
      candidate = await this._prepareDocument(runtime, text, sceneSrc, vars, controller.signal, {
        editorDiagnostics,
      });
      if (!this._isCurrentOperation(generation)) throw cancellationError("Operation superseded");
      const result = this._buildPrepared(this._player, candidate);
      const diags = mergeSourceDiagnostics(result?.diagnostics, candidate.editorDiagnostics);
      if (!result?.ok) throw this._buildError(diags);
      if (!this._isCurrentOperation(generation)) throw cancellationError("Operation superseded");
      const oldBundle = this._loadedBundle;
      options.onCommit?.(result);
      this._installDocument(result);
      this._buildDiagnostics = diags;
      this._editorDiagnosticsLoaded = Boolean(editorDiagnostics);
      this._editorDiagnosticsPromise = null;
      this._loadedSource = text;
      this._loadedBundle = candidate;
      this._committedVars = { ...candidate.vars };
      this._runtimeInputs = {};
      candidate = null;
      if (typeof options.time === "number" && Number.isFinite(options.time)) {
        const clamped = Math.min(Math.max(options.time, 0), this._duration);
        this._restTime = clamped;
        this._time = clamped;
      } else if (this._playing) {
        this._time = 0;
        this._restTime = 0;
      } else {
        this._restTime = this._duration;
        this._time = this._duration;
      }
      this._renderScene();
      this._syncControls?.();
      this._queueCueChange?.();
      this._queueFrameDiagnostics?.();
      if (this._state === "ready") this._loadStage = "ready";
      releasePreparedBundle(oldBundle);
      this._settleVarsWaiters(null, diags);
      return diags;
    } catch (error) {
      releasePreparedBundle(candidate);
      if (this._state === "ready") this._loadStage = "ready";
      if (!this._isCurrentOperation(generation)) throw cancellationError("Operation superseded", error);
      const normalized = playerError(error, "build");
      if (normalized.kind !== "cancel") this._settleVarsWaiters(normalized);
      throw normalized;
    } finally {
      if (generation === this._operationGeneration) this._operationController = null;
    }
  },

  _buildError(diags) {
    return buildDiagnosticError(diags);
  },

  /// Install the new extent, landmarks, and raster scale. Both rebuild paths
  /// use this; their callers decide where the playhead lands.
  _installDocument(result) {
    this._resetFrameDiagnostics();
    this._duration = Math.max(result.duration_s, 0.05);
    if (result.width && result.height) {
      this._canvas.width = Math.round(result.width);
      this._canvas.height = Math.round(result.height);
      if (this._fit() === "contain" && this._stage) {
        const nextAspect = `${this._canvas.width} / ${this._canvas.height}`;
        if (this._stage.style.aspectRatio !== nextAspect) {
          this._stage.style.aspectRatio = nextAspect;
          this._deviceBox = null;
        }
      }
    }
    this._setTimelineMarkers(result.markers);
    this._pausePoints = Array.isArray(result.pause_points)
      ? result.pause_points.slice().sort((a, b) => a - b)
      : [];
    this._configureCycle();
    const strip = this.shadowRoot?.querySelector(".strip");
    if (strip) strip.setAttribute("aria-valuemax", String(this._duration));
    const track = this.shadowRoot?.querySelector(".track");
    if (track) track.setAttribute("aria-valuemax", String(this._duration));
    // Keep drawn landmark marks in sync with the new snapping targets.
    this._renderMarks();
    // A successful rebuild changes pixels even at the same playhead.
    this._invalidateRestFrame();
    // The caller installs the new resources and playhead before drawing.
    this._applyRenderScale(true, { redraw: false });
  },

  // ── build-time variables (`data-vars` / `setVars`) ────────────────

  /// Merged build-time overrides; null means read the declared attribute on demand.
  _varsObject() {
    if (this._vars) return this._vars;
    return parseVarsAttribute(this.getAttribute("data-vars"));
  },

  /// Attribute writes replace, rather than merge, accumulated setVars values.
  _varsFromAttribute() {
    this._vars = parseVarsAttribute(this.getAttribute("data-vars"));
  },

  /// Merge build-time overrides and asynchronously rebuild the scene. Calls
  /// within the debounce window share the same eventual result.
  setVars(obj) {
    if (this._destroyed) return Promise.reject(cancellationError("Player destroyed"));
    if (!this.getAttribute("src")) return Promise.reject(playerError(new Error("setVars requires a scene src"), "build"));
    if (!obj || typeof obj !== "object" || Array.isArray(obj)) {
      return Promise.reject(playerError(new TypeError("setVars expects an object of name -> number|string"), "build"));
    }
    this._vars = { ...this._varsObject(), ...obj };
    if (this._backendSuspended) {
      return new Promise((resolve, reject) => this._varsWaiters.push({ resolve, reject }));
    }
    if (this._state === "loading") {
      this._resetForReload();
    } else if (this._state === "ready") {
      this._cancelOperation();
    }
    const promise = new Promise((resolve, reject) => this._varsWaiters.push({ resolve, reject }));
    this._scheduleVarsRebuild();
    return promise;
  },

  /// Replace the complete live scalar input snapshot and redraw at the current
  /// playhead. Unlike `setVars`, this does not rebuild the document: the engine
  /// resolves these values as a read-only overlay on every evaluated frame.
  setInputs(obj) {
    if (this._destroyed) throw cancellationError("Player destroyed");
    if (this._state !== "ready" || !this._player) {
      throw playerError(new Error("setInputs requires a loaded scene"), "build");
    }
    if (!obj || typeof obj !== "object" || Array.isArray(obj)) {
      throw playerError(new TypeError("setInputs expects an object of name -> finite number"), "build");
    }

    // Wasm validates the entire input snapshot before any commit or redraw.
    this._player.set_inputs(obj);
    this._runtimeInputs = { ...obj };
    this._invalidateRestFrame();
    this._renderScene();
  },

  /// Remove every live input override so the frame-time drivers resume.
  clearInputs() {
    if (this._destroyed) throw cancellationError("Player destroyed");
    if (arguments.length !== 0) {
      throw playerError(new TypeError("clearInputs does not accept names; it clears the full input snapshot"), "build");
    }
    if (this._state !== "ready" || !this._player) {
      throw playerError(new Error("clearInputs requires a loaded scene"), "build");
    }

    this._player.clear_inputs();
    this._runtimeInputs = {};
    this._invalidateRestFrame();
    this._renderScene();
  },

  /// Copy the declared overrides plus any setVars merges.
  get vars() {
    return { ...(this._state === "ready" ? this._committedVars : this._varsObject()) };
  },

  _scheduleVarsRebuild(dispatchFailure = false) {
    clearTimeout(this._varsTimer);
    this._varsTimer = null;
    if (this._state === "error") {
      this._resetForReload();
      return;
    }
    if (this._state !== "ready") return;
    this._varsTimer = setTimeout(() => {
      this._varsTimer = null;
      this._rebuildWithVars().then(
        (diags) => this._settleVarsWaiters(null, diags),
        (error) => {
          if (error?.name === "AbortError") return;
          const normalized = playerError(error, "build");
          this._settleVarsWaiters(normalized);
          console.warn(`amx-player: variable rebuild failed (${normalized.message})`);
          if (dispatchFailure) dispatchPlayerError(this, this.getAttribute("src"), normalized, "build");
        },
      );
    }, VARS_DEBOUNCE_MS);
  },

  _settleVarsWaiters(error, value) {
    if (error && this._state === "ready") this._vars = { ...this._committedVars };
    const waiters = this._varsWaiters.splice(0);
    for (const waiter of waiters) error ? waiter.reject(error) : waiter.resolve(value);
  },

  /// Settle variables submitted while the first document was loading.
  _syncVars() {
    if (this._varsWaiters.length) this._settleVarsWaiters(null, this._loadedBundle?.analysis?.diagnostics ?? []);
  },

  async _rebuildWithQuality() {
    if (this._state !== "ready" || !this._player || !this._loadedBundle) return;
    const generation = this._cancelOperation();
    const duration = this._duration;
    const fraction = duration > 0 ? Math.min(Math.max(this._time / duration, 0), 1) : 0;
    const result = this._buildPrepared(this._player, this._loadedBundle);
    if (!this._isCurrentOperation(generation)) throw cancellationError("Operation superseded");
    const diagnostics = result?.diagnostics ?? [];
    if (!result?.ok) throw this._buildError(diagnostics);
    this._installDocument(result);
    this._runtimeInputs = {};
    this._time = fraction * this._duration;
    this._restTime = this._time;
    this._renderScene();
    this._syncControls();
  },

  async _rebuildWithVars() {
    const player = this._player;
    if (this._state !== "ready" || !player) return [];
    if (this._loadedSource === null) throw new Error("no prepared source to rebuild");
    const { generation, controller } = this._beginOperation();
    const source = this._loadedSource;
    const sceneSrc = this._loadedBundle.sourceUrl;
    const vars = scalarVars(this._varsObject());

    const previousDuration = this._duration;
    const previousTime = Math.min(this._time, previousDuration);
    const frac =
      previousDuration > 0 ? Math.min(Math.max(previousTime / previousDuration, 0), 1) : 0;

    let candidate;
    try {
      candidate = await this._prepareDocument(
        this._runtime,
        source,
        sceneSrc,
        vars,
        controller.signal,
        this._loadedBundle?.modules,
        { editorDiagnostics: this.hasAttribute("data-editor-diagnostics") || this._editorDiagnosticsLoaded },
      );
      if (!this._isCurrentOperation(generation)) throw cancellationError("Operation superseded");
      const result = this._buildPrepared(player, candidate);
      const diags = mergeSourceDiagnostics(result?.diagnostics, candidate.editorDiagnostics);
      if (!result?.ok) throw this._buildError(diags);
      if (!this._isCurrentOperation(generation)) throw cancellationError("Operation superseded");
      const previous = this._loadedBundle;
      this._installDocument(result);
      this._buildDiagnostics = diags;
      this._loadedBundle = candidate;
      this._committedVars = { ...candidate.vars };
      this._runtimeInputs = {};
      candidate = null;
      this._time = frac * this._duration;
      this._restTime = this._time;
      this._renderScene();
      this._syncControls();
      if (this._state === "ready") this._loadStage = "ready";
      releasePreparedBundle(previous);
      return diags;
    } catch (error) {
      releasePreparedBundle(candidate);
      if (this._state === "ready") this._loadStage = "ready";
      throw error;
    } finally {
      if (generation === this._operationGeneration) this._operationController = null;
    }
  },
};
