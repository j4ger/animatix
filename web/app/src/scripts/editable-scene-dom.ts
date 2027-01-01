import {computeDiagnosticBadgeState, computeLineSelectionRange} from './editable-scene-state';
import {numericDefault} from '../lib/overrides';

import type {Translate} from '../lib/fluent';

export interface EditableSceneDom {
  shell: HTMLElement;
  controls: HTMLButtonElement;
  controlText: HTMLElement;
  slider: HTMLInputElement;
  clock: HTMLOutputElement;
  inspect: HTMLButtonElement;
  panel: HTMLElement;
  editor: HTMLTextAreaElement;
  guide: HTMLElement;
  replayEdit: HTMLButtonElement | null;
  reset: HTMLButtonElement;
  status: HTMLElement;
  presets: (HTMLSelectElement | HTMLButtonElement)[];
  presetStatus: HTMLElement | null;
  download: HTMLAnchorElement | null;
  exportPanel: HTMLElement | null;
  exportNote: HTMLElement | null;
  exportStatus: HTMLElement | null;
  exportFiles: HTMLDetailsElement | null;
  projectDownload: HTMLButtonElement | null;
  projectDownloadWrap: HTMLElement | null;
  collapsedErrors: HTMLButtonElement | null;
  stageRetry: HTMLButtonElement | null;
  stageOpenSource: HTMLButtonElement | null;
  filename: HTMLElement;
  mount: HTMLElement;
  diagnostics: HTMLDetailsElement;
  diagnosticCounts: HTMLElement;
}

export function queryEditableSceneDom(sample: HTMLElement): EditableSceneDom {
  const shell = sample.querySelector<HTMLElement>('[data-scene-shell]')!;
  const controls = sample.querySelector<HTMLButtonElement>('.sample-play')!;
  const panel = sample.querySelector<HTMLElement>('.source-panel')!;
  const exportPanel = sample.querySelector<HTMLElement>('[data-source-export]');
  const projectDownload = sample.querySelector<HTMLButtonElement>('[data-project-download]');
  const diagnostics = panel.querySelector<HTMLDetailsElement>('.source-diagnostics')!;
  return {
    shell,
    controls,
    controlText: controls.querySelector('span')!,
    slider: sample.querySelector<HTMLInputElement>('.timeline-input')!,
    clock: sample.querySelector<HTMLOutputElement>('.sample-clock')!,
    inspect: sample.querySelector<HTMLButtonElement>('.inspect')!,
    panel,
    editor: panel.querySelector('textarea')!,
    guide: panel.querySelector<HTMLElement>('.source-guide')!,
    replayEdit: panel.querySelector<HTMLButtonElement>('[data-replay-edit]'),
    reset: panel.querySelector<HTMLButtonElement>('.reset-source')!,
    status: panel.querySelector<HTMLElement>('.source-status')!,
    presets: [...sample.querySelectorAll<HTMLSelectElement | HTMLButtonElement>('[data-scene-preset]')],
    presetStatus: sample.querySelector<HTMLElement>('.scene-presets [role=status]'),
    download: sample.querySelector<HTMLAnchorElement>('[data-source-download]'),
    exportPanel,
    exportNote: exportPanel?.querySelector<HTMLElement>('[data-source-export-note]') ?? null,
    exportStatus: exportPanel?.querySelector<HTMLElement>('[data-source-export-status]') ?? null,
    exportFiles: exportPanel?.querySelector<HTMLDetailsElement>('[data-source-export-files]') ?? null,
    projectDownload,
    projectDownloadWrap: projectDownload?.closest<HTMLElement>('[data-project-download-tip]') ?? null,
    collapsedErrors: sample.querySelector<HTMLButtonElement>('[data-collapsed-errors]'),
    stageRetry: shell.querySelector<HTMLButtonElement>('[data-stage-retry]'),
    stageOpenSource: shell.querySelector<HTMLButtonElement>('[data-stage-open-source]'),
    filename: sample.querySelector<HTMLElement>('[data-scene-filename]')!,
    mount: shell.querySelector<HTMLElement>('.scene-mount')!,
    diagnostics,
    diagnosticCounts: diagnostics.querySelector<HTMLElement>('.diagnostic-counts')!,
  };
}

export function restartClassAnimation(
  target: HTMLElement,
  className: string,
  timeoutMs: number,
  onClear: () => void,
) {
  target.classList.remove(className);
  void target.offsetWidth;
  target.classList.add(className);
  const clear = () => {
    window.clearTimeout(timer);
    target.removeEventListener('animationend', clear);
    target.classList.remove(className);
    onClear();
  };
  const timer = window.setTimeout(clear, timeoutMs);
  target.addEventListener('animationend', clear, {once: true});
  return clear;
}

