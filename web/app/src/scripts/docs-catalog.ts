import {loadPlayer, loadPlayerModule, resetPlayer, setPlayerState, showPlaybackFailure} from './scene';
import {bindCopyButton, bindTablist} from './ui-controls';
import type {CatalogItem} from '../data/docs-catalog';

type SharedPlayer = Awaited<ReturnType<typeof loadPlayer>>;

export function initCatalog(root: HTMLElement) {
  const payload = root.querySelector<HTMLScriptElement>('[data-catalog-items]');
  if (!payload?.textContent) return;
  const items = JSON.parse(payload.textContent) as CatalogItem[];
  if (items.length === 0) return;

  const shell = root.querySelector<HTMLElement>('[data-scene-shell]')!;
  const mount = shell.querySelector<HTMLElement>('.scene-mount')!;
  const retryBtn = shell.querySelector<HTMLButtonElement>('[data-stage-retry]');
  const playBtn = root.querySelector<HTMLButtonElement>('[data-catalog-play]')!;
  const playText = root.querySelector<HTMLElement>('[data-catalog-play-text]')!;
  const replayBtn = root.querySelector<HTMLButtonElement>('[data-catalog-replay]')!;
  const scrubber = root.querySelector<HTMLInputElement>('[data-catalog-scrub]')!;
  const clock = root.querySelector<HTMLOutputElement>('[data-catalog-clock]')!;
  const badgeEl = root.querySelector<HTMLElement>('[data-catalog-badge]')!;
  const counterEl = root.querySelector<HTMLElement>('[data-catalog-counter]')!;
  const titleEl = root.querySelector<HTMLElement>('[data-catalog-title]')!;
  const descEl = root.querySelector<HTMLElement>('[data-catalog-desc]')!;
  const fileEl = root.querySelector<HTMLElement>('[data-catalog-file]')!;
  const syntaxEl = root.querySelector<HTMLElement>('[data-catalog-syntax]')!;
  const codeEl = root.querySelector<HTMLElement>('[data-catalog-code]')!;
  const copyBtn = root.querySelector<HTMLButtonElement>('[data-catalog-copy]')!;
  const playgroundLink = root.querySelector<HTMLAnchorElement>('[data-catalog-playground]');
  const filterTabs = [...root.querySelectorAll<HTMLButtonElement>('[data-catalog-filter]')];
  const cards = [...root.querySelectorAll<HTMLElement>('[data-catalog-card]')];
  const announceEl = root.querySelector<HTMLElement>('[data-catalog-announce]');

  const copiedLabel = root.dataset.copiedLabel ?? 'Copied';
  const playLabel = root.dataset.playLabel ?? 'Play';
  const pauseLabel = root.dataset.pauseLabel ?? 'Pause';
  const reducedMotion = window.matchMedia('(prefers-reduced-motion: reduce)');
  const totalCount = String(items.length).padStart(2, '0');
  const basePlaygroundHref = playgroundLink?.getAttribute('href') ?? '';

  let current = items[0];
  let player: SharedPlayer | undefined;
  let playing = false;
  let rafId: number | undefined;
  let requestToken = 0;
  let highlightToken = 0;

  function formatClock(time: number, duration: number) {
    const clamped = Math.max(0, Number.isFinite(time) ? time : 0);
    const total = Math.max(0, Number.isFinite(duration) ? duration : 0);
    return total > 0 ? `${clamped.toFixed(2)}s / ${total.toFixed(2)}s` : `${clamped.toFixed(2)}s`;
  }

  function syncTransport() {
    const ready = Boolean(player);
    playBtn.disabled = !ready;
    replayBtn.disabled = !ready;
    scrubber.disabled = !ready;
    playText.textContent = playing ? pauseLabel : playLabel;
    if (player) {
      const dur = Math.max(0.1, player.duration || 0.1);
      const now = Math.min(dur, Math.max(0, player.time || 0));
      const label = formatClock(now, dur);
      scrubber.max = dur.toFixed(2);
      scrubber.value = now.toFixed(2);
      scrubber.setAttribute('aria-valuetext', label);
      clock.value = label;
    } else {
      scrubber.value = '0';
      scrubber.setAttribute('aria-valuetext', '0.00s');
      clock.value = '0.00s';
    }
  }

  function stopClockLoop() {
    if (rafId !== undefined) {
      cancelAnimationFrame(rafId);
      rafId = undefined;
    }
  }

  function tickClock() {
    if (!player || !playing) {
      stopClockLoop();
      return;
    }
    const dur = Math.max(0.1, player.duration || 0.1);
    const now = player.time || 0;
    if (now >= dur - 0.005) {
      playing = false;
      player.pause();
      syncTransport();
      stopClockLoop();
      return;
    }
    syncTransport();
    rafId = requestAnimationFrame(tickClock);
  }

  function startPlayback() {
    if (!player) return;
    const dur = Math.max(0.1, player.duration || 0.1);
    if ((player.time || 0) >= dur - 0.02) player.seek(0);
    playing = true;
    player.play();
    syncTransport();
    stopClockLoop();
    rafId = requestAnimationFrame(tickClock);
  }

  function pausePlayback() {
    playing = false;
    player?.pause();
    stopClockLoop();
    syncTransport();
  }

  async function highlightCode(source: string) {
    const token = ++highlightToken;
    codeEl.textContent = source;
    try {
      const sdk = await loadPlayerModule(shell.dataset.module!);
      if (token !== highlightToken) return;
      const ranges = await sdk.highlightLexical?.(source);
      if (!ranges || token !== highlightToken) return;
      const fragment = document.createDocumentFragment();
      let cursor = 0;
      for (const [from, to, role] of ranges) {
        if (to <= cursor) continue;
        const start = Math.max(from, cursor);
        if (start > cursor) fragment.append(source.slice(cursor, start));
        const span = document.createElement('span');
        span.dataset.role = role;
        span.textContent = source.slice(start, to);
        fragment.append(span);
        cursor = to;
      }
      if (cursor < source.length) fragment.append(source.slice(cursor));
      codeEl.replaceChildren(fragment);
    } catch {
      // Plain monospace source remains visible when runtime highlighting is unavailable.
    }
  }

  function updatePanel(item: CatalogItem) {
    badgeEl.textContent = item.categoryLabel;
    counterEl.textContent = `${item.index} / ${totalCount}`;
    titleEl.textContent = item.title;
    descEl.textContent = item.description;
    fileEl.textContent = item.file;
    syntaxEl.textContent = item.syntax;
    if (playgroundLink && basePlaygroundHref) {
      const basePath = basePlaygroundHref.split('?')[0];
      playgroundLink.setAttribute('href', `${basePath}?scene=${encodeURIComponent(item.id)}`);
    }
    for (const card of cards) {
      const selected = card.dataset.catalogCard === item.id;
      card.dataset.selected = String(selected);
      const trigger = card.querySelector<HTMLButtonElement>('[data-catalog-card-trigger]');
      if (trigger) trigger.setAttribute('aria-pressed', String(selected));
    }
    if (announceEl) {
      announceEl.textContent = `${item.index} / ${totalCount} — ${item.title}`;
    }
    void highlightCode(item.source);
  }

  let switchQueue: Promise<void> = Promise.resolve();

  async function mountOrSwitch(item: CatalogItem, autoplay: boolean) {
    const token = ++requestToken;
    pausePlayback();
    shell.dataset.source = item.sourceUrl;
    shell.dataset.title = item.title;
    mount.setAttribute('aria-label', item.title);
    const placeholder = shell.querySelector<HTMLElement>('.catalog-placeholder');
    try {
      if (player && typeof player.loadScene === 'function') {
        const activePlayer = player;
        const loadScene = player.loadScene.bind(activePlayer);
        const nextSwitch: Promise<void> = switchQueue.then(async () => {
          if (token !== requestToken || activePlayer !== player) return;
          await loadScene({
            src: item.sourceUrl,
            source: item.source,
            time: 0,
            title: item.title,
            aspect: '800:450',
          });
        });
        switchQueue = nextSwitch.catch(() => {});
        await nextSwitch;
        if (token !== requestToken) return;
        setPlayerState(shell, 'ready');
        if (placeholder) placeholder.hidden = true;
      } else {
        resetPlayer(shell);
        player = undefined;
        const loaded = await loadPlayer(shell, {initialSource: item.source, initialTime: 0, autoplay});
        if (token !== requestToken) return;
        player = loaded;
      }
      if (token !== requestToken) return;
      player.seek(0);
      syncTransport();
      if (autoplay && !reducedMotion.matches) startPlayback();
    } catch (error) {
      if (token !== requestToken) return;
      resetPlayer(shell);
      player = undefined;
      showPlaybackFailure(shell, error);
      syncTransport();
    }
  }

  function selectItem(item: CatalogItem) {
    current = item;
    updatePanel(item);
    void mountOrSwitch(item, true);
  }

  playBtn.addEventListener('click', () => {
    if (!player) return;
    if (playing) pausePlayback();
    else startPlayback();
  });

  replayBtn.addEventListener('click', () => {
    if (!player) return;
    player.seek(0);
    startPlayback();
  });

  scrubber.addEventListener('input', () => {
    if (!player) return;
    pausePlayback();
    const target = Number(scrubber.value);
    if (Number.isFinite(target)) {
      player.seek(target);
      syncTransport();
    }
  });

  retryBtn?.addEventListener('click', () => {
    void mountOrSwitch(current, true);
  });

  bindCopyButton(copyBtn, () => current.source, {copiedLabel, resetMs: 1600});

  const gridPanel = root.querySelector<HTMLElement>('#catalog-grid-panel');
  const filterTablist = root.querySelector<HTMLElement>('[role="tablist"]') ?? filterTabs[0]?.parentElement;
  if (filterTablist) {
    bindTablist(filterTablist, tab => {
      const filter = tab.dataset.catalogFilter ?? 'all';
      if (gridPanel && tab.id) gridPanel.setAttribute('aria-labelledby', tab.id);
      for (const card of cards) {
        card.hidden = filter !== 'all' && card.dataset.category !== filter;
      }
    });
  }

  for (const card of cards) {
    const trigger = card.querySelector<HTMLButtonElement>('[data-catalog-card-trigger]') ?? card;
    trigger.addEventListener('click', () => {
      const next = items.find(entry => entry.id === card.dataset.catalogCard);
      if (next) selectItem(next);
    });
  }

  reducedMotion.addEventListener('change', () => {
    if (reducedMotion.matches && playing) pausePlayback();
  });

  updatePanel(current);
  void mountOrSwitch(current, !reducedMotion.matches);
}
