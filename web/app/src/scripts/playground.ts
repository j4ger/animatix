import {confirmDialog} from '../lib/confirm-dialog';
import {fetchSource} from '../lib/requests';
import {canonicalSceneId, overridesFor, parameterQueryNames, withOverride} from '../lib/overrides';
import {insertionId, insertionSteps} from '../lib/insertion-steps';
import {takeEditorTransfer, transferEditor} from '../lib/editor-transfer';
import {clientUi} from '../lib/client-ui';
import {editableScene} from './editable-scene';

const VALID_THEMES = new Set(['studio', 'paper', 'chalk', 'blueprint']);
const VALID_APPEARANCES = new Set(['dark', 'light', 'auto']);

function readThemeConfig(source: string): {theme: string; appearance: string} {
  const match = /\bconfig\s*\{([^}]*)\}/.exec(source);
  if (!match) return {theme: '', appearance: ''};
  const body = match[1];
  const themeMatch = /\btheme\s*:\s*(?:"([^"]+)"|([a-zA-Z0-9_-]+))/.exec(body);
  const appearanceMatch = /\bappearance\s*:\s*(?:"([^"]+)"|([a-zA-Z0-9_-]+))/.exec(body);
  const rawTheme = (themeMatch?.[1] ?? themeMatch?.[2] ?? '').trim();
  const rawAppearance = (appearanceMatch?.[1] ?? appearanceMatch?.[2] ?? '').trim();
  return {
    theme: VALID_THEMES.has(rawTheme) ? rawTheme : '',
    appearance: VALID_APPEARANCES.has(rawAppearance) ? rawAppearance : '',
  };
}

function patchThemeConfig(source: string, theme: string, appearance: string): string {
  const entries: string[] = [];
  if (theme) entries.push(`theme: "${theme}"`);
  if (appearance) entries.push(`appearance: "${appearance}"`);

  const configRegex = /\bconfig\s*\{([^}]*)\}/;
  const match = configRegex.exec(source);
  if (match) {
    const body = match[1];
    const multiline = body.includes('\n');
    const stripped = body
      .replace(/(?:^|[,;\n])\s*\btheme\s*:\s*(?:"[^"]*"|[a-zA-Z0-9_-]+)\s*(?=,|\n|$)/g, '')
      .replace(/(?:^|[,;\n])\s*\bappearance\s*:\s*(?:"[^"]*"|[a-zA-Z0-9_-]+)\s*(?=,|\n|$)/g, '')
      .replace(/^\s*,\s*/, '')
      .replace(/,\s*$/, '')
      .replace(/,\s*,+/g, ',')
      .trim();

    let nextBlock: string;
    if (multiline) {
      const lines = [...entries, ...(stripped ? stripped.split('\n').map(l => l.trim().replace(/,$/, '')).filter(Boolean) : [])];
      nextBlock = lines.length ? `config {\n  ${lines.join(',\n  ')},\n}` : 'config {}';
    } else {
      const parts = [...entries, ...(stripped ? [stripped] : [])];
      nextBlock = parts.length ? `config { ${parts.join(', ')} }` : 'config {}';
    }
    return source.slice(0, match.index) + nextBlock + source.slice(match.index + match[0].length);
  }

  if (!entries.length) return source;
  return `config { ${entries.join(', ')} }\n\n${source}`;
}

const root = document.querySelector<HTMLElement>('[data-playground]');
if (root) installPlayground(root);

function installPlayground(root: HTMLElement) {
  const t = clientUi();
  const sample = root.querySelector<HTMLElement>('[data-sample]')!;
  const scene = editableScene(sample);
  const selector = root.querySelector<HTMLSelectElement>('#scene-choice')!;
  const editor = sample.querySelector<HTMLTextAreaElement>('.source-editor textarea');
  const themeSelect = document.querySelector<HTMLSelectElement>('[data-theme-choice]');
  const appearanceButtons = [...document.querySelectorAll<HTMLButtonElement>('[data-appearance-choice]')];
  const defaultId = selector.value;
  const choices = new Map(Array.from(selector.options, option => [option.value, option]));
  const transferred = takeEditorTransfer('playground');
  let current = '';
  let leaving = false;

  function syncThemeControls() {
    if (!editor) return;
    const {theme, appearance} = readThemeConfig(editor.value);
    if (themeSelect) themeSelect.value = theme;
    for (const button of appearanceButtons) {
      button.setAttribute('aria-pressed', String(button.dataset.appearanceChoice === appearance));
    }
  }

  function applyThemeSelection(nextTheme: string, nextAppearance: string) {
    if (!editor) return;
    const updated = patchThemeConfig(editor.value, nextTheme, nextAppearance);
    if (updated === editor.value) {
      syncThemeControls();
      return;
    }
    editor.value = updated;
    syncThemeControls();
    editor.dispatchEvent(new Event('input', {bubbles: true}));
  }

  async function openSource(id: string, initial = false) {
    const option = choices.get(id);
    const path = option?.dataset.source;
    if (!path) return;
    selector.value = id;
    scene.setReading(true);
    try {
      const next = new URL(location.href);
      const canonical = await fetchSource(path);
      const source = initial ? overridesFor(id, next.searchParams).reduce(
        (text, [name, value]) => withOverride(text, name, value), canonical,
      ) : canonical;
      const draft = initial && transferred && canonicalSceneId(transferred.scene) === id ? transferred : undefined;
      const step = initial && !draft && id === insertionId
        ? insertionSteps(source).find(move => move.id === next.searchParams.get('step')) : undefined;
      const requestedTime = Number(next.searchParams.get('t'));
      const time = step && (requestedTime >= step.start && requestedTime <= step.start + step.duration
        ? requestedTime : step.start + step.duration / 2);
      current = id;
      scene.replaceScene({id, path, title: option.text, canonical, source, draft, time});
      syncThemeControls();
      if (step) {
        const line = source.split('\n')[step.line - 1];
        const match = /\[([\d.]+(?:ms|s))/.exec(line);
        scene.selectLine(step.line, match ? match.index + 1 : 0, match?.[1].length);
      }
      next.searchParams.set('scene', id);
      if (!initial) [...parameterQueryNames, 'step', 't'].forEach(name => next.searchParams.delete(name));
      history.replaceState(null, '', next);
    } catch (error) {
      selector.value = current || id;
      scene.sourceError(error);
    }
  }

  sample.addEventListener('scene-controls', () => {
    const busy = sample.hasAttribute('data-scene-busy');
    selector.disabled = busy;
    if (themeSelect) themeSelect.disabled = busy;
    for (const button of appearanceButtons) button.disabled = busy;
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
      applyThemeSelection(theme || 'studio', nextAppearance);
    });
  }
  sample.addEventListener('scene-retry', () => void openSource(selector.value, true));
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
    const destination = new URL(link.href);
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

  const requested = canonicalSceneId(new URLSearchParams(location.search).get('scene') ?? '');
  void openSource(choices.has(requested) ? requested : defaultId, true);
}
