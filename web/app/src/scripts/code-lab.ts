import {numericDefault} from '../lib/overrides';
import {editableScene} from './editable-scene';

interface ControlSpec {
  name: string;
  label: string;
  min: number;
  max: number;
  step: number;
  defaultValue: number;
  unit?: string;
}

interface LabSceneSpec {
  id: string;
  tab: string;
  title: string;
  duration: number;
  path: string;
  playgroundUrl: string;
  source: string;
  controls: [ControlSpec, ControlSpec];
}

const labRoot = document.querySelector<HTMLElement>('[data-code-lab]');
if (labRoot) {
  const payloadEl = labRoot.querySelector<HTMLScriptElement>('[data-lab-scenes]');
  const sample = labRoot.querySelector<HTMLElement>('[data-sample]');
  if (payloadEl?.textContent && sample) {
    const scenes = JSON.parse(payloadEl.textContent) as LabSceneSpec[];
    const tabs = [...labRoot.querySelectorAll<HTMLButtonElement>('[data-lab-tab]')];
    const playgroundLink = labRoot.querySelector<HTMLAnchorElement>('[data-lab-playground]');
    const copyBtn = labRoot.querySelector<HTMLButtonElement>('[data-lab-copy]');
    const downloadBtn = labRoot.querySelector<HTMLButtonElement>('[data-lab-download]');
    const posterImg = sample.querySelector<HTMLImageElement>('.scene-poster img');
    const editor = sample.querySelector<HTMLTextAreaElement>('textarea')!;
    const sliders = [0, 1].map(index => ({
      label: labRoot.querySelector<HTMLElement>(`[data-lab-control="${index}"] [data-lab-control-label]`)!,
      output: labRoot.querySelector<HTMLOutputElement>(`[data-lab-control="${index}"] [data-lab-control-value]`)!,
      input: labRoot.querySelector<HTMLInputElement>(`[data-lab-slider="${index}"]`)!,
    }));

    const api = editableScene(sample);
    let currentScene = scenes[0];
    let pendingSlider: {name: string; value: number} | undefined;
    let sliderTimer: number | undefined;
    let sliderRaf: number | undefined;
    let sliderRunning = false;
    let lastDispatchAt = 0;
    let copyResetTimer: number | undefined;

    function formatValue(value: number, unit = '') {
      const rounded = Number.isInteger(value) ? String(value) : String(Number(value.toFixed(2)));
      return `${rounded}${unit}`;
    }

    function clearPendingSlider() {
      pendingSlider = undefined;
      if (sliderTimer !== undefined) {
        window.clearTimeout(sliderTimer);
        sliderTimer = undefined;
      }
      if (sliderRaf !== undefined) {
        cancelAnimationFrame(sliderRaf);
        sliderRaf = undefined;
      }
    }

    async function flushSliderUpdate() {
      if (sliderRunning || !pendingSlider) return;
      const next = pendingSlider;
      pendingSlider = undefined;
      sliderRunning = true;
      lastDispatchAt = performance.now();
      try {
        await api.mount(false);
        await api.changeParameter(next.name, next.value, 0);
      } finally {
        sliderRunning = false;
        if (pendingSlider) scheduleSliderUpdate(false);
      }
    }

    function scheduleSliderUpdate(immediate = false) {
      if (sliderTimer !== undefined) {
        window.clearTimeout(sliderTimer);
        sliderTimer = undefined;
      }
      if (sliderRaf !== undefined) {
        cancelAnimationFrame(sliderRaf);
        sliderRaf = undefined;
      }
      if (immediate) {
        void flushSliderUpdate();
        return;
      }
      const elapsed = performance.now() - lastDispatchAt;
      const delay = Math.max(0, 60 - elapsed);
      if (delay === 0) {
        sliderRaf = requestAnimationFrame(() => {
          sliderRaf = undefined;
          void flushSliderUpdate();
        });
      } else {
        sliderTimer = window.setTimeout(() => {
          sliderTimer = undefined;
          sliderRaf = requestAnimationFrame(() => {
            sliderRaf = undefined;
            void flushSliderUpdate();
          });
        }, delay);
      }
    }

    function syncSlidersFromSource() {
      currentScene.controls.forEach((control, index) => {
        const slot = sliders[index];
        if (!slot) return;
        const parsed = numericDefault(editor.value, control.name);
        const value = Number.isFinite(parsed) ? parsed : control.defaultValue;
        slot.input.value = String(value);
        slot.output.value = formatValue(value, control.unit);
      });
    }

    function applyControlMeta(scene: LabSceneSpec) {
      scene.controls.forEach((control, index) => {
        const slot = sliders[index];
        if (!slot) return;
        slot.label.textContent = control.label;
        slot.input.name = control.name;
        slot.input.min = String(control.min);
        slot.input.max = String(control.max);
        slot.input.step = String(control.step);
        slot.input.value = String(control.defaultValue);
        slot.output.value = formatValue(control.defaultValue, control.unit);
      });
    }

    function posterUrlFor(id: string) {
      if (!posterImg) return;
      posterImg.src = posterImg.src.replace(/\/micro-[a-z-]+\.webp(?:\?.*)?$/, `/${id}.webp`);
    }

    function selectScene(scene: LabSceneSpec) {
      if (scene.id === currentScene.id && api.loaded) return;
      clearPendingSlider();
      currentScene = scene;
      for (const tab of tabs) {
        const active = tab.dataset.labTab === scene.id;
        tab.setAttribute('aria-selected', String(active));
        tab.tabIndex = active ? 0 : -1;
      }
      if (playgroundLink) playgroundLink.href = scene.playgroundUrl;
      posterUrlFor(scene.id);
      applyControlMeta(scene);
      api.enableHighlight();
      api.replaceScene({
        id: scene.id,
        path: scene.path,
        title: scene.title,
        canonical: scene.source,
        source: scene.source,
      });
    }

    tabs.forEach((tab, index) => {
      tab.addEventListener('click', () => {
        const target = scenes.find(item => item.id === tab.dataset.labTab);
        if (target) selectScene(target);
      });
      tab.addEventListener('keydown', event => {
        const keys: Record<string, number> = {ArrowLeft: index - 1, ArrowRight: index + 1, Home: 0, End: tabs.length - 1};
        if (!Object.hasOwn(keys, event.key)) return;
        event.preventDefault();
        const next = tabs[(keys[event.key] + tabs.length) % tabs.length];
        const target = scenes.find(item => item.id === next.dataset.labTab);
        if (target) selectScene(target);
        next.focus();
      });
    });

    const prewarmPlayer = () => {
      api.enableHighlight();
      if (!api.loaded) void api.mount(false);
    };

    sliders.forEach((slot, index) => {
      slot.input.addEventListener('pointerdown', prewarmPlayer);
      slot.input.addEventListener('focus', prewarmPlayer);
      slot.input.addEventListener('input', () => {
        const control = currentScene.controls[index];
        const nextValue = Number(slot.input.value);
        slot.output.value = formatValue(nextValue, control.unit);
        pendingSlider = {name: control.name, value: nextValue};
        scheduleSliderUpdate(false);
      });
      slot.input.addEventListener('change', () => {
        const control = currentScene.controls[index];
        const nextValue = Number(slot.input.value);
        slot.output.value = formatValue(nextValue, control.unit);
        pendingSlider = {name: control.name, value: nextValue};
        scheduleSliderUpdate(true);
      });
    });

    if (copyBtn) {
      const defaultLabel = copyBtn.textContent?.trim() ?? 'Copy .amx';
      copyBtn.addEventListener('click', async () => {
        try {
          await navigator.clipboard.writeText(editor.value);
          copyBtn.textContent = copyBtn.dataset.copiedLabel ?? 'Copied';
          copyBtn.setAttribute('data-copied', '');
          if (copyResetTimer !== undefined) window.clearTimeout(copyResetTimer);
          copyResetTimer = window.setTimeout(() => {
            copyBtn.textContent = defaultLabel;
            copyBtn.removeAttribute('data-copied');
            copyResetTimer = undefined;
          }, 1500);
        } catch {}
      });
    }

    if (downloadBtn) {
      downloadBtn.addEventListener('click', () => {
        const blob = new Blob([editor.value], {type: 'text/plain;charset=utf-8'});
        const blobUrl = URL.createObjectURL(blob);
        const link = document.createElement('a');
        link.href = blobUrl;
        link.download = `${currentScene.id}.amx`;
        document.body.append(link);
        link.click();
        link.remove();
        window.setTimeout(() => URL.revokeObjectURL(blobUrl), 0);
      });
    }

    sample.addEventListener('scene-controls', syncSlidersFromSource);

    // Lazily warm up the CodeLab GPU preview when scrolled near, while keeping initial page load at 1 player.
    const heroSample = document.querySelector<HTMLElement>('.hero-stage [data-sample]');
    const heroApi = heroSample ? editableScene(heroSample) : undefined;
    const observer = new IntersectionObserver(entries => {
      for (const entry of entries) {
        if (entry.target === sample && entry.isIntersecting && window.scrollY > 250) {
          api.enableHighlight();
          if (!api.loaded) void api.mount(false);
          heroApi?.pause();
        } else if (heroSample && entry.target === heroSample && !entry.isIntersecting) {
          heroApi?.pause();
        }
      }
    }, {threshold: 0.35});
    observer.observe(sample);
    if (heroSample) observer.observe(heroSample);
  }
}
