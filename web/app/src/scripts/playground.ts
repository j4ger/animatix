import {confirmDialog} from '../lib/confirm-dialog';
import {fetchSource} from '../lib/requests';
import {canonicalSceneId, overridesFor, parameterQueryNames, withOverride} from '../lib/overrides';
import {insertionId, insertionSteps} from '../lib/insertion-steps';
import {takeEditorTransfer, transferEditor} from '../lib/editor-transfer';
import {clientUi} from '../lib/client-ui';
import {editableScene} from './editable-scene';
import {replaceEditorValue} from './editable-scene-dom';
import {initPlaygroundSliders, type SliderControlSpec} from './param-sliders';

const VALID_THEMES = new Set(['studio', 'paper', 'chalk', 'blueprint', 'print-neutral']);
const VALID_APPEARANCES = new Set(['dark', 'light', 'auto']);

const LEGACY_COLORSCHEME_MAP: Record<string, {theme: string; appearance: string}> = {
  paper: {theme: 'paper', appearance: 'light'},
  'paper-light': {theme: 'paper', appearance: 'light'},
  'paper-dark': {theme: 'paper', appearance: 'dark'},
  blueprint: {theme: 'blueprint', appearance: 'dark'},
  'blueprint-dark': {theme: 'blueprint', appearance: 'dark'},
  'blueprint-light': {theme: 'blueprint', appearance: 'light'},
  chalkboard: {theme: 'chalk', appearance: 'dark'},
  chalk: {theme: 'chalk', appearance: 'dark'},
  'chalk-dark': {theme: 'chalk', appearance: 'dark'},
  'chalk-light': {theme: 'chalk', appearance: 'light'},
  'editorial-dark': {theme: 'studio', appearance: 'dark'},
  'studio-dark': {theme: 'studio', appearance: 'dark'},
  'studio-light': {theme: 'studio', appearance: 'light'},
  studio: {theme: 'studio', appearance: 'dark'},
  'default-dark': {theme: 'studio', appearance: 'dark'},
  'default-light': {theme: 'studio', appearance: 'light'},
  vivid: {theme: 'studio', appearance: 'dark'},
  'neon-night': {theme: 'studio', appearance: 'dark'},
};

const IMPORT_LINE_RE = /^import\s+"(?:[^"\\]|\\.)*"(?:\s+as\s+[A-Za-z_][A-Za-z0-9_]*)?\s*(?:\/\/.*)?$/;

export interface ConfigBlockSpan {
  start: number;
  openBrace: number;
  closeBrace: number;
  end: number;
  body: string;
}

export interface ConfigItem {
  kind: 'entry' | 'comment';
  key?: string;
  value?: string;
  raw: string;
  inlineComment?: string;
}

function isIdentChar(ch: string | undefined): boolean {
  return ch !== undefined && /[A-Za-z0-9_]/.test(ch);
}

function skipString(source: string, start: number): number {
  let i = start + 1;
  while (i < source.length) {
    if (source[i] === '\\') {
      i += 2;
      continue;
    }
    if (source[i] === '"') return i + 1;
    i++;
  }
  return source.length;
}

function skipLineComment(source: string, start: number): number {
  const nl = source.indexOf('\n', start + 2);
  return nl === -1 ? source.length : nl;
}

function skipBlockComment(source: string, start: number): number {
  const end = source.indexOf('*/', start + 2);
  return end === -1 ? source.length : end + 2;
}

