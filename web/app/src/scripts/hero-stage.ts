import {editableScene} from './editable-scene';
import {resetPlayer} from './scene';
import {bindTablist} from './ui-controls';

interface HeroPresetMeta {
  num: string;
  id: string;
  title: string;
  duration: number;
  source: string;
  href: string;
  poster: string;
  localized: boolean;
}

const heroRoot = document.querySelector<HTMLElement>('.swiss-hero[data-hero-presets]');
if (heroRoot) {
  let presets: HeroPresetMeta[] = [];
  try {
    presets = JSON.parse(heroRoot.dataset.heroPresets ?? '[]') as HeroPresetMeta[];
  } catch {
    presets = [];
  }
  const presetMap = new Map(presets.map(item => [item.id, item]));
  const strip = heroRoot.querySelector<HTMLElement>('.swiss-key-strip[role="tablist"]');
  const keys = [...heroRoot.querySelectorAll<HTMLButtonElement>('.swiss-key[data-hero-key]')];
  const stageFrame = heroRoot.querySelector<HTMLElement>('[data-hero-stage-frame]');
  const captionLink = heroRoot.querySelector<HTMLAnchorElement>('[data-hero-caption]');
  const captionText = heroRoot.querySelector<HTMLElement>('[data-hero-caption-text]');
  const reducedMotion = window.matchMedia('(prefers-reduced-motion: reduce)');
  const sourceCache = new Map<string, string>();
  let activeId = presets[0]?.id ?? '';
  let switchToken = 0;

  const triggerShutter = () => {
    if (!stageFrame || reducedMotion.matches) return;
    stageFrame.classList.remove('is-shutter');
    void stageFrame.offsetWidth;
    stageFrame.classList.add('is-shutter');
  };

  stageFrame?.addEventListener('animationend', () => {
    stageFrame.classList.remove('is-shutter');
  });

  const applyPresetUi = (preset: HeroPresetMeta) => {
    keys.forEach(btn => {
      const isCurrent = btn.dataset.heroKey === preset.id;
      btn.classList.toggle('is-active', isCurrent);
      btn.setAttribute('aria-selected', isCurrent ? 'true' : 'false');
      btn.tabIndex = isCurrent ? 0 : -1;
    });
    if (captionLink) captionLink.href = preset.href;
    if (captionText) captionText.textContent = preset.title;
    const posterImg = stageFrame?.querySelector<HTMLImageElement>('.scene-poster img');
    if (posterImg && preset.poster) posterImg.src = preset.poster;
    const timelineInput = stageFrame?.querySelector<HTMLInputElement>('.timeline-input');
    if (timelineInput) timelineInput.max = String(preset.duration);
    triggerShutter();
  };

  const selectPreset = async (tab: HTMLElement) => {
    const presetId = tab.dataset.heroKey ?? '';
    const preset = presetMap.get(presetId);
    if (!preset || preset.id === activeId) return;

    const sample = stageFrame?.querySelector<HTMLElement>('[data-sample]');
    if (!sample) return;

    const token = ++switchToken;
    activeId = preset.id;
    applyPresetUi(preset);

    try {
      let sourceText = sourceCache.get(preset.source);
      if (sourceText === undefined) {
        const response = await fetch(preset.source);
        if (!response.ok) throw new Error(`HTTP ${response.status}`);
        sourceText = await response.text();
        sourceCache.set(preset.source, sourceText);
      }
      if (token !== switchToken) return;

      editableScene(sample).replaceScene({
        id: preset.id,
        path: preset.source,
        title: preset.title,
        canonical: sourceText,
        source: sourceText,
      });
    } catch {
      // Clear any stale live canvas so the updated poster and caption link stay in sync.
      if (token !== switchToken) return;
      editableScene(sample).pause();
      const shell = stageFrame?.querySelector<HTMLElement>('.scene-shell');
      if (shell) resetPlayer(shell);
    }
  };

  if (strip) {
    bindTablist(strip, tab => {
      void selectPreset(tab);
    });
  }

  const heroSample = stageFrame?.querySelector<HTMLElement>('[data-sample]');
  if (heroSample) {
    const heroApi = editableScene(heroSample);
    let pausedByObserver = false;
    heroSample.addEventListener('scene-interaction', () => {
      pausedByObserver = false;
    });
    const observer = new IntersectionObserver(entries => {
      for (const entry of entries) {
        if (entry.isIntersecting) {
          if (pausedByObserver && heroApi.loaded && !reducedMotion.matches) {
            pausedByObserver = false;
            heroApi.play();
          }
        } else if (heroApi.playing) {
          pausedByObserver = true;
          heroApi.pause();
        }
      }
    }, {threshold: 0.25});
    observer.observe(heroSample.querySelector<HTMLElement>('.scene-surface') ?? heroSample);
  }
}