export function syncPresetControls(
  presets: readonly (HTMLSelectElement | HTMLButtonElement)[],
  compiled: string,
  disabled: boolean,
) {
  for (const control of presets) {
    control.disabled = disabled;
    const value = String(numericDefault(compiled, control.name));
    if (control instanceof HTMLSelectElement) {
      control.value = [...control.options].some(option => option.value === value) ? value : '';
    } else {
      control.setAttribute('aria-pressed', String(control.value === value));
    }
  }
}

export function syncDiagnosticBadgeDom(
  diagnostics: HTMLDetailsElement,
  diagnosticCounts: HTMLElement,
  collapsedErrors: HTMLButtonElement | null,
  panelHidden: boolean,
  t: Translate,
): number {
  const errorCount = diagnostics.querySelectorAll('.diagnostic[data-severity="error"]').length;
  const warningCount = diagnostics.querySelectorAll('.diagnostic[data-severity="warning"]').length;
  const badge = computeDiagnosticBadgeState(errorCount, warningCount, panelHidden);
  if (badge.severity) diagnosticCounts.dataset.severity = badge.severity;
  else diagnosticCounts.removeAttribute('data-severity');
  if (collapsedErrors) {
    collapsedErrors.hidden = badge.collapsedHidden;
    const countText = badge.errorCount > 0
      ? t('web-client-diagnostic-count-error', {count: badge.errorCount}) : '';
    collapsedErrors.textContent = countText;
    if (countText) collapsedErrors.setAttribute('aria-label', `${countText} · ${t('web-client-view-source')}`);
    else collapsedErrors.removeAttribute('aria-label');
  }
  return badge.errorCount;
}

export function selectEditorLineDom(
  editor: HTMLTextAreaElement,
  line: number,
  from = 0,
  length?: number,
  onSync?: () => void,
) {
  const range = computeLineSelectionRange(editor.value, line, from, length);
  if (!matchMedia('(pointer: coarse)').matches) editor.focus({preventScroll: true});
  editor.setSelectionRange(range.start, range.end);
  const style = getComputedStyle(editor);
  const measure = document.createElement('div');
  measure.className = 'source-wrap';
  Object.assign(measure.style, {
    position: 'fixed', visibility: 'hidden', width: editor.clientWidth + 'px',
    paddingLeft: style.paddingLeft, paddingRight: style.paddingRight,
    font: style.font, letterSpacing: style.letterSpacing,
  });
  measure.textContent = editor.value.slice(0, range.prefixEnd) + '\u200b';
  document.body.append(measure);
  editor.scrollTop = Math.max(0, measure.getBoundingClientRect().height - 3 * parseFloat(style.lineHeight));
  measure.remove();
  onSync?.();
  const bounds = editor.getBoundingClientRect();
  if (bounds.bottom <= 0 || bounds.top >= window.innerHeight) editor.scrollIntoView({block: 'nearest'});
}

export function revealCellInEditor(
  panelHidden: boolean,
  activeCell: HTMLElement | undefined,
  guide: HTMLElement,
  editor: HTMLTextAreaElement,
  onSync: () => void,
) {
  if (panelHidden || !activeCell) return;
  const header = activeCell.firstElementChild!.getBoundingClientRect();
  const top = header.top - guide.getBoundingClientRect().top;
  if (top < editor.scrollTop || top + header.height > editor.scrollTop + editor.clientHeight) {
    editor.scrollTop = top;
    onSync();
  }
}

export interface EditableSceneEventHandlers {
  sample: HTMLElement;
  dom: EditableSceneDom;
  media: MediaQueryList;
  workspace: boolean;
  t: Translate;
  onFocusEditor: () => void;
  onTogglePanel: () => void;
  onExperimentToken: (token: string, time: string | undefined, value: string | undefined) => void;
  onRevealCurrentCell: () => void;
  onReplayEdit: () => void;
  onReset: () => Promise<void>;
  onEditorInput: (isComposing: boolean) => void;
  onCompositionStart: () => void;
  onCompositionEnd: () => void;
  onStageRetry: () => void;
  onStageOpenSource: () => void;
  onCollapsedErrors: () => void;
  onPresetChange: (control: HTMLSelectElement | HTMLButtonElement) => void;
  onControlClick: () => void;
  onReducedMotionChange: () => void;
  onFrameDiagnostics: (target: EventTarget | null) => void;
  onAmxError: (error: unknown) => void;
  onProjectDownload: () => void;
  onSourceDownload: () => void;
}

export function replaceEditorValue(editor: HTMLTextAreaElement, nextValue: string): boolean {
  if (editor.value === nextValue) return false;
  const wasFocused = document.activeElement === editor;
  const prevStart = editor.selectionStart ?? 0;
  const prevEnd = editor.selectionEnd ?? 0;
  const prevScrollTop = editor.scrollTop;
  if (typeof document.execCommand === 'function') {
    try {
      if (!wasFocused) editor.focus({preventScroll: true});
      editor.select();
      if (document.execCommand('insertText', false, nextValue)) {
        const max = nextValue.length;
        editor.setSelectionRange(Math.min(prevStart, max), Math.min(prevEnd, max));
        editor.scrollTop = prevScrollTop;
        if (!wasFocused) editor.blur();
        return true;
      }
    } catch {
      // Fall back to direct value assignment below.
    }
    if (!wasFocused && document.activeElement === editor) editor.blur();
  }
  editor.value = nextValue;
  return false;
}

