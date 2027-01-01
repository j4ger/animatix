import type {editableScene} from './editable-scene';

export interface SliderControlSpec {
  name: string;
  label: string;
  min: number;
  max: number;
  step: number;
  defaultValue: number;
  unit?: string;
}

interface TopLevelScalar {
  name: string;
  value: number;
  line: number;
  comment: string;
}

const TOP_LEVEL_SCALAR_RE = /^let\s+([A-Za-z_][A-Za-z0-9_]*)\s*=\s*(-?\d+(?:\.\d+)?)(?:deg|rad|px|%|ms|s)?\s*(?:\/\/([^\r]*))?\r?$/;
const RANGE_HINT_RE = /(-?\d+(?:\.\d+)?)\s*\.\.\s*(-?\d+(?:\.\d+)?)(?:\s+step\s+(\d+(?:\.\d+)?))?/;

function formatNumber(value: number): string {
  if (!Number.isFinite(value)) return '0';
  return Number.isInteger(value) ? String(value) : String(Number(value.toFixed(3)));
}

function formatDisplay(value: number, unit = ''): string {
  const rounded = Number.isInteger(value) ? String(value) : String(Number(value.toFixed(2)));
  return `${rounded}${unit}`;
}

function updateBraceDepth(line: string, state: {depth: number; inBlockComment: boolean}) {
  let i = 0;
  let inString = false;
  while (i < line.length) {
    const ch = line[i];
    const next = line[i + 1];
    if (state.inBlockComment) {
      if (ch === '*' && next === '/') {
        state.inBlockComment = false;
        i += 2;
        continue;
      }
      i++;
      continue;
    }
    if (inString) {
      if (ch === '\\') {
        i += 2;
        continue;
      }
      if (ch === '"') inString = false;
      i++;
      continue;
    }
    if (ch === '/' && next === '/') break;
    if (ch === '/' && next === '*') {
      state.inBlockComment = true;
      i += 2;
      continue;
    }
    if (ch === '"') {
      inString = true;
      i++;
      continue;
    }
    if (ch === '{') state.depth++;
    else if (ch === '}') state.depth = Math.max(0, state.depth - 1);
    i++;
  }
}

export function scanTopLevelScalars(source: string): TopLevelScalar[] {
  const lines = source.split('\n');
  const found: TopLevelScalar[] = [];
  const seen = new Set<string>();
  const state = {depth: 0, inBlockComment: false};

  for (let idx = 0; idx < lines.length; idx++) {
    const line = lines[idx];
    const atTopLevel = state.depth === 0 && !state.inBlockComment;
    if (atTopLevel && !line.startsWith(' ') && !line.startsWith('\t')) {
      const match = TOP_LEVEL_SCALAR_RE.exec(line);
      if (match) {
        const name = match[1];
        const value = Number(match[2]);
        if (Number.isFinite(value) && !seen.has(name)) {
          seen.add(name);
          found.push({name, value, line: idx + 1, comment: match[3] ?? ''});
        }
      }
    }
    updateBraceDepth(line, state);
  }
  return found;
}

export function replaceTopLevelScalar(source: string, name: string, value: number): string | null {
  if (!Number.isFinite(value)) return null;
  const lines = source.split('\n');
  const state = {depth: 0, inBlockComment: false};
  const escaped = name.replace(/[.*+?^${}()|[\]\\]/g, '\\$&');
  const pattern = new RegExp(`^(let\\s+${escaped}\\s*=\\s*)(-?\\d+(?:\\.\\d+)?)((?:deg|rad|px|%|ms|s)?\\s*(?:\\/\\/[^\\r]*)?\\r?)$`);

  for (let idx = 0; idx < lines.length; idx++) {
    const line = lines[idx];
    const atTopLevel = state.depth === 0 && !state.inBlockComment;
    if (atTopLevel && !line.startsWith(' ') && !line.startsWith('\t')) {
      const match = pattern.exec(line);
      if (match) {
        lines[idx] = `${match[1]}${formatNumber(value)}${match[3]}`;
        return lines.join('\n');
      }
    }
    updateBraceDepth(line, state);
  }
  return null;
}

function inferControl(scalar: TopLevelScalar): SliderControlSpec {
  const hint = RANGE_HINT_RE.exec(scalar.comment);
  if (hint) {
    const min = Number(hint[1]);
    const max = Number(hint[2]);
    if (Number.isFinite(min) && Number.isFinite(max) && max > min) {
      const parsedStep = hint[3] ? Number(hint[3]) : NaN;
      const step = Number.isFinite(parsedStep) && parsedStep > 0
        ? parsedStep
        : Number(((max - min) / 40).toPrecision(2));
      return {
        name: scalar.name,
        label: scalar.name,
        min,
        max,
        step,
        defaultValue: scalar.value,
      };
    }
  }

  const v = scalar.value;
  let min: number;
  let max: number;
  let step: number;
  if (v === 0) {
    min = -10;
    max = 10;
    step = 0.5;
  } else if (v > 0) {
    min = 0;
    max = Number.isInteger(v) ? Math.max(v * 2, 10) : Number((v * 2).toFixed(2));
    step = Number.isInteger(v) ? (v <= 10 ? 0.5 : 1) : (v < 1 ? 0.05 : 0.1);
  } else {
    const span = Number((Math.abs(v) * 2).toFixed(2));
    min = -span;
    max = span;
    step = Math.abs(v) < 1 ? 0.05 : 0.5;
  }

  return {
    name: scalar.name,
    label: scalar.name,
    min,
    max,
    step,
    defaultValue: v,
  };
}

