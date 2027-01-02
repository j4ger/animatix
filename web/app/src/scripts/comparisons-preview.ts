import {createPreviewPlayer} from './preview-player';

export function initComparisonsPreview(
  doc: ParentNode = document,
  createPreview: typeof createPreviewPlayer = createPreviewPlayer,
): void {
  const page = doc.querySelector<HTMLElement>('.compare-page[data-player-module]');
  const moduleUrl = page?.dataset.playerModule;
  const reducedMotion = window.matchMedia('(prefers-reduced-motion: reduce)');
  const cards = [...doc.querySelectorAll<HTMLElement>('.compare-card[data-preview-source]')];
  if (!moduleUrl || !cards.length) return;

  const preview = createPreview(moduleUrl);
  let activeCard: HTMLElement | null = null;
  let hoverTimer = 0;
  let requestToken = 0;

  const stopPreview = (card?: HTMLElement) => {
    if (card && activeCard && activeCard !== card) return;
    window.clearTimeout(hoverTimer);
    requestToken++;
    preview.hide();
    if (activeCard) {
      activeCard.classList.remove('is-previewing');
      activeCard = null;
    }
  };

  const startPreview = async (card: HTMLElement) => {
    if (reducedMotion.matches) return;
    const src = card.dataset.previewSource;
    const thumb = card.querySelector<HTMLElement>('.compare-thumb');
    if (!src || !thumb) return;
    const token = ++requestToken;
    if (activeCard && activeCard !== card) {
      activeCard.classList.remove('is-previewing');
    }
    activeCard = card;
    const aspect = card.dataset.previewAspect ?? '16:9';
    const isPortrait = aspect === '9:16' || thumb.classList.contains('compare-thumb-portrait');
    try {
      const loaded = await preview.load(
        thumb,
        {
          src,
          title: card.dataset.previewTitle ?? '',
          aspect,
          fit: isPortrait ? 'contain' : undefined,
          initialTime: 0,
        },
        {autoplay: true},
      );
      if (token !== requestToken || !loaded) {
        if (token === requestToken) stopPreview(card);
        return;
      }
      if (preview.player) {
        preview.player.classList.add('compare-hover-player');
        preview.player.setAttribute('aria-hidden', 'true');
        preview.player.tabIndex = -1;
      }
      card.classList.add('is-previewing');
    } catch {
      if (token === requestToken) stopPreview(card);
    }
  };

  for (const card of cards) {
    card.addEventListener('pointerenter', (e) => {
      if (e.pointerType !== 'mouse' || reducedMotion.matches) return;
      window.clearTimeout(hoverTimer);
      hoverTimer = window.setTimeout(() => { void startPreview(card); }, 180);
    });
    card.addEventListener('pointerleave', () => stopPreview(card));
    card.addEventListener('pointercancel', () => stopPreview(card));
    card.addEventListener('blur', () => stopPreview(card));
  }

  window.addEventListener('pagehide', () => stopPreview());
  document.addEventListener('visibilitychange', () => {
    if (document.hidden) stopPreview();
  });
  window.addEventListener('scroll', () => stopPreview(), {passive: true});

}

if (typeof document !== 'undefined') {
  initComparisonsPreview();
}
