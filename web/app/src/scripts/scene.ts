import type {SourceProject} from '../lib/project-download';
import type {SourceDependencies} from '../lib/portable-source';
import {isGraphicsBackendError} from '../../../embed/src/player/errors.js';
import {playbackError, readableError, type PlayerDiagnostic} from '../lib/errors';
import {withTimeout} from '../lib/requests';
import {clientUi} from '../lib/client-ui';
import type {SourceSdk} from '../lib/source-highlight';
import type {TimelineMarker} from '../../../embed/src/player/timeline.js';

const t = clientUi();

export type PlayerState = 'loading' | 'ready' | 'gpu-unavailable' | 'compile-error';

type Player = HTMLElement & {
  readonly time: number;
  readonly duration: number;
  readonly loadStage?: string;
  readonly timelineMarkers?: readonly TimelineMarker[];
  initialSource?: {src: string; text: string} | null;
  play(): void;
  pause(): void;
  seek(time: number): void;
  readonly sourceDependencies?: SourceDependencies | null;
  readonly buildDiagnostics?: readonly PlayerDiagnostic[];
  readonly frameDiagnostics?: {time: number; diagnostics: readonly {scene?: string | null; diagnostic: PlayerDiagnostic}[]} | null;
  sourceProject?(source: string, relocatedEntry: string): SourceProject | null;
  applySource(source: string): Promise<readonly PlayerDiagnostic[]>;
  ensureEditorDiagnostics?(): Promise<readonly PlayerDiagnostic[]>;
  loadScene?(options: {
    src: string;
    source: string;
    vars?: Record<string, string | number | boolean> | null;
    time?: number;
    title?: string;
    aspect?: string;
    editorDiagnostics?: boolean;
  }): Promise<readonly PlayerDiagnostic[]>;
  destroy(): void;
};

export {withTimeout} from '../lib/requests';

export interface LoadPlayerOptions {
  initialSource?: string;
  initialTime?: number;
  editorDiagnostics?: boolean;
  autoplay?: boolean;
}

const loading = new WeakMap<HTMLElement, Promise<Player>>();
const loadingControllers = new WeakMap<HTMLElement, AbortController>();
export interface CheckedSourceProject {
  diagnostics: readonly PlayerDiagnostic[];
  dependencies: SourceDependencies;
  modules: ReadonlyMap<string, string>;
  project(relocatedEntry: string): SourceProject | null;
}

type SceneSdk = SourceSdk & {
  configureRuntime?(options: {manifestUrl?: string; backend?: string; wasmTransport?: string}): void;
  checkSourceProject?(
    source: string, url: string, signal: AbortSignal, previousModules?: ReadonlyMap<string, string>,
  ): Promise<CheckedSourceProject>;
};
const imports = new Map<string, Promise<SceneSdk>>();
const placeholderFades = new WeakMap<HTMLElement, {timer: number; abort: AbortController}>();

function clearPlaceholderFade(shell: HTMLElement) {
  const pending = placeholderFades.get(shell);
  if (pending) {
    window.clearTimeout(pending.timer);
    pending.abort.abort();
    placeholderFades.delete(shell);
  }
  shell.querySelector<HTMLElement>('.scene-placeholder')?.classList.remove('is-fading');
}

function hidePlaceholder(shell: HTMLElement, surface: HTMLElement) {
  const placeholder = shell.querySelector<HTMLElement>('.scene-placeholder');
  if (!placeholder) return;
  clearPlaceholderFade(shell);
  const canCrossfade = Boolean(placeholder.querySelector('.scene-poster'))
    && !window.matchMedia?.('(prefers-reduced-motion: reduce)').matches;
  if (!canCrossfade) {
    placeholder.hidden = true;
    return;
  }
  surface.removeAttribute('aria-busy');
  const abort = new AbortController();
  const finish = () => {
    const active = placeholderFades.get(shell);
    if (!active || active.abort !== abort) return;
    window.clearTimeout(active.timer);
    abort.abort();
    placeholderFades.delete(shell);
    placeholder.classList.remove('is-fading');
    if (shell.dataset.playerState === 'ready') placeholder.hidden = true;
  };
  const timer = window.setTimeout(finish, 220);
  placeholderFades.set(shell, {timer, abort});
  placeholder.addEventListener('transitionend', event => {
    if (event.target === placeholder && event.propertyName === 'opacity') finish();
  }, {signal: abort.signal});
  placeholder.classList.add('is-fading');
}

export function loadPlayerModule(module: string) {
  let pending = imports.get(module);
  if (!pending) {
    const imported = withTimeout(import(/* @vite-ignore */ module), 15000, t('web-client-player-import-timeout'))
      .then(sdk => {
        try {
          sdk.configureRuntime?.({wasmTransport: 'native'});
        } catch {
          // Runtime loading may already have started before this module wrapper resolved.
        }
        return sdk;
      });
    pending = imported.catch(error => { imports.delete(module); throw error; });
    imports.set(module, pending);
  }
  return pending;
}