export function findConfigBlock(source: string): ConfigBlockSpan | null {
  let i = 0;
  while (i < source.length) {
    const ch = source[i];
    if (ch === '/' && source[i + 1] === '/') {
      i = skipLineComment(source, i);
      continue;
    }
    if (ch === '/' && source[i + 1] === '*') {
      i = skipBlockComment(source, i);
      continue;
    }
    if (ch === '"') {
      i = skipString(source, i);
      continue;
    }
    if (
      ch === 'c' &&
      source.startsWith('config', i) &&
      (i === 0 || (!isIdentChar(source[i - 1]) && source[i - 1] !== '.')) &&
      !isIdentChar(source[i + 6])
    ) {
      let j = i + 6;
      while (j < source.length) {
        if (/\s/.test(source[j])) {
          j++;
          continue;
        }
        if (source[j] === '/' && source[j + 1] === '/') {
          j = skipLineComment(source, j);
          continue;
        }
        if (source[j] === '/' && source[j + 1] === '*') {
          j = skipBlockComment(source, j);
          continue;
        }
        break;
      }
      if (source[j] === '{') {
        const openBrace = j;
        let depth = 1;
        let k = openBrace + 1;
        while (k < source.length && depth > 0) {
          const c = source[k];
          if (c === '/' && source[k + 1] === '/') {
            k = skipLineComment(source, k);
            continue;
          }
          if (c === '/' && source[k + 1] === '*') {
            k = skipBlockComment(source, k);
            continue;
          }
          if (c === '"') {
            k = skipString(source, k);
            continue;
          }
          if (c === '{') {
            depth++;
          } else if (c === '}') {
            depth--;
            if (depth === 0) {
              return {
                start: i,
                openBrace,
                closeBrace: k,
                end: k + 1,
                body: source.slice(openBrace + 1, k),
              };
            }
          }
          k++;
        }
        return null;
      }
      i += 6;
      continue;
    }
    i++;
  }
  return null;
}

function parseConfigEntry(rawText: string, inlineComment?: string): ConfigItem | null {
  const raw = rawText.trim();
  if (!raw) return null;
  const match = /^([A-Za-z_][A-Za-z0-9_]*)\s*:\s*([\s\S]*)$/.exec(raw);
  if (!match) {
    return inlineComment ? {kind: 'entry', raw, inlineComment} : {kind: 'entry', raw};
  }
  const item: ConfigItem = {
    kind: 'entry',
    key: match[1],
    value: match[2].trim(),
    raw,
  };
  if (inlineComment) item.inlineComment = inlineComment;
  return item;
}

export function splitConfigEntries(body: string): ConfigItem[] {
  const items: ConfigItem[] = [];
  let braceDepth = 0;
  let parenDepth = 0;
  let bracketDepth = 0;
  let segStart = 0;
  let i = 0;

  while (i < body.length) {
    const ch = body[i];
    const atTopLevel = braceDepth === 0 && parenDepth === 0 && bracketDepth === 0;

    if (ch === '"') {
      i = skipString(body, i);
      continue;
    }
    if (ch === '/' && body[i + 1] === '*') {
      i = skipBlockComment(body, i);
      continue;
    }
    if (ch === '/' && body[i + 1] === '/') {
      const commentEnd = skipLineComment(body, i);
      if (atTopLevel) {
        const before = body.slice(segStart, i);
        const commentText = body.slice(i, commentEnd).trim();
        if (before.trim()) {
          const entry = parseConfigEntry(before, commentText);
          if (entry) items.push(entry);
        } else if (commentText) {
          items.push({kind: 'comment', raw: commentText});
        }
        i = commentEnd < body.length ? commentEnd + 1 : commentEnd;
        segStart = i;
        continue;
      }
      i = commentEnd;
      continue;
    }

    if (ch === '{') {
      braceDepth++;
      i++;
      continue;
    }
    if (ch === '}') {
      if (braceDepth > 0) braceDepth--;
      i++;
      continue;
    }
    if (ch === '(') {
      parenDepth++;
      i++;
      continue;
    }
    if (ch === ')') {
      if (parenDepth > 0) parenDepth--;
      i++;
      continue;
    }
    if (ch === '[') {
      bracketDepth++;
      i++;
      continue;
    }
    if (ch === ']') {
      if (bracketDepth > 0) bracketDepth--;
      i++;
      continue;
    }

    if (atTopLevel && (ch === ',' || ch === ';' || ch === '\n')) {
      const before = body.slice(segStart, i);
      let inlineComment: string | undefined;
      if (ch === ',' || ch === ';') {
        let look = i + 1;
        while (look < body.length && (body[look] === ' ' || body[look] === '\t' || body[look] === '\r')) {
          look++;
        }
        if (body[look] === '/' && body[look + 1] === '/') {
          const commentEnd = skipLineComment(body, look);
          inlineComment = body.slice(look, commentEnd).trim();
          i = commentEnd;
        }
      }
      const entry = parseConfigEntry(before, inlineComment);
      if (entry) items.push(entry);
      i++;
      segStart = i;
      continue;
    }

    i++;
  }

  if (segStart < body.length) {
    const entry = parseConfigEntry(body.slice(segStart));
    if (entry) items.push(entry);
  }

  return items;
}

