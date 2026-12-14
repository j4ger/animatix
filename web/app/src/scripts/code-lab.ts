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
    const posterImg = sample.querySelector<HTMLImageElement>('.scene-poster img');
    const editor = sample.querySelector<HTMLTextAreaElement>('textarea')!;
    const sliders = [0, 1].map(index => ({
      label: labRoot.querySelector<HTMLElement>(`[data-lab-control="${index}"] [data-lab-control-label]`)!,
      output: labRoot.querySelector<HTMLOutputElement>(`[data-lab-control="${index}"] [data-lab-control-value]`)!,
      input: labRoot.querySelector<HTMLInputElement>(`[data-lab-slider="${index}"]`)!,
    }));

    const api = editableScene(sample);
    let currentScene = scenes[0];

    function formatValue(value: number, unit = '') {
      const rounded = Number.isInteger(value) ? String(value) : String(Number(value.toFixed(2)));
      return `${rounded}${unit}`;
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

    sliders.forEach((slot, index) => {
      slot.input.addEventListener('input', () => {
        const control = currentScene.controls[index];
        slot.output.value = formatValue(Number(slot.input.value), control.unit);
      });
      slot.input.addEventListener('change', async () => {
        const control = currentScene.controls[index];
        const nextValue = Number(slot.input.value);
        slot.output.value = formatValue(nextValue, control.unit);
        await api.mount(false);
        await api.changeParameter(control.name, nextValue, 0);
      });
    });

    sample.addEventListener('scene-controls', syncSlidersFromSource);

    // Lazily warm up the CodeLab GPU preview when scrolled near, while keeping initial page load at 1 player.
    const heroSample = document.querySelector<HTMLElement>('.hero-stage [data-sample]');
    const heroApi = heroSample ? editableScene(heroSample) : undefined;
    const warmLab = () => {
      api.enableHighlight();
      if (!api.loaded) void api.mount(false);
      heroApi?.pause();
    };
    let scrolled = window.scrollY > 0;
    const observer = new IntersectionObserver(entries => {
      for (const entry of entries) {
        if (entry.target === labRoot && entry.isIntersecting) {
          if (scrolled) warmLab();
        } else if (heroSample && entry.target === heroSample && !entry.isIntersecting) {
          heroApi?.pause();
        }
      }
    }, {threshold: 0.15});
    observer.observe(labRoot);
    if (heroSample) observer.observe(heroSample);
    if (!scrolled) {
      window.addEventListener('scroll', () => {
        scrolled = true;
        const rect = labRoot.getBoundingClientRect();
        if (rect.top < window.innerHeight * 0.85 && rect.bottom > 0) warmLab();
      }, {once: true, passive: true});
    }
  }
}