function cancellationError(message = 'Player load cancelled'): Error & {kind: string} {
  const error = new Error(message) as Error & {kind: string};
  error.name = 'AbortError';
  error.kind = 'cancel';
  return error;
}

export function isCancellationError(error: unknown): boolean {
  if (!error || typeof error !== 'object') return false;
  const candidate = error as {kind?: unknown; name?: unknown};
  return candidate.kind === 'cancel' || candidate.name === 'AbortError';
}

export function localeVarsFor(
  sourceText: string | undefined,
  _sourcePath: string | undefined,
  lang: string,
): Record<string, string> | null {
  if (lang !== 'zh-Hans') return null;
  if (typeof sourceText === 'string') {
    return /:\s*FluentResources\b/.test(sourceText) ? {locale: lang} : null;
  }
  return null;
}

function loadStageMessage(stage: unknown): string | undefined {
  if (typeof stage !== 'string') return undefined;
  if (stage.startsWith('runtime')) return t('web-client-player-loading-runtime');
  if (stage === 'source' || stage === 'prepare:graph' || stage === 'prepare:assets' || stage === 'prepare:transcripts') {
    return t('web-client-player-loading-scene');
  }
  if (stage === 'prepare:fonts') return t('web-client-player-loading-fonts');
  if (stage === 'backend' || stage === 'build' || stage === 'first-frame') {
    return t('web-client-player-loading-gpu');
  }
  return undefined;
}

export function loadPlayer(shell: HTMLElement, options?: LoadPlayerOptions): Promise<Player> {
  const pending = loading.get(shell);
  if (pending) return pending;
  const operation = createPlayer(shell, options).finally(() => {
    if (loading.get(shell) === operation) loading.delete(shell);
  });
  loading.set(shell, operation);
  return operation;
}

export function setPlayerState(shell: HTMLElement, state?: PlayerState) {
  if (state) shell.dataset.playerState = state;
  else delete shell.dataset.playerState;

  const idle = shell.querySelector<HTMLElement>('[data-stage-idle]');
  const stageError = shell.querySelector<HTMLElement>('[data-stage-error]');
  const isError = state === 'gpu-unavailable' || state === 'compile-error';
  if (idle) idle.hidden = isError || state === 'ready';
  if (stageError && !isError) stageError.hidden = true;
}

export function resetPlayer(shell: HTMLElement) {
  const controller = loadingControllers.get(shell);
  loadingControllers.delete(shell);
  loading.delete(shell);
  controller?.abort(cancellationError());
  const player = shell.querySelector<Player>('amx-player');
  player?.destroy();
  player?.remove();
  shell.querySelector<HTMLElement>('.scene-surface')?.removeAttribute('aria-busy');
  clearPlaceholderFade(shell);
  shell.querySelector<HTMLElement>('.scene-placeholder')!.hidden = false;
  shell.querySelector('.scene-status')!.textContent = '';
  setPlayerState(shell, undefined);
}

export function isGpuUnavailableError(error: unknown): boolean {
  const kind = error && typeof error === 'object' && 'kind' in error ? (error as {kind?: unknown}).kind : undefined;
  if (kind && kind !== 'capability') return false;
  const message = error instanceof Error ? error.message : String(error ?? '');
  return isGraphicsBackendError(message);
}

export function showStageError(shell: HTMLElement, state: 'gpu-unavailable' | 'compile-error', detailText: string) {
  setPlayerState(shell, state);
  clearPlaceholderFade(shell);
  const placeholder = shell.querySelector<HTMLElement>('.scene-placeholder');
  if (placeholder) placeholder.hidden = false;
  const stageError = shell.querySelector<HTMLElement>('[data-stage-error]');
  if (!stageError) return;
  const title = stageError.querySelector<HTMLElement>('[data-stage-error-title]');
  const detail = stageError.querySelector<HTMLElement>('[data-stage-error-detail]');
  if (title) {
    title.textContent = t(state === 'gpu-unavailable' ? 'web-client-stage-gpu-title' : 'web-client-stage-compile-title');
  }
  const inWorkspace = Boolean(shell.closest('[data-workspace]'));
  if (detail) {
    detail.textContent = state === 'gpu-unavailable' && inWorkspace
      ? `${detailText} ${t('web-client-stage-gpu-hint')}`
      : detailText;
  }
  stageError.hidden = false;
}

export function showPlaybackFailure(shell: HTMLElement, error: unknown) {
  const detail = readableError(error, t);
  const state: 'gpu-unavailable' | 'compile-error' = isGpuUnavailableError(error) ? 'gpu-unavailable' : 'compile-error';
  const stageError = shell.querySelector<HTMLElement>('[data-stage-error]');
  showStageError(shell, state, detail);
  const status = shell.querySelector('.scene-status');
  if (status) {
    status.textContent = stageError ? '' : t('web-client-player-unavailable') + ' ' + detail;
  }
}