export function initPlaygroundSliders(
  sample: HTMLElement,
  api: ReturnType<typeof editableScene>,
  curatedByScene: ReadonlyMap<string, readonly SliderControlSpec[]>,
) {
  const container = sample.querySelector<HTMLElement>('[data-param-sliders]');
  const editor = sample.querySelector<HTMLTextAreaElement>('textarea');
  if (!container || !editor) return;

  const reducedMotion = window.matchMedia('(prefers-reduced-motion: reduce)');
  const pulseTimers = new WeakMap<HTMLElement, number>();
  let activeControls: SliderControlSpec[] = [];
  let sliderSlots: {control: SliderControlSpec; input: HTMLInputElement; output: HTMLOutputElement}[] = [];
  let pendingSlider: {name: string; value: number} | undefined;
  let sliderTimer: number | undefined;
  let sliderRaf: number | undefined;
  let sliderRunning = false;
  let lastDispatchAt = 0;
  let lastPulseName: string | null = null;
  let lastPulseAt = 0;

  function clearPending() {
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

  function pulseControlLine(controlName: string) {
    if (reducedMotion.matches) return;
    const scalar = scanTopLevelScalars(editor!.value).find(item => item.name === controlName);
    if (!scalar) return;
    const lineEl = sample.querySelector<HTMLElement>(
      `.source-editor .source-guide-line[data-line="${scalar.line}"], .source-editor .source-line[data-line="${scalar.line}"]`,
    );
    if (!lineEl) return;
    const existing = pulseTimers.get(lineEl);
    if (existing !== undefined) window.clearTimeout(existing);
    lineEl.classList.remove('is-line-pulsed');
    void lineEl.offsetWidth;
    lineEl.classList.add('is-line-pulsed');
    const timer = window.setTimeout(() => {
      lineEl.classList.remove('is-line-pulsed');
      pulseTimers.delete(lineEl);
    }, 320);
    pulseTimers.set(lineEl, timer);
  }

  async function flushSliderUpdate() {
    if (sliderRunning || !pendingSlider) return;
    const next = pendingSlider;
    pendingSlider = undefined;
    const updated = replaceTopLevelScalar(editor!.value, next.name, next.value);
    if (updated === null || updated === editor!.value) return;
    sliderRunning = true;
    lastDispatchAt = performance.now();
    try {
      await api.applyEditedSource(updated);
    } finally {
      sliderRunning = false;
      if (pendingSlider) scheduleSliderUpdate(false);
    }
  }

  function scheduleSliderUpdate(immediate: boolean) {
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

  function syncValuesFromSource() {
    if (sliderSlots.length === 0) return;
    const scalars = new Map(scanTopLevelScalars(editor!.value).map(item => [item.name, item.value]));
    for (const slot of sliderSlots) {
      const value = scalars.get(slot.control.name);
      if (value === undefined) continue;
      if (value < Number(slot.input.min)) slot.input.min = String(value);
      if (value > Number(slot.input.max)) slot.input.max = String(value);
      slot.input.value = String(value);
      slot.output.value = formatDisplay(value, slot.control.unit);
    }
  }

  function renderForScene(sceneId: string) {
    clearPending();
    lastPulseName = null;
    lastPulseAt = 0;
    const scalars = scanTopLevelScalars(editor!.value);
    const scalarMap = new Map(scalars.map(item => [item.name, item.value]));
    const curated = curatedByScene.get(sceneId)?.filter(ctrl => scalarMap.has(ctrl.name));
    activeControls = curated && curated.length > 0
      ? curated.map(ctrl => ({...ctrl, defaultValue: scalarMap.get(ctrl.name) ?? ctrl.defaultValue}))
      : scalars.slice(0, 4).map(inferControl);

    container!.replaceChildren();
    sliderSlots = [];

    if (activeControls.length === 0) {
      container!.hidden = true;
      return;
    }

    container!.hidden = false;
    for (const control of activeControls) {
      const field = document.createElement('label');
      field.className = 'play-slider-field';

      const meta = document.createElement('span');
      meta.className = 'play-slider-meta';
      const nameSpan = document.createElement('span');
      nameSpan.textContent = control.label;
      const output = document.createElement('output');
      output.value = formatDisplay(control.defaultValue, control.unit);
      meta.append(nameSpan, output);

      const input = document.createElement('input');
      input.type = 'range';
      input.name = control.name;
      input.min = String(Math.min(control.min, control.defaultValue));
      input.max = String(Math.max(control.max, control.defaultValue));
      input.step = String(control.step);
      input.value = String(control.defaultValue);

      const handleUpdate = (immediate: boolean) => {
        const nextValue = Number(input.value);
        output.value = formatDisplay(nextValue, control.unit);
        lastPulseName = control.name;
        lastPulseAt = Date.now();
        pulseControlLine(control.name);
        pendingSlider = {name: control.name, value: nextValue};
        scheduleSliderUpdate(immediate);
      };

      input.addEventListener('input', () => handleUpdate(false));
      input.addEventListener('change', () => handleUpdate(true));

      field.append(meta, input);
      container!.append(field);
      sliderSlots.push({control, input, output});
    }
  }

  sample.addEventListener('scene-controls', () => {
    if (!lastPulseName || Date.now() - lastPulseAt > 1200) return;
    const name = lastPulseName;
    requestAnimationFrame(() => pulseControlLine(name));
  });

  sample.addEventListener('scene-reset', () => {
    clearPending();
    lastPulseName = null;
    lastPulseAt = 0;
    syncValuesFromSource();
  });

  editor.addEventListener('input', syncValuesFromSource);

  return {renderForScene, syncValuesFromSource};
}
