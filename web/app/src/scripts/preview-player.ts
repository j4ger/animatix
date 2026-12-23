import {withTimeout} from '../lib/requests';
import {loadPlayerModule, localeVarsFor} from './scene';

type PreviewPlayerElement = HTMLElement & {
  readonly time: number;
  readonly duration: number;
  initialSource?: {src: string; text: string} | null;
  play(): void;
  pause(): void;
  seek(time: number): void;
  loadScene?(options: {
    src: string;
    source: string;
    vars?: Record<string, string | number | boolean> | null;
    time?: number;
    title?: string;
    aspect?: string;
  }): Promise<unknown>;
  destroy(): void;
};

export interface PreviewSceneRequest {
  src: string;
  title?: string;
  aspect?: string;
  fit?: string;
  source?: string;
  initialTime?: number;
  vars?: Record<string, string | number | boolean> | null;
}

export interface PreviewLoadOptions {
  autoplay?: boolean;
  timeoutMs?: number;
}

export interface PreviewPlayerController {
  readonly player: PreviewPlayerElement | undefined;
  readonly loadedSrc: string;
  readonly duration: number;
  readonly time: number;
  fetchSource(src: string): Promise<string>;
  load(mount: HTMLElement, req: PreviewSceneRequest, opts?: PreviewLoadOptions): Promise<boolean>;
  pause(): void;
  play(): void;
  seek(seconds: number): void;
  hide(): void;
}

const sourceCache = new Map<string, Promise<string>>();

function cachedFetchSource(src: string): Promise<string> {
  let pending = sourceCache.get(src);
  if (!pending) {
    pending = fetch(src)
      .then(response => {
        if (!response.ok) throw new Error(`HTTP ${response.status}: ${src}`);
        return response.text();
      })
      .catch(error => {
        sourceCache.delete(src);
        throw error;
      });
    sourceCache.set(src, pending);
  }
  return pending;
}

/** Create a reusable single-instance `<amx-player>` controller for hover/card previews. */
export function createPreviewPlayer(moduleUrl: string): PreviewPlayerController {
  let player: PreviewPlayerElement | undefined;
  let loadedSrc = '';
  let requestToken = 0;
  let activeAbort: AbortController | undefined;

  function abortPending() {
    activeAbort?.abort();
    activeAbort = undefined;
  }

  function destroyPlayer() {
    abortPending();
    if (player) {
      player.pause();
      player.destroy();
      player.remove();
      player = undefined;
    }
    loadedSrc = '';
  }

  function createPlayerElement(): PreviewPlayerElement {
    const el = document.createElement('amx-player') as PreviewPlayerElement;
    el.setAttribute('sealed', '');
    el.setAttribute('no-veil', '');
    el.setAttribute('eager', '');
    el.setAttribute('aria-hidden', 'true');
    el.tabIndex = -1;
    el.lang = document.documentElement.lang;
    return el;
  }

  function applyAttributes(el: PreviewPlayerElement, req: PreviewSceneRequest, sourceText: string) {
    el.lang = document.documentElement.lang;
    el.setAttribute('src', req.src);
    if (req.title) el.setAttribute('title', req.title);
    if (req.aspect) el.setAttribute('aspect', req.aspect);
    if (req.fit) el.setAttribute('fit', req.fit);
    else el.removeAttribute('fit');
    el.setAttribute('initial-time', String(req.initialTime ?? 0));
    const vars = req.vars ?? localeVarsFor(sourceText, req.src, el.lang);
    if (vars) el.setAttribute('data-vars', JSON.stringify(vars));
    else el.removeAttribute('data-vars');
  }

  return {
    get player() { return player; },
    get loadedSrc() { return loadedSrc; },
    get duration() { return player?.duration ?? 0; },
    get time() { return player?.time ?? 0; },
    fetchSource: cachedFetchSource,

    async load(mount: HTMLElement, req: PreviewSceneRequest, opts?: PreviewLoadOptions): Promise<boolean> {
      const token = ++requestToken;
      const timeoutMs = opts?.timeoutMs ?? 30_000;
      const autoplay = opts?.autoplay ?? true;
      abortPending();
      let pendingEl: PreviewPlayerElement | null = null;

      try {
        const [, sourceText] = await Promise.all([
          loadPlayerModule(moduleUrl),
          req.source !== undefined ? Promise.resolve(req.source) : cachedFetchSource(req.src),
        ]);
        if (token !== requestToken) return false;

        await withTimeout(customElements.whenDefined('amx-player'), timeoutMs, 'Preview player registration timed out');
        if (token !== requestToken) return false;

        const vars = req.vars ?? localeVarsFor(sourceText, req.src, document.documentElement.lang);

        if (player && typeof player.loadScene === 'function') {
          const activePlayer = player;
          const loadScene = player.loadScene.bind(activePlayer);
          activePlayer.pause();
          activePlayer.hidden = true;
          applyAttributes(activePlayer, req, sourceText);
          await withTimeout(
            loadScene({
              src: req.src,
              source: sourceText,
              vars: vars ?? {},
              time: req.initialTime ?? 0,
              title: req.title,
              aspect: req.aspect,
            }),
            timeoutMs,
            'Preview player load timed out',
          );
          if (token !== requestToken || activePlayer !== player) return false;
          if (activePlayer.parentElement !== mount) mount.append(activePlayer);
          activePlayer.hidden = false;
          loadedSrc = req.src;
          if (autoplay) activePlayer.play();
          else activePlayer.pause();
          return true;
        }

        destroyPlayer();
        const el = createPlayerElement();
        pendingEl = el;
        applyAttributes(el, req, sourceText);
        el.initialSource = {src: req.src, text: sourceText};

        const controller = new AbortController();
        activeAbort = controller;

        const ready = new Promise<void>((resolve, reject) => {
          const onAbort = () => reject(new Error('Preview load cancelled'));
          if (controller.signal.aborted) {
            onAbort();
            return;
          }
          controller.signal.addEventListener('abort', onAbort, {once: true});
          el.addEventListener('amxready', () => resolve(), {once: true, signal: controller.signal});
          el.addEventListener('amxerror', event => {
            const detail = (event as CustomEvent<unknown>).detail;
            reject(detail instanceof Error ? detail : new Error(String(detail ?? 'Preview player error')));
          }, {once: true, signal: controller.signal});
        });

        mount.append(el);
        await withTimeout(ready, timeoutMs, 'Preview player ready timed out');

        if (token !== requestToken) {
          el.pause();
          el.destroy();
          el.remove();
          return false;
        }

        if (activeAbort === controller) activeAbort = undefined;
        pendingEl = null;
        player = el;
        loadedSrc = req.src;
        if (autoplay) player.play();
        else player.pause();
        return true;
      } catch {
        if (pendingEl && pendingEl !== player) {
          pendingEl.pause();
          pendingEl.destroy();
          pendingEl.remove();
        }
        if (token === requestToken) destroyPlayer();
        return false;
      }
    },

    pause() {
      player?.pause();
    },

    play() {
      player?.play();
    },

    seek(seconds: number) {
      if (player && Number.isFinite(seconds)) player.seek(seconds);
    },

    hide() {
      requestToken += 1;
      abortPending();
      if (player) {
        player.pause();
        player.hidden = true;
      }
    },
  };
}