async function createPlayer(shell: HTMLElement, options?: LoadPlayerOptions): Promise<Player> {
  const existing = shell.querySelector<Player>('amx-player');
  if (existing) return existing;

  const surface = shell.querySelector<HTMLElement>('.scene-surface')!;
  const mount = shell.querySelector<HTMLElement>('.scene-mount')!;
  const status = shell.querySelector<HTMLElement>('.scene-status')!;
  const listeners = new AbortController();
  loadingControllers.set(shell, listeners);
  let player: Player | undefined;
  let statusActive = true;
  setPlayerState(shell, 'loading');
  surface.setAttribute('aria-busy', 'true');
  status.textContent = t('web-client-player-loading');
  try {
    await loadPlayerModule(shell.dataset.module!);
    if (listeners.signal.aborted) throw listeners.signal.reason ?? cancellationError();
    await withTimeout(customElements.whenDefined('amx-player'), 15000, t('web-client-player-registration-timeout'));
    if (listeners.signal.aborted) throw listeners.signal.reason ?? cancellationError();

    player = document.createElement('amx-player') as Player;
    player.setAttribute('src', shell.dataset.source!);
    player.setAttribute('title', shell.dataset.title || t('web-client-player-preview'));
    player.lang = document.documentElement.lang;
    const vars = localeVarsFor(options?.initialSource, shell.dataset.source, player.lang);
    if (vars) player.setAttribute('data-vars', JSON.stringify(vars));
    player.setAttribute('aspect', shell.dataset.aspect!);
    player.setAttribute('initial-time', String(options?.initialTime ?? 0));
    for (const flag of ['sealed', 'no-veil', 'eager']) player.setAttribute(flag, '');
    if (options?.autoplay) player.setAttribute('autoplay', '');
    if (options?.editorDiagnostics === true) player.setAttribute('data-editor-diagnostics', '');
    if (shell.closest('[data-sample]')?.querySelector('[data-project-download]')) {
      player.setAttribute('data-project-export', '');
    }
    if (typeof options?.initialSource === 'string' && options.initialSource) {
      player.initialSource = {src: shell.dataset.source!, text: options.initialSource};
    }
    const ready = new Promise<void>((resolve, reject) => {
      const onAbort = () => {
        statusActive = false;
        reject(listeners.signal.reason ?? cancellationError());
      };
      if (listeners.signal.aborted) {
        onAbort();
        return;
      }
      listeners.signal.addEventListener('abort', onAbort, {once: true});
      const eventOptions = {once: true, signal: listeners.signal};
      player!.addEventListener('amxloadstage', event => {
        if (!statusActive) return;
        const message = loadStageMessage((event as CustomEvent<{stage?: unknown}>).detail?.stage);
        if (message) status.textContent = message;
      }, {signal: listeners.signal});
      player!.addEventListener('amxready', () => { statusActive = false; resolve(); }, eventOptions);
      player!.addEventListener('amxerror', event => {
        statusActive = false;
        reject(playbackError((event as CustomEvent<unknown>).detail, t('web-client-player-scene-error')));
      }, eventOptions);
    });
    mount.append(player);
    const readyTimeout = t('web-client-player-ready-timeout');
    const timeoutDetail = () => {
      const rt = (globalThis as Record<symbol, {selectedBackend?: string; loadStage?: string} | undefined>)[Symbol.for('animatix.sdk.runtime')];
      const stage = player?.loadStage || rt?.loadStage || 'unknown';
      const backend = rt?.selectedBackend ?? 'none';
      const gpu = (globalThis.navigator as (Navigator & {gpu?: unknown}) | undefined)?.gpu ? 'yes' : 'no';
      const secure = globalThis.isSecureContext ? 'yes' : 'no';
      return `${readyTimeout} [stage=${stage}, backend=${backend}, gpu=${gpu}, secure=${secure}]`;
    };
    await withTimeout(ready, 60000, readyTimeout).catch(err => {
      if (err instanceof Error && err.message === readyTimeout) throw new Error(timeoutDetail());
      throw err;
    });

    statusActive = false;
    setPlayerState(shell, 'ready');
    hidePlaceholder(shell, surface);
    status.textContent = '';
    return player;
  } catch (error) {
    statusActive = false;
    if (isCancellationError(error)) throw error;
    if (player) resetPlayer(shell);
    else {
      status.textContent = '';
      setPlayerState(shell, undefined);
    }
    throw error;
  } finally {
    const abortedExternally = listeners.signal.aborted;
    if (loadingControllers.get(shell) === listeners) loadingControllers.delete(shell);
    listeners.abort();
    if (!abortedExternally) surface.removeAttribute('aria-busy');
  }
}
