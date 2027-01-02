import {createPreviewPlayer} from './preview-player';

export function initShowcasePreview(
  doc: ParentNode = document,
  createPreview: typeof createPreviewPlayer = createPreviewPlayer,
): void {
  const page = doc.querySelector<HTMLElement>('.showcase-page[data-player-module]');
  const moduleUrl = page?.dataset.playerModule;
  const reducedMotion = window.matchMedia('(prefers-reduced-motion: reduce)');
  const cards = [...doc.querySelectorAll<HTMLElement>('.showcase-card[data-preview-source]')];
  if (!moduleUrl || !cards.length) return;

  const preview = createPreview(moduleUrl);
  let activeCard: HTMLElement | null = null;
  let hoverToken = 0;
  let intentTimer: number | undefined;
  let rafId: number | undefined;

  const progressBar = document.createElement('div');
  progressBar.className = 'showcase-preview-progress';
  progressBar.setAttribute('aria-hidden', 'true');
  progressBar.hidden = true;
  const progressFill = document.createElement('div');
  progressFill.className = 'showcase-preview-progress-fill';
  progressBar.append(progressFill);

  const stopProgress = () => {
    if (rafId !== undefined) {
      cancelAnimationFrame(rafId);
      rafId = undefined;
    }
  };

  const tickProgress = () => {
    rafId = undefined;
    if (!activeCard || !preview.player) return;
    if (preview.duration > 0 && Number.isFinite(preview.duration)) {
      const ratio = Math.min(1, Math.max(0, preview.time / preview.duration));
      progressFill.style.transform = `scaleX(${ratio})`;
    }
    rafId = requestAnimationFrame(tickProgress);
  };

  const stopPreview = (card?: HTMLElement) => {
    if (card && activeCard && activeCard !== card) return;
    hoverToken += 1;
    if (intentTimer !== undefined) {
      window.clearTimeout(intentTimer);
      intentTimer = undefined;
    }
    stopProgress();
    activeCard?.classList.remove('is-previewing');
    activeCard = null;
    preview.hide();
    progressBar.hidden = true;
    progressFill.style.transform = 'scaleX(0)';
  };

  const startPreview = async (card: HTMLElement, token: number) => {
    if (reducedMotion.matches) return;
    const thumb = card.querySelector<HTMLElement>('.showcase-thumb');
    const src = card.dataset.previewSource;
    if (!thumb || !src) return;
    const title = card.dataset.previewTitle ?? '';
    const aspect = card.dataset.previewAspect ?? '16:9';

    activeCard = card;
    if (progressBar.parentElement !== thumb) thumb.append(progressBar);
    progressBar.hidden = false;
    progressFill.style.transform = 'scaleX(0)';

    try {
      await preview.fetchSource(src);
      if (token !== hoverToken) return;
      const loaded = await preview.load(
        thumb,
        {src, title, aspect, initialTime: 0},
        {autoplay: true},
      );
      if (token !== hoverToken || !loaded) {
        if (token === hoverToken) stopPreview(card);
        return;
      }
      card.classList.add('is-previewing');
      if (preview.player) {
        preview.player.classList.add('showcase-preview-player', 'is-ready');
        preview.player.setAttribute('aria-hidden', 'true');
        preview.player.tabIndex = -1;
      }
      thumb.append(progressBar);
      stopProgress();
      rafId = requestAnimationFrame(tickProgress);
    } catch {
      if (token === hoverToken) stopPreview(card);
    }
  };

  cards.forEach(card => {
    const src = card.dataset.previewSource;
    if (!src) return;

    card.addEventListener('pointerenter', event => {
      if (event.pointerType !== 'mouse' || reducedMotion.matches) return;
      const token = ++hoverToken;
      if (intentTimer !== undefined) window.clearTimeout(intentTimer);
      intentTimer = window.setTimeout(() => {
        intentTimer = undefined;
        void startPreview(card, token);
      }, 220);
    });

    card.addEventListener('pointerleave', () => stopPreview(card));
    card.addEventListener('pointercancel', () => stopPreview(card));
    card.addEventListener('blur', () => stopPreview(card));
  });

  window.addEventListener('pagehide', () => stopPreview());
  document.addEventListener('visibilitychange', () => {
    if (document.hidden) stopPreview();
  });
  window.addEventListener('scroll', () => stopPreview(), {passive: true});

}

if (typeof document !== 'undefined') {
  initShowcasePreview();
}
