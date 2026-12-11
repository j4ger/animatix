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
  play(): void;
  pause(): void;
  seek(time: number): void;
  readonly sourceDependencies?: SourceDependencies | null;
  readonly buildDiagnostics?: readonly PlayerDiagnostic[];
  readonly frameDiagnostics?: {time: number; diagnostics: readonly {scene?: string | null; diagnostic: PlayerDiagnostic}[]} | null;
  sourceProject?(source: string, relocatedEntry: string): SourceProject | null;
  applySource(source: string): Promise<readonly PlayerDiagnostic[]>;
  destroy(): void;
};

const loading = new WeakMap<HTMLElement, Promise<Player>>();
export interface CheckedSourceProject {
  diagnostics: readonly PlayerDiagnostic[];
  dependencies: SourceDependencies;
  modules: ReadonlyMap<string, string>;
  project(relocatedEntry: string): SourceProject | null;
}

type SceneSdk = SourceSdk & {
  checkSourceProject?(
    source: string, url: string, signal: AbortSignal, previousModules?: ReadonlyMap<string, string>,
  ): Promise<CheckedSourceProject>;
};
const imports = new Map<string, Promise<SceneSdk>>();

export function loadPlayerModule(module: string) {
  let pending = imports.get(module);
  if (!pending) {
    const imported = withTimeout(import(/* @vite-ignore */ module), 15000, t('web-client-player-import-timeout'));
    pending = imported.catch(error => { imports.delete(module); throw error; });
    imports.set(module, pending);
  }
  return pending;
}

export function loadPlayer(shell: HTMLElement): Promise<Player> {
  const pending = loading.get(shell);
  if (pending) return pending;
  const operation = createPlayer(shell).finally(() => loading.delete(shell));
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
  const player = shell.querySelector<Player>('amx-player');
  player?.destroy();
  player?.remove();
  shell.querySelector<HTMLElement>('.scene-placeholder')!.hidden = false;
  shell.querySelector('.scene-status')!.textContent = '';
  setPlayerState(shell, undefined);
}

export function closeRecording(shell: HTMLElement) {
  const recording = shell.querySelector<HTMLElement>('.recording-panel');
  if (!recording) return;
  recording.querySelector('video')?.pause();
  recording.hidden = true;
  shell.querySelector<HTMLElement>('.scene-fallback')!.hidden = true;
  shell.querySelector<HTMLElement>('.scene-surface')!.hidden = false;
}

export function isGpuUnavailableError(error: unknown): boolean {
  const kind = error && typeof error === 'object' && 'kind' in error ? (error as {kind?: unknown}).kind : undefined;
  if (kind === 'capability') return true;
  const message = error instanceof Error ? error.message : String(error ?? '');
  return isGraphicsBackendError(message);
}

export function showStageError(shell: HTMLElement, state: 'gpu-unavailable' | 'compile-error', detailText: string) {
  setPlayerState(shell, state);
  const stageError = shell.querySelector<HTMLElement>('[data-stage-error]');
  if (!stageError) return;
  const title = stageError.querySelector<HTMLElement>('[data-stage-error-title]');
  const detail = stageError.querySelector<HTMLElement>('[data-stage-error-detail]');
  if (title) {
    title.textContent = t(state === 'gpu-unavailable' ? 'web-client-stage-gpu-title' : 'web-client-stage-compile-title');
  }
  if (detail) {
    detail.textContent = state === 'gpu-unavailable'
      ? `${detailText} ${t('web-client-stage-gpu-hint')}`
      : detailText;
  }
  stageError.hidden = false;
}

export function showPlaybackFailure(shell: HTMLElement, error: unknown) {
  const fallback = shell.querySelector<HTMLElement>('.scene-fallback');
  if (fallback) fallback.hidden = false;
  const detail = readableError(error, t);
  const state: 'gpu-unavailable' | 'compile-error' = isGpuUnavailableError(error) ? 'gpu-unavailable' : 'compile-error';
  showStageError(shell, state, detail);
  shell.querySelector('.scene-status')!.textContent = t('web-client-player-unavailable') + ' ' + detail;
}

