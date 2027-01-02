import {createPreviewPlayer} from './preview-player';
import {bindTablist} from './ui-controls';

export function initEditorialSpreads(
  doc: ParentNode = document,
  createPreview: typeof createPreviewPlayer = createPreviewPlayer,
): void {
  const root = doc.querySelector<HTMLElement>('[data-swiss-index]');
  if (!root) return;

  const tablist = root.querySelector<HTMLElement>('.swiss-table-body[role="tablist"]');
  const rows = [...root.querySelectorAll<HTMLButtonElement>('[data-index-row]')];
  const posterImg = root.querySelector<HTMLImageElement>('[data-stage-poster]');
  const mount = root.querySelector<HTMLElement>('[data-stage-mount]');
  const mediaBox = root.querySelector<HTMLAnchorElement>('[data-stage-link]');
  const titleEl = root.querySelector<HTMLElement>('[data-stage-title]');
  const descEl = root.querySelector<HTMLElement>('[data-stage-desc]');
  const ctaEl = root.querySelector<HTMLAnchorElement>('[data-stage-cta]');
  const ctaLabel = root.querySelector<HTMLElement>('[data-stage-cta-label]');
  const scrubFill = root.querySelector<HTMLElement>('[data-scrub-fill]');
  const moduleUrl = mount?.dataset.module;
  const reduced = matchMedia('(prefers-reduced-motion: reduce)').matches;

  const preview = moduleUrl ? createPreview(moduleUrl) : null;
  let inView = false;
  let scrubbing = false;
  let activePointerId: number | null = null;
  let didTouchScrub = false;
  let switchToken = 0;
  let switchTimer: number | undefined;
  let rafId: number | undefined;

  const stopProgress = () => {
    if (rafId !== undefined) {
      cancelAnimationFrame(rafId);
      rafId = undefined;
    }
  };

  const tickProgress = () => {
    rafId = undefined;
    if (!preview || !preview.player || !inView || scrubbing || reduced) return;
    if (scrubFill && preview.duration > 0) {
      const ratio = Math.max(0, Math.min(1, preview.time / preview.duration));
      scrubFill.style.transform = `scaleX(${ratio.toFixed(4)})`;
    }
    rafId = requestAnimationFrame(tickProgress);
  };

  const syncPlayback = () => {
    if (!preview?.player) return;
    if (!reduced && inView && !scrubbing && mount?.classList.contains('is-ready')) {
      preview.play();
      if (rafId === undefined) rafId = requestAnimationFrame(tickProgress);
    } else {
      preview.pause();
      stopProgress();
    }
  };

  const loadSceneForRow = async (row: HTMLButtonElement, token: number) => {
    const src = row.dataset.source;
    if (!src || !mount || !preview) return;
    if (preview.player && preview.loadedSrc === src) {
      mount.classList.add('is-ready');
      syncPlayback();
      return;
    }
    try {
      const loaded = await preview.load(
        mount,
        {
          src,
          title: row.dataset.title ?? '',
          aspect: row.dataset.aspect ?? '16:9',
          fit: 'cover',
          initialTime: 0,
        },
        {autoplay: !reduced && inView && !scrubbing, timeoutMs: 15_000},
      );
      if (token !== switchToken || !loaded) {
        if (token === switchToken) mount.classList.remove('is-ready');
        return;
      }
      if (scrubFill) scrubFill.style.transform = 'scaleX(0)';
      mount.classList.add('is-ready');
      syncPlayback();
    } catch {
      if (token === switchToken) {
        mount.classList.remove('is-ready');
      }
    }
  };

  const scheduleLoad = (row: HTMLButtonElement, delayMs: number) => {
    const token = ++switchToken;
    if (switchTimer !== undefined) {
      window.clearTimeout(switchTimer);
      switchTimer = undefined;
    }
    const run = () => {
      switchTimer = undefined;
      void loadSceneForRow(row, token);
    };
    if (delayMs <= 0) run();
    else switchTimer = window.setTimeout(run, delayMs);
  };

  const activate = (row: HTMLButtonElement) => {
    const targetSrc = row.dataset.source ?? '';
    rows.forEach(r => {
      const isActive = r === row;
      r.classList.toggle('is-active', isActive);
      r.setAttribute('aria-selected', isActive ? 'true' : 'false');
      r.tabIndex = isActive ? 0 : -1;
    });
    if (titleEl) titleEl.textContent = row.dataset.title ?? '';
    if (descEl) descEl.textContent = row.dataset.desc ?? '';
    if (ctaEl && row.dataset.href) ctaEl.href = row.dataset.href;
    if (mediaBox && row.dataset.href) {
      mediaBox.href = row.dataset.href;
      mediaBox.setAttribute('aria-label', row.dataset.title ?? '');
    }
    if (ctaLabel) ctaLabel.textContent = row.dataset.cta ?? '';
    if (posterImg && row.dataset.poster) posterImg.src = row.dataset.poster;

    if (preview && targetSrc && targetSrc !== preview.loadedSrc) {
      mount?.classList.remove('is-ready');
      preview.pause();
      stopProgress();
      if (scrubFill) scrubFill.style.transform = 'scaleX(0)';
      scheduleLoad(row, 90);
    } else if (preview?.player && targetSrc) {
      mount?.classList.add('is-ready');
      syncPlayback();
    }
  };

  if (tablist) {
    bindTablist(tablist, tab => activate(tab as HTMLButtonElement));
  }

  rows.forEach(row => {
    row.addEventListener('mouseenter', () => activate(row));
    row.addEventListener('focus', () => activate(row));
  });

  if (mount && mediaBox && preview) {
    let userScrolled = window.scrollY > 0;
    const maybeLoadActive = () => {
      if (!inView || !userScrolled) return;
      const active = rows.find(r => r.classList.contains('is-active')) ?? rows[0];
      if (active) scheduleLoad(active, 0);
    };
    const onScroll = () => {
      if (window.scrollY <= 0) return;
      userScrolled = true;
      window.removeEventListener('scroll', onScroll);
      maybeLoadActive();
    };
    if (!userScrolled) {
      window.addEventListener('scroll', onScroll, {passive: true});
    }
    const io = new IntersectionObserver((entries) => {
      for (const entry of entries) {
        inView = entry.isIntersecting;
        if (inView) {
          maybeLoadActive();
        } else {
          preview.pause();
          stopProgress();
        }
      }
    }, {threshold: 0.15});
    io.observe(root);

    const scrubAtClientX = (clientX: number) => {
      if (!preview.player || !preview.duration || !Number.isFinite(preview.duration)) return;
      if (!mount.classList.contains('is-ready')) return;
      scrubbing = true;
      stopProgress();
      const rect = mediaBox.getBoundingClientRect();
      if (rect.width <= 0) return;
      const ratio = Math.max(0, Math.min(1, (clientX - rect.left) / rect.width));
      const targetTime = ratio * preview.duration;
      preview.pause();
      preview.seek(targetTime);
      if (scrubFill) scrubFill.style.transform = `scaleX(${ratio.toFixed(4)})`;
    };

    const endScrub = () => {
      activePointerId = null;
      if (!scrubbing) return;
      scrubbing = false;
      syncPlayback();
    };

    mediaBox.addEventListener('pointerdown', (e) => {
      if (e.pointerType !== 'mouse') {
        activePointerId = e.pointerId;
        didTouchScrub = false;
      }
    });

    mediaBox.addEventListener('pointermove', (e) => {
      if (e.pointerType === 'mouse') {
        scrubAtClientX(e.clientX);
      } else if (activePointerId === e.pointerId) {
        didTouchScrub = true;
        scrubAtClientX(e.clientX);
      }
    });

    mediaBox.addEventListener('mousemove', (e) => {
      if (e.isTrusted && 'PointerEvent' in window) return;
      scrubAtClientX(e.clientX);
    });

    mediaBox.addEventListener('pointerup', endScrub);
    mediaBox.addEventListener('pointercancel', endScrub);
    mediaBox.addEventListener('pointerleave', endScrub);
    mediaBox.addEventListener('mouseleave', endScrub);
    mediaBox.addEventListener('click', (e) => {
      if (didTouchScrub) {
        e.preventDefault();
        didTouchScrub = false;
      }
    });
  }

}

if (typeof document !== 'undefined') {
  initEditorialSpreads();
}