function unquoteConfigScalar(value: string | undefined): string {
  if (!value) return '';
  const trimmed = value.trim();
  if (trimmed.length >= 2 && trimmed.startsWith('"') && trimmed.endsWith('"')) {
    return trimmed.slice(1, -1).replace(/\\(["\\])/g, '$1').trim();
  }
  return /^[a-zA-Z0-9_-]+$/.test(trimmed) ? trimmed : '';
}

export function readThemeConfig(source: string): {theme: string; appearance: string} {
  const block = findConfigBlock(source);
  if (!block) return {theme: '', appearance: ''};

  let rawTheme = '';
  let rawAppearance = '';
  let rawColorscheme = '';

  for (const item of splitConfigEntries(block.body)) {
    if (item.kind !== 'entry' || !item.key) continue;
    if (item.key === 'theme') {
      rawTheme = unquoteConfigScalar(item.value);
    } else if (item.key === 'appearance') {
      rawAppearance = unquoteConfigScalar(item.value);
    } else if (item.key === 'colorscheme') {
      rawColorscheme = unquoteConfigScalar(item.value);
    }
  }

  const theme = VALID_THEMES.has(rawTheme) ? rawTheme : '';
  const appearance = VALID_APPEARANCES.has(rawAppearance) ? rawAppearance : '';

  if (!theme && rawColorscheme) {
    const inferred = LEGACY_COLORSCHEME_MAP[rawColorscheme.toLowerCase()];
    if (inferred) {
      return {
        theme: inferred.theme,
        appearance: appearance || inferred.appearance,
      };
    }
  }

  return {theme, appearance};
}

function insertConfigBlock(source: string, configLine: string): string {
  const lines = source.split('\n');
  let headerEnd = -1;
  let sawImport = false;
  let sawBlankAfterImport = false;

  for (let i = 0; i < lines.length; i++) {
    const trimmed = lines[i].trim();
    if (trimmed === '') {
      if (sawImport) sawBlankAfterImport = true;
      continue;
    }
    if (IMPORT_LINE_RE.test(trimmed)) {
      headerEnd = i;
      sawImport = true;
      sawBlankAfterImport = false;
      continue;
    }
    if (trimmed.startsWith('//')) {
      if (!sawBlankAfterImport) headerEnd = i;
      continue;
    }
    break;
  }

  if (headerEnd < 0) {
    return source.trim() ? `${configLine}\n\n${source}` : configLine;
  }

  const prefix = lines.slice(0, headerEnd + 1).join('\n');
  let restStart = headerEnd + 1;
  while (restStart < lines.length && lines[restStart].trim() === '') restStart++;
  const rest = lines.slice(restStart).join('\n');
  const separator = sawImport ? '\n\n' : '\n';
  return rest ? `${prefix}${separator}${configLine}\n\n${rest}` : `${prefix}${separator}${configLine}`;
}

export function patchThemeConfig(source: string, theme: string, appearance: string): string {
  const newEntries: ConfigItem[] = [];
  if (theme) newEntries.push({kind: 'entry', key: 'theme', value: `"${theme}"`, raw: `theme: "${theme}"`});
  if (appearance) newEntries.push({kind: 'entry', key: 'appearance', value: appearance, raw: `appearance: ${appearance}`});

  const block = findConfigBlock(source);
  if (block) {
    const stripKeys = newEntries.length > 0
      ? new Set(['theme', 'appearance', 'colorscheme', 'bg'])
      : new Set(['theme', 'appearance', 'colorscheme']);

    const kept = splitConfigEntries(block.body).filter(
      item => item.kind === 'comment' || !item.key || !stripKeys.has(item.key),
    );
    const allItems = [...newEntries, ...kept];
    const multiline = block.body.includes('\n') || allItems.some(
      item => item.kind === 'comment' || Boolean(item.inlineComment) || item.raw.includes('\n'),
    );

    let nextBlock: string;
    if (allItems.length === 0) {
      nextBlock = 'config {}';
    } else if (multiline) {
      const formattedLines = allItems.map(item => {
        if (item.kind === 'comment') return `  ${item.raw}`;
        return item.inlineComment ? `  ${item.raw}, ${item.inlineComment}` : `  ${item.raw},`;
      });
      nextBlock = `config {\n${formattedLines.join('\n')}\n}`;
    } else {
      nextBlock = `config { ${allItems.map(item => item.raw).join(', ')} }`;
    }
    return source.slice(0, block.start) + nextBlock + source.slice(block.end);
  }

  if (!newEntries.length) return source;
  return insertConfigBlock(source, `config { ${newEntries.map(item => item.raw).join(', ')} }`);
}

const root = typeof document !== 'undefined'
  ? document.querySelector<HTMLElement>('[data-playground]')
  : null;
if (root) installPlayground(root);

function installPlayground(root: HTMLElement) {
  const t = clientUi();
  const sample = root.querySelector<HTMLElement>('[data-sample]')!;
  const scene = editableScene(sample);
  const controlsPayloadEl = root.querySelector<HTMLScriptElement>('[data-playground-controls]');
  let curatedControls = new Map<string, readonly SliderControlSpec[]>();
  if (controlsPayloadEl?.textContent) {
    try {
      const parsed = JSON.parse(controlsPayloadEl.textContent) as Record<string, SliderControlSpec[]>;
      curatedControls = new Map(Object.entries(parsed));
    } catch {
      curatedControls = new Map();
    }
  }
  const sliders = initPlaygroundSliders(sample, scene, curatedControls);
  const selector = root.querySelector<HTMLSelectElement>('#scene-choice')!;
  const editor = sample.querySelector<HTMLTextAreaElement>('.source-editor textarea');
  const themeSelect = document.getElementById('theme-choice') as HTMLSelectElement | null;
  const appearanceButtons = [...document.querySelectorAll<HTMLButtonElement>('[data-appearance-choice]')];
  const defaultId = selector.value;
  const choices = new Map(Array.from(selector.options, option => [option.value, option]));
  const transferred = takeEditorTransfer('playground');
  let current = '';
  let leaving = false;
  let loadToken = 0;
  let isReading = false;
  let sceneBusy = sample.hasAttribute('data-scene-busy');

  function syncThemeLock() {
    const locked = isReading || sceneBusy;
    if (themeSelect) themeSelect.disabled = locked;
    for (const button of appearanceButtons) button.disabled = locked;
  }

  const defaultAppearanceForTheme: Record<string, string> = {
    studio: 'dark',
    chalk: 'dark',
    blueprint: 'dark',
    paper: 'light',
    'print-neutral': 'light',
  };

  function syncThemeControls() {
    if (!editor) return;
    const {theme, appearance} = readThemeConfig(editor.value);
    const effectiveAppearance = appearance || defaultAppearanceForTheme[theme] || 'dark';
    if (themeSelect) themeSelect.value = theme;
    for (const button of appearanceButtons) {
      button.setAttribute('aria-pressed', String(button.dataset.appearanceChoice === effectiveAppearance));
    }
  }

  function applyThemeSelection(nextTheme: string, nextAppearance: string) {
    if (!editor) return;
    const updated = patchThemeConfig(editor.value, nextTheme, nextAppearance);
    if (updated === editor.value) {
      syncThemeControls();
      return;
    }
    const dispatched = replaceEditorValue(editor, updated);
    syncThemeControls();
    if (!dispatched) editor.dispatchEvent(new Event('input', {bubbles: true}));
  }

  async function openSource(id: string, initial = false) {
    const option = choices.get(id);
    const path = option?.dataset.source;
    if (!path) return;
    const token = ++loadToken;
    selector.value = id;
    isReading = true;
    syncThemeLock();
    scene.setReading(true);
    try {
      const next = new URL(location.href);
      const canonical = await fetchSource(path);
      if (token !== loadToken) return;
      const source = initial ? overridesFor(id, next.searchParams).reduce(
        (text, [name, value]) => withOverride(text, name, value), canonical,
      ) : canonical;
      const draft = initial && transferred && canonicalSceneId(transferred.scene) === id ? transferred : undefined;
      const step = initial && !draft && id === insertionId
        ? insertionSteps(source).find(move => move.id === next.searchParams.get('step')) : undefined;
      const rawTime = next.searchParams.get('t');
      const requestedTime = rawTime !== null && rawTime !== '' ? Number(rawTime) : Number.NaN;
      const time = step
        ? (requestedTime >= step.start && requestedTime <= step.start + step.duration
          ? requestedTime : step.start + step.duration / 2)
        : (Number.isFinite(requestedTime) && requestedTime >= 0 ? requestedTime : undefined);
      current = id;
      isReading = false;
      syncThemeLock();
      scene.replaceScene({id, path, title: option.text, canonical, source, draft, time});
      syncThemeControls();
      sliders?.renderForScene(id);
      if (step) {
        const line = source.split('\n')[step.line - 1];
        const match = /\[([\d.]+(?:ms|s))/.exec(line);
        scene.selectLine(step.line, match ? match.index + 1 : 0, match?.[1].length);
      }
      next.searchParams.set('scene', id);
      if (!initial) [...parameterQueryNames, 'step', 't'].forEach(name => next.searchParams.delete(name));
      history.replaceState(null, '', next);
    } catch (error) {
      if (token !== loadToken) return;
      isReading = false;
      syncThemeLock();
      selector.value = current || id;
      scene.sourceError(error);
    }
  }

  sample.addEventListener('scene-controls', () => {
    sceneBusy = sample.hasAttribute('data-scene-busy');
    selector.disabled = sceneBusy;
    syncThemeLock();
  });
  sample.addEventListener('scene-document', syncThemeControls);
  editor?.addEventListener('input', syncThemeControls);
  themeSelect?.addEventListener('change', () => {
    if (!editor) return;
    const nextTheme = themeSelect.value;
    const {appearance} = readThemeConfig(editor.value);
    applyThemeSelection(nextTheme, nextTheme ? appearance : '');
  });
  for (const button of appearanceButtons) {
    button.addEventListener('click', () => {
      if (!editor) return;
      const nextAppearance = button.dataset.appearanceChoice ?? '';
      const {theme} = readThemeConfig(editor.value);
      applyThemeSelection(theme, nextAppearance);
    });
  }
  sample.addEventListener('scene-retry', () => void openSource(selector.value, !current));
  selector.addEventListener('change', async () => {
    const next = selector.value;
    if (next === current) return;
    if (scene.hasUnsaved()) {
      selector.value = current;
      const confirmed = await confirmDialog({
        title: t('web-dialog-confirm-switch-title'),
        message: t('web-client-playground-confirm-replace'),
        confirmLabel: t('web-dialog-confirm-switch'),
        cancelLabel: t('web-dialog-cancel'),
        danger: true,
      });
      if (!confirmed) return;
    }
    void openSource(next);
  });
  document.addEventListener('click', async event => {
    const link = (event.target as Element)?.closest<HTMLAnchorElement>('a[href]');
    if (event.defaultPrevented || event.button !== 0 || event.ctrlKey || event.metaKey || event.shiftKey || event.altKey ||
        !link || link.hasAttribute('download') || link.target === '_blank' || !scene.hasUnsaved()) return;
    let destination: URL;
    try {
      destination = new URL(link.href, location.href);
    } catch {
      return;
    }
    if (destination.origin === location.origin && destination.pathname === location.pathname &&
        destination.search === location.search && destination.hash) return;
    event.preventDefault();
    const confirmed = await confirmDialog({
      title: t('web-dialog-confirm-leave-title'),
      message: t('web-client-playground-confirm-leave'),
      confirmLabel: t('web-dialog-confirm-leave'),
      cancelLabel: t('web-dialog-cancel'),
      danger: true,
    });
    if (!confirmed) return;
    leaving = true;
    location.assign(link.href);
  });
  window.addEventListener('beforeunload', event => {
    if (!leaving && scene.hasUnsaved()) event.preventDefault();
  });
  window.addEventListener('pageshow', event => { if (event.persisted) leaving = false; });
  transferEditor('playground', () => scene.snapshot() ?? transferred, () => { leaving = true; });

  const rawRequested = (new URLSearchParams(location.search).get('scene') ?? '').trim();
  const requested = canonicalSceneId(rawRequested);
  const missingRequested = Boolean(rawRequested) && !choices.has(requested);
  void openSource(choices.has(requested) ? requested : defaultId, true).then(() => {
    if (!missingRequested) return;
    const status = document.getElementById('editor-status');
    if (status) {
      const zh = document.documentElement.lang.toLowerCase().startsWith('zh');
      status.textContent = zh
        ? `未找到场景“${rawRequested}”，已加载默认示例。`
        : `Scene "${rawRequested}" was not found; loaded the default starter instead.`;
    }
  });
}