function handleEditorTabKey(event: KeyboardEvent, editor: HTMLTextAreaElement) {
  if (event.key !== 'Tab' || event.ctrlKey || event.metaKey || event.altKey || editor.readOnly) return;
  event.preventDefault();
  const value = editor.value;
  const start = editor.selectionStart ?? 0;
  const end = editor.selectionEnd ?? 0;
  const indent = '  ';

  const insertAtSelection = (replacement: string, nextStart: number, nextEnd: number) => {
    let dispatched = false;
    if (typeof document.execCommand === 'function') {
      try {
        dispatched = document.execCommand('insertText', false, replacement);
      } catch {
        dispatched = false;
      }
    }
    if (!dispatched) {
      editor.setRangeText(replacement, editor.selectionStart ?? start, editor.selectionEnd ?? end, 'end');
      editor.dispatchEvent(new Event('input', {bubbles: true}));
    }
    editor.setSelectionRange(nextStart, nextEnd);
  };

  if (!event.shiftKey && start === end) {
    insertAtSelection(indent, start + indent.length, start + indent.length);
    return;
  }

  const lineStart = value.lastIndexOf('\n', Math.max(0, start - 1)) + 1;
  const effectiveEnd = end > start && value[end - 1] === '\n' ? end - 1 : end;
  const nextNewline = value.indexOf('\n', effectiveEnd);
  const blockEnd = nextNewline === -1 ? value.length : nextNewline;
  const block = value.slice(lineStart, blockEnd);
  const lines = block.split('\n');

  let firstLineDelta = 0;
  let totalDelta = 0;
  const updatedLines = lines.map((line, idx) => {
    if (event.shiftKey) {
      const removed = line.startsWith(indent) ? indent.length : (line.startsWith(' ') || line.startsWith('\t') ? 1 : 0);
      if (idx === 0) firstLineDelta = -removed;
      totalDelta -= removed;
      return line.slice(removed);
    }
    if (idx === 0) firstLineDelta = indent.length;
    totalDelta += indent.length;
    return indent + line;
  });

  if (totalDelta === 0) return;
  editor.setSelectionRange(lineStart, blockEnd);
  const nextStart = Math.max(lineStart, start + firstLineDelta);
  const nextEnd = Math.max(nextStart, end + totalDelta);
  insertAtSelection(updatedLines.join('\n'), nextStart, nextEnd);
}

export function bindEditableSceneEvents(h: EditableSceneEventHandlers) {
  const {dom, sample, media} = h;
  dom.editor.addEventListener('focus', h.onFocusEditor, {once: true});
  dom.inspect.addEventListener('click', h.onTogglePanel);
  sample.querySelector<HTMLButtonElement>('[data-experiment-token]')?.addEventListener('click', event => {
    const {experimentToken, experimentTime, experimentValue} = (event.currentTarget as HTMLButtonElement).dataset;
    h.onExperimentToken(experimentToken!, experimentTime, experimentValue);
  });
  dom.slider.addEventListener('change', h.onRevealCurrentCell);
  dom.replayEdit?.addEventListener('click', h.onReplayEdit);
  dom.reset.addEventListener('click', () => { void h.onReset(); });
  dom.editor.addEventListener('keydown', event => handleEditorTabKey(event, dom.editor));
  dom.editor.addEventListener('input', event => {
    h.onEditorInput(Boolean((event as InputEvent).isComposing));
  });
  dom.stageRetry?.addEventListener('click', h.onStageRetry);
  dom.stageOpenSource?.addEventListener('click', h.onStageOpenSource);
  dom.collapsedErrors?.addEventListener('click', h.onCollapsedErrors);
  dom.editor.addEventListener('compositionstart', h.onCompositionStart);
  dom.editor.addEventListener('compositionend', h.onCompositionEnd);
  for (const control of dom.presets) {
    const eventName = control instanceof HTMLSelectElement ? 'change' : 'click';
    control.addEventListener(eventName, () => h.onPresetChange(control));
  }
  dom.controls.addEventListener('click', h.onControlClick);
  media.addEventListener('change', h.onReducedMotionChange);
  dom.shell.addEventListener('amxframediagnostics', event => h.onFrameDiagnostics(event.target));
  dom.shell.addEventListener('amxerror', event => h.onAmxError((event as CustomEvent).detail.error));
  dom.projectDownload?.addEventListener('click', h.onProjectDownload);
  dom.download?.addEventListener('click', h.onSourceDownload);
}