async function createPlayer(shell: HTMLElement): Promise<Player> {
  const existing = shell.querySelector<Player>('amx-player');
  if (existing) return existing;

  const surface = shell.querySelector<HTMLElement>('.scene-surface')!;
  const mount = shell.querySelector<HTMLElement>('.scene-mount')!;
  const status = shell.querySelector<HTMLElement>('.scene-status')!;
  const listeners = new AbortController();
  let player: Player | undefined;
  setPlayerState(shell, 'loading');
  surface.setAttribute('aria-busy', 'true');
  status.textContent = t('web-client-player-loading');
  try {
    await loadPlayerModule(shell.dataset.module!);
    await withTimeout(customElements.whenDefined('amx-player'), 15000, t('web-client-player-registration-timeout'));

    player = document.createElement('amx-player') as Player;
    player.setAttribute('src', shell.dataset.source!);
    player.setAttribute('title', shell.dataset.title || t('web-client-player-preview'));
    player.lang = document.documentElement.lang;
    if (player.lang === 'zh-Hans' && /\/(sideways-circle|wagon-wheel|rain-umbrella)\.amx$/.test(shell.dataset.source ?? '')) {
      player.setAttribute('data-vars', JSON.stringify({locale: player.lang}));
    }
    player.setAttribute('aspect', shell.dataset.aspect!);
    for (const flag of ['sealed', 'no-veil', 'eager']) player.setAttribute(flag, '');
    player.setAttribute('data-editor-diagnostics', '');
    if (shell.closest('[data-sample]')?.querySelector('[data-project-download]')) {
      player.setAttribute('data-project-export', '');
    }
    const ready = new Promise<void>((resolve, reject) => {
      const options = {once: true, signal: listeners.signal};
      player!.addEventListener('amxready', () => resolve(), options);
      player!.addEventListener('amxerror', event => {
        reject(playbackError((event as CustomEvent<unknown>).detail, t('web-client-player-scene-error')));
      }, options);
    });
    mount.append(player);
    const readyTimeout = t('web-client-player-ready-timeout');
    const timeoutDetail = () => {
      const rt = (globalThis as Record<symbol, {selectedBackend?: string; loadStage?: string} | undefined>)[Symbol.for('animatix.sdk.runtime')];
      const stage = player?.loadStage || rt?.loadStage || 'unknown';
      const backend = rt?.selectedBackend ?? 'none';
      const gpu = 'gpu' in navigator ? 'yes' : 'no';
      const secure = globalThis.isSecureContext ? 'yes' : 'no';
      return `${readyTimeout} [stage=${stage}, backend=${backend}, gpu=${gpu}, secure=${secure}]`;
    };
    await withTimeout(ready, 60000, readyTimeout).catch(err => {
      if (err instanceof Error && err.message === readyTimeout) throw new Error(timeoutDetail());
      throw err;
    });

    setPlayerState(shell, 'ready');
    shell.querySelector<HTMLElement>('.scene-placeholder')!.hidden = true;
    status.textContent = '';
    return player;
  } catch (error) {
    if (player) resetPlayer(shell);
    else {
      status.textContent = '';
      setPlayerState(shell, undefined);
    }
    throw error;
  } finally {
    listeners.abort();
    surface.removeAttribute('aria-busy');
  }
}

export function bindRecording(shell: HTMLElement) {
  const recording = shell.querySelector<HTMLElement>('.recording-panel');
  if (!recording) return;
  const surface = shell.querySelector<HTMLElement>('.scene-surface')!;
  const status = shell.querySelector<HTMLElement>('.scene-status')!;
  const fallback = shell.querySelector<HTMLElement>('.scene-fallback')!;
  const video = recording.querySelector<HTMLVideoElement>('video')!;

  fallback.querySelector<HTMLButtonElement>('.watch-recording')!.addEventListener('click', () => {
      if (surface.getAttribute('aria-busy') === 'true') return;
      if (!video.hasAttribute('src')) video.src = video.dataset.recording!;
      surface.hidden = true;
      fallback.hidden = true;
      status.textContent = '';
      recording.hidden = false;
      video.focus({preventScroll: true});
      video.play().catch(() => {
        if (!recording.hidden && !video.error) status.textContent = t('web-client-player-recording-play-help');
      });
  });
  video.addEventListener('error', () => {
      if (recording.hidden) return;
      video.removeAttribute('src');
      status.textContent = t('web-client-player-recording-failed');
  });
  new IntersectionObserver(([entry]) => {
    if (!entry.isIntersecting) video.pause();
  }).observe(shell);
}
