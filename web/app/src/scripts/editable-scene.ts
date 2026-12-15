import {bindRecording, closeRecording, isCancellationError, isGpuUnavailableError, loadPlayer, loadPlayerModule, localeVarsFor, resetPlayer, showPlaybackFailure, showStageError, type CheckedSourceProject} from './scene';
import {confirmDialog} from '../lib/confirm-dialog';
import {diagnosticsFrom, readableError, type PlayerDiagnostic} from '../lib/errors';
import {bindEditorDiagnostics} from '../lib/editor-diagnostics';
import {draftSelection, takeEditorTransfer, transferEditor, type EditorDraft} from '../lib/editor-transfer';
import {clientUi} from '../lib/client-ui';
import {bindTimeline} from '../lib/timeline';
import {bindSourceEditor, type SourceKeyframe} from '../lib/source-highlight';
import {numericDefault, withOverride} from '../lib/overrides';
import {downloadFilename, externalDownloadFiles, withFilmLayout} from '../lib/portable-source';
import {projectFiles, ProjectDownloadError, relocatedProjectEntry} from '../lib/project-download';
import carriage from '../../../content/templates/films/carriage.amx?raw';
import sharedLayout from '../../../content/templates/layout.amx?raw';

const t = clientUi();
const scenes = new WeakMap<HTMLElement, ReturnType<typeof bindEditableScene>>();

export function editableScene(sample: HTMLElement) {
  let scene = scenes.get(sample);
  if (!scene) {
    scene = bindEditableScene(sample);
    scenes.set(sample, scene);
  }
  return scene;
}

interface SceneSource {
  id: string;
  path: string;
  title: string;
  canonical: string;
  source: string;
  time?: number;
  draft?: EditorDraft;
}

function bindEditableScene(sample: HTMLElement) {
  const shell = sample.querySelector<HTMLElement>('[data-scene-shell]')!;
  const controls = sample.querySelector<HTMLButtonElement>('.sample-play')!;
  const controlText = controls.querySelector('span')!;
  const slider = sample.querySelector<HTMLInputElement>('.timeline-input')!;
  const timeline = bindTimeline(slider, time => {
    signalInteraction();
    seek(time);
  });
  const clock = sample.querySelector<HTMLOutputElement>('.sample-clock')!;
  const inspect = sample.querySelector<HTMLButtonElement>('.inspect')!;
  const panel = sample.querySelector<HTMLElement>('.source-panel')!;
  const editor = panel.querySelector('textarea')!;
  const guide = panel.querySelector<HTMLElement>('.source-guide')!;
  const highlight = bindSourceEditor(editor, () => loadPlayerModule(shell.dataset.module!), updateKeyframes);
  const replayEdit = panel.querySelector<HTMLButtonElement>('[data-replay-edit]');
  const reset = panel.querySelector<HTMLButtonElement>('.reset-source')!;
  const status = panel.querySelector<HTMLElement>('.source-status')!;
  const presets = [...sample.querySelectorAll<HTMLSelectElement | HTMLButtonElement>('[data-scene-preset]')];
  const presetStatus = sample.querySelector<HTMLElement>('.scene-presets [role=status]');
  const download = sample.querySelector<HTMLAnchorElement>('[data-source-download]');
  const exportPanel = sample.querySelector<HTMLElement>('[data-source-export]');
  const exportNote = exportPanel?.querySelector<HTMLElement>('[data-source-export-note]');
  const exportStatus = exportPanel?.querySelector<HTMLElement>('[data-source-export-status]');
  const exportFiles = exportPanel?.querySelector<HTMLDetailsElement>('[data-source-export-files]');
  const projectDownload = sample.querySelector<HTMLButtonElement>('[data-project-download]');
  const projectDownloadWrap = projectDownload?.closest<HTMLElement>('[data-project-download-tip]');
  const collapsedErrors = sample.querySelector<HTMLButtonElement>('[data-collapsed-errors]');
  const stageRetry = shell.querySelector<HTMLButtonElement>('[data-stage-retry]');
  const stageOpenSource = shell.querySelector<HTMLButtonElement>('[data-stage-open-source]');
  const filename = sample.querySelector<HTMLElement>('[data-scene-filename]')!;
  const mount = shell.querySelector<HTMLElement>('.scene-mount')!;
  const diagnostics = panel.querySelector<HTMLDetailsElement>('.source-diagnostics')!;
  const diagnosticCounts = diagnostics.querySelector<HTMLElement>('.diagnostic-counts')!;
  const showProblems = bindEditorDiagnostics(diagnostics, t, () => editor.value, selectLine, highlight.markDiagnosticLines);
  let buildProblems: readonly PlayerDiagnostic[] = [];
  let checkedDraft: {source: string; path: string; result: CheckedSourceProject} | undefined;
  let draftCheck: AbortController | undefined;
  let failedSource: string | undefined;
  const media = matchMedia('(prefers-reduced-motion: reduce)');
  const workspace = sample.hasAttribute('data-workspace');
  let id = workspace ? '' : sample.id;
  let original = editor.value;
  let canonical = original;
  let savedCopy: string | null = null;
  const transferKey = sample.hasAttribute('data-autoplay') ? 'home' : `example.${sample.id}`;
  const stored = workspace ? undefined : takeEditorTransfer(transferKey);
  const transferred = stored?.scene === id ? stored : undefined;
  let previousPreview = transferred?.compiled;
  let compiled = original;
  let sourceKeyframes: SourceKeyframe[] = [];
  let timedCells: {element?: HTMLElement; time: number}[] = [];
  let activeCell: HTMLElement | undefined;
  let player: Awaited<ReturnType<typeof loadPlayer>> | undefined;
  let sceneRequest = 0;
  let pendingStart: {token: number; promise: Promise<void>} | undefined;
  let frame = 0;
  let playing = false;
  let seconds = transferred?.time ?? 0;
  let problem = false;
  let canCheckDraftWithoutPreview = false;
  const canStaticCheck = () => workspace && problem && canCheckDraftWithoutPreview;
  let busy = false;
  let reading = workspace;
  let buildTimer: number | undefined;
  let buildPending = false;
  let replaySource: {source: string; time: number} | undefined;
  let downloadUrl: string | undefined;
  let projectExport: {controller: AbortController; source: string; path: string} | undefined;
  let projectMessage: {source: string; path: string; message: string} | undefined;
  let currentErrorCount = 0;
  let jumpFlashCleanup: (() => void) | undefined;
  let buildReadyCleanup: (() => void) | undefined;
  const hasUnsaved = () => editor.value !== original && editor.value !== savedCopy;
  const signalInteraction = () => sample.dispatchEvent(new Event('scene-interaction'));
  const signalDocument = () => sample.dispatchEvent(new Event('scene-document'));
  bindRecording(shell);
  shell.addEventListener('scene-recording-open', updateControls);

  function markCurrentCell() {
    const next = editor.value === compiled ? timedCells.findLast(cell => cell.time <= seconds + 0.001)?.element : undefined;
    if (next === activeCell) return;
    activeCell?.removeAttribute('data-current');
    activeCell = next;
    activeCell?.setAttribute('data-current', '');
  }

  function updateKeyframes(keyframes: SourceKeyframe[] = sourceKeyframes) {
    sourceKeyframes = keyframes;
    const rows = new Map(keyframes.map(({line, element}) => [line, element]));
    timedCells = (player?.timelineMarkers ?? [])
      .filter(marker => marker.kind === 'keyframe' || marker.kind === 'scene')
      .map(marker => ({time: marker.t, element: marker.line ? rows.get(marker.line) : undefined}));
    markCurrentCell();
  }

  function renderSource() {
    updateKeyframes([]);
    highlight.render();
    updateDownload();
  }

  function currentCheckedDraft() {
    return checkedDraft?.source === editor.value && checkedDraft.path === shell.dataset.source
      ? checkedDraft.result : undefined;
  }

  function updateDownload() {
    if (!download) return;
    if (downloadUrl) URL.revokeObjectURL(downloadUrl);
    downloadUrl = undefined;
    const source = editor.value;
    const path = shell.dataset.source!;
    for (const item of [projectExport, projectMessage]) {
      if (!item || (!reading && item.source === source && item.path === path)) continue;
      if ('controller' in item) {
        item.controller.abort();
        projectExport = undefined;
      } else {
        projectMessage = undefined;
      }
    }
    if (!id || reading) {
      download.removeAttribute('href');
      if (projectDownload) projectDownload.disabled = true;
      syncProjectDownloadTip(t('web-client-export-checking'));
      updateExportNotice([]);
      return;
    }
    // Keep older embedded tutorials' standalone layout behavior. In the
    // Playground the source action promises exactly the visible draft.
    const portable = projectDownload ? source : withFilmLayout(source, sharedLayout, carriage);
    const edited = Boolean(projectDownload) && source !== canonical;
    if (projectDownload || portable !== canonical) downloadUrl = URL.createObjectURL(new Blob([portable], {type: 'text/plain'}));
    download.href = downloadUrl ?? path;
    download.download = downloadFilename(id, edited);
    if (workspace) filename.textContent = download.download;
    const draft = player ? undefined : currentCheckedDraft();
    const bundle = draft?.dependencies ?? player?.sourceDependencies;
    const checked = Boolean(bundle && !busy && source !== failedSource && (draft || source === compiled));
    const files = checked && bundle ? externalDownloadFiles(
      source, bundle, new URL(path, document.baseURI).href, portable !== source,
    ) : [];
    if (projectDownload) projectDownload.disabled = !checked || !(draft || player?.sourceProject) || !!projectExport;
    const disabledReason = disabledProjectReason(source, checked, draft);
    syncProjectDownloadTip(disabledReason);
    updateExportNotice(files, !checked, disabledReason);
  }

  function syncProjectDownloadTip(reason?: string) {
    if (!projectDownloadWrap) return;
    if (reason) {
      projectDownloadWrap.title = reason;
      projectDownloadWrap.setAttribute('data-disabled', '');
    } else {
      projectDownloadWrap.removeAttribute('title');
      projectDownloadWrap.removeAttribute('data-disabled');
    }
  }

  function disabledProjectReason(
    source: string,
    checked: boolean,
    draft: CheckedSourceProject | undefined,
  ): string | undefined {
    if (!projectDownload || !projectDownload.disabled) return undefined;
    if (projectExport) return t('web-client-export-packing');
    if (failedSource !== undefined && source === failedSource) return t('web-client-export-fix-errors');
    if (reading || !id || busy || draftCheck || buildTimer !== undefined || buildPending
      || (source !== compiled && (Boolean(player) || canStaticCheck()))) {
      return t('web-client-export-checking');
    }
    if (checked && !(draft || player?.sourceProject)) return t('web-client-export-unsupported');
    return t('web-client-export-unverified');
  }

  function updateExportNotice(files: string[], _unverified = false, _disabledReason?: string) {
    if (!exportPanel || !exportNote || !exportFiles || !exportStatus) return;
    const canDownload = download!.hasAttribute('href');
    exportNote.textContent = '';
    exportFiles.hidden = !canDownload || !files.length;
    if (exportFiles.hidden) exportFiles.open = false;
    exportFiles.querySelector('summary')!.textContent = files.length
      ? t('web-client-export-file-list', {count: files.length}) : '';
    const list = exportFiles.querySelector('ul')!;
    if (Array.from(list.children).map(item => item.textContent).join('\n') !== files.join('\n')) {
      list.replaceChildren(...files.map(path => {
        const item = document.createElement('li');
        item.textContent = path;
        return item;
      }));
    }
    exportStatus.textContent = projectExport
      ? t('web-client-export-packing')
      : projectMessage?.message ?? (canDownload && savedCopy === editor.value
        ? t('web-client-export-downloaded', {filename: download!.download}) : '');
    exportPanel.hidden = !exportNote.textContent && !exportStatus.textContent && exportFiles.hidden;
  }

  function packProject(files: Record<string, Uint8Array<ArrayBuffer>>, signal: AbortSignal) {
    signal.throwIfAborted();
    return new Promise<Blob>((resolve, reject) => {
      const worker = new Worker(new URL('../lib/project-zip.worker.ts', import.meta.url), {type: 'module'});
      const stop = () => {
        worker.terminate();
        signal.removeEventListener('abort', cancel);
      };
      const cancel = () => { stop(); reject(signal.reason); };
      const fail = () => { stop(); reject(new Error('Could not create project ZIP')); };
      signal.addEventListener('abort', cancel, {once: true});
      worker.onerror = fail;
      worker.onmessageerror = fail;
      worker.onmessage = ({data}) => {
        if (data instanceof Blob) { stop(); resolve(data); }
        else fail();
      };
      // The files are export-owned copies. Transfer them rather than clone them.
      try { worker.postMessage(files, Object.values(files).map(bytes => bytes.buffer)); }
      catch { fail(); }
    });
  }

  async function downloadProject() {
    if (!projectDownload || projectDownload.disabled || !download) return;
    const owner = player;
    const draft = owner ? undefined : currentCheckedDraft();
    const path = shell.dataset.source!;
    const source = editor.value;
    const url = new URL(path, document.baseURI).href;
    const name = download.download.replace(/\.amx$/, '.zip');
    const controller = new AbortController();
    const job = {controller, source, path};
    projectExport = job;
    projectMessage = undefined;
    updateDownload();
    try {
      const relocated = relocatedProjectEntry(url);
      const snapshot = draft ? draft.project(relocated) : owner?.sourceProject?.(source, relocated);
      if (!snapshot) throw new Error('No portable source snapshot');
      const files = await projectFiles(source, url, snapshot, controller.signal);
      const archive = await packProject(files, controller.signal);
      if (projectExport !== job || owner !== player || editor.value !== source) return;
      const objectUrl = URL.createObjectURL(archive);
      const link = document.createElement('a');
      link.href = objectUrl;
      link.download = name;
      document.body.append(link);
      link.click();
      link.remove();
      window.setTimeout(() => URL.revokeObjectURL(objectUrl), 30_000);
      savedCopy = source;
      projectMessage = {path, source, message: t('web-client-export-downloaded', {filename: name})};
    } catch (error) {
      if (controller.signal.aborted || owner !== player) return;
      const message = error instanceof ProjectDownloadError
        ? error.reason === 'size' ? t('web-client-export-too-large')
          : t(error.reason === 'asset' ? 'web-client-export-unavailable' : 'web-client-export-nonportable', {file: error.file})
        : t('web-client-export-failed');
      projectMessage = {path, source, message};
    } finally {
      if (projectExport === job) {
        projectExport = undefined;
        updateDownload();
      }
    }
  }

  function revealCurrentCell() {
    if (panel.hidden || !activeCell) return;
    const header = activeCell.firstElementChild!.getBoundingClientRect();
    const top = header.top - guide.getBoundingClientRect().top;
    if (top < editor.scrollTop || top + header.height > editor.scrollTop + editor.clientHeight) {
      editor.scrollTop = top;
      highlight.sync();
    }
  }

  function paint() {
    const duration = Number(slider.max);
    timeline.paint(seconds);
    clock.value = seconds.toFixed(2) + 's';
    controls.toggleAttribute('data-playing', playing);
    controlText.textContent = problem ? t('web-client-retry') : playing ? t('web-client-pause') : seconds >= duration ? t('web-client-replay') : t('web-client-play');
    if (!panel.hidden) markCurrentCell();
  }

  function updateControls() {
    const surface = shell.querySelector<HTMLElement>('.scene-surface');
    const stageErrorVisible = problem && Boolean(shell.querySelector('[data-stage-error]:not([hidden])')) && !surface?.hidden;
    controls.disabled = busy || reading || stageErrorVisible;
    if (stageRetry) stageRetry.disabled = busy || reading;
    slider.disabled = busy || reading || !player;
    if (replayEdit) replayEdit.hidden = busy || reading || !player || editor.value !== compiled || compiled === canonical;
    reset.disabled = reading || !id || (editor.value === original && compiled === original);
    editor.readOnly = reading || !id;
    sample.toggleAttribute('data-scene-busy', busy || reading);
    for (const control of presets) {
      control.disabled = busy || !player;
      const value = String(numericDefault(compiled, control.name));
      if (control instanceof HTMLSelectElement) {
        control.value = [...control.options].some(option => option.value === value) ? value : '';
      } else {
        control.setAttribute('aria-pressed', String(control.value === value));
      }
    }
    sample.dispatchEvent(new Event('scene-controls'));
  }

  function pause() {
    cancelAnimationFrame(frame);
    player?.pause();
    playing = false;
  }

  function seek(time: number) {
    pause();
    seconds = Math.min(Math.max(0, time), Number(slider.max));
    player?.seek(seconds);
    paint();
  }

  function selectLine(line: number, from = 0, length?: number) {
    const lines = editor.value.split('\n');
    const start = lines.slice(0, line - 1).reduce((offset, text) => offset + text.length + 1, 0);
    if (matchMedia('(pointer: fine)').matches) editor.focus({preventScroll: true});
    editor.setSelectionRange(start + from, start + (length === undefined ? lines[line - 1]?.length ?? 0 : from + length));
    const style = getComputedStyle(editor);
    const measure = document.createElement('div');
    measure.className = 'source-wrap';
    Object.assign(measure.style, {
      position: 'fixed', visibility: 'hidden', width: editor.clientWidth + 'px',
      paddingLeft: style.paddingLeft, paddingRight: style.paddingRight,
      font: style.font, letterSpacing: style.letterSpacing,
    });
    measure.textContent = editor.value.slice(0, start + from) + '\u200b';
    document.body.append(measure);
    editor.scrollTop = Math.max(0, measure.getBoundingClientRect().height - 3 * parseFloat(style.lineHeight));
    measure.remove();
    highlight.sync();
    const bounds = editor.getBoundingClientRect();
    if (bounds.bottom <= 0 || bounds.top >= window.innerHeight) editor.scrollIntoView({block: 'nearest'});
    flashJumpLine(line);
  }

  function flashJumpLine(line: number) {
    jumpFlashCleanup?.();
    jumpFlashCleanup = undefined;
    const scope = editor.closest('.source-editor') ?? guide;
    const target = scope.querySelector<HTMLElement>(
      `.source-guide-line[data-line="${line}"], .source-line[data-line="${line}"], [data-line="${line}"]`,
    );
    if (!target) return;
    target.classList.remove('is-jump-flash');
    void target.offsetWidth;
    target.classList.add('is-jump-flash');
    const clear = () => {
      window.clearTimeout(timer);
      target.removeEventListener('animationend', clear);
      target.classList.remove('is-jump-flash');
      if (jumpFlashCleanup === clear) jumpFlashCleanup = undefined;
    };
    const timer = window.setTimeout(clear, 450);
    target.addEventListener('animationend', clear, {once: true});
    jumpFlashCleanup = clear;
  }

  function pulseBuildReady() {
    buildReadyCleanup?.();
    buildReadyCleanup = undefined;
    diagnosticCounts.classList.remove('is-build-ready');
    void diagnosticCounts.offsetWidth;
    diagnosticCounts.classList.add('is-build-ready');
    const clear = () => {
      window.clearTimeout(timer);
      diagnosticCounts.removeEventListener('animationend', clear);
      diagnosticCounts.classList.remove('is-build-ready');
      if (buildReadyCleanup === clear) buildReadyCleanup = undefined;
    };
    const timer = window.setTimeout(clear, 260);
    diagnosticCounts.addEventListener('animationend', clear, {once: true});
    buildReadyCleanup = clear;
  }

  function syncDiagnosticBadges() {
    currentErrorCount = diagnostics.querySelectorAll('.diagnostic[data-severity="error"]').length;
    const warningCount = diagnostics.querySelectorAll('.diagnostic[data-severity="warning"]').length;
    if (currentErrorCount > 0) diagnosticCounts.dataset.severity = 'error';
    else if (warningCount > 0) diagnosticCounts.dataset.severity = 'warning';
    else diagnosticCounts.removeAttribute('data-severity');
    if (collapsedErrors) {
      collapsedErrors.hidden = !panel.hidden || currentErrorCount === 0;
      const countText = currentErrorCount > 0
        ? t('web-client-diagnostic-count-error', {count: currentErrorCount})
        : '';
      collapsedErrors.textContent = countText;
      if (countText) collapsedErrors.setAttribute('aria-label', `${countText} · ${t('web-client-view-source')}`);
      else collapsedErrors.removeAttribute('aria-label');
    }
  }

  function renderDiagnostics() {
    if (!player || editor.value !== compiled || editor.value === failedSource) return;
    diagnostics.removeAttribute('data-pending');
    showProblems([
      ...buildProblems.map(diagnostic => ({diagnostic})),
      ...(player.frameDiagnostics?.diagnostics ?? []).map(({scene, diagnostic}) => ({
        scene, diagnostic, phase: 'render' as const,
      })),
    ]);
    syncDiagnosticBadges();
  }

  function clearDiagnostics() {
    buildReadyCleanup?.();
    status.textContent = '';
    failedSource = undefined;
    showProblems([]);
    const checking = Boolean(player) || canStaticCheck();
    diagnostics.toggleAttribute('data-pending', checking);
    diagnosticCounts.textContent = t(checking ? 'web-client-diagnostics-checking' : 'web-client-diagnostics-unchecked');
    syncDiagnosticBadges();
  }

  function showDiagnostics(error: unknown, retained: boolean) {
    const items = diagnosticsFrom(error);
    const problems = items.length
      ? items.map(diagnostic => ({diagnostic}))
      : [{diagnostic: {severity: 'error' as const, phase: 'build' as const, message: readableError(error, t)}}];
    diagnostics.removeAttribute('data-pending');
    failedSource = editor.value;
    status.textContent = retained ? t('web-client-editor-preview-retained') : '';
    showProblems(problems, true);
    syncDiagnosticBadges();
    updateDownload();
  }

  function tick() {
    if (!player || !playing) return;
    seconds = player.time;
    if (seconds >= player.duration) pause();
    paint();
    if (playing) frame = requestAnimationFrame(tick);
  }

  function play() {
    if (!player) return;
    if (seconds >= player.duration) player.seek(0);
    playing = true;
    player.play();
    tick();
  }

  function syncOpenPanelDiagnostics(targetPlayer: NonNullable<typeof player>, targetCompiled: string) {
    targetPlayer.setAttribute('data-editor-diagnostics', '');
    const token = sceneRequest;
    void targetPlayer.ensureEditorDiagnostics?.().then(diags => {
      if (
        sceneRequest === token &&
        player === targetPlayer &&
        !panel.hidden &&
        compiled === targetCompiled &&
        editor.value === targetCompiled &&
        failedSource === undefined
      ) {
        buildProblems = diags;
        renderDiagnostics();
      }
    });
  }

  function setPanel(open: boolean, interactive = true) {
    const anchor = interactive ? inspect.getBoundingClientRect().top : 0;
    panel.hidden = !open;
    highlight.setVisible(open);
    sample.toggleAttribute('data-source-open', open);
    inspect.setAttribute('aria-expanded', String(open));
    inspect.querySelector('span')!.textContent = open ? t('web-client-hide-source') : t('web-client-view-source');
    if (stageOpenSource) stageOpenSource.hidden = open;
    if (open && player && !reading) syncOpenPanelDiagnostics(player, compiled);
    syncDiagnosticBadges();
    if (!interactive) return;
    if (open) {
      highlight.sync();
      seek(player?.time ?? seconds);
      panel.focus({preventScroll: true});
    } else {
      inspect.focus({preventScroll: true});
    }
    // Keep the controls at the same viewport position when the player resizes.
    const offset = inspect.getBoundingClientRect().top - anchor;
    if (Math.abs(offset) >= 1) window.scrollBy({top: offset, behavior: 'instant'});
  }

  function fail(error: unknown) {
    pause();
    if (player && compiled !== original) previousPreview = compiled;
    player = undefined;
    resetPlayer(shell);
    compiled = canonical;
    if (failedSource === undefined) {
      showProblems([]);
      diagnostics.removeAttribute('data-pending');
      diagnosticCounts.textContent = t('web-client-diagnostics-unchecked');
      syncDiagnosticBadges();
    }
    problem = true;
    canCheckDraftWithoutPreview = isGpuUnavailableError(error);
    projectExport?.controller.abort();
    projectExport = undefined;
    updateDownload();
    showPlaybackFailure(shell, error);
    if (workspace && !reading && canCheckDraftWithoutPreview) {
      buildPending = true;
      void buildDraft();
    }
    signalDocument();
    paint();
    updateControls();
  }

  async function finishPlayerLoad(
    loadedPlayer: NonNullable<typeof player>,
    initialDiagnostics: readonly PlayerDiagnostic[],
    autoplay: boolean,
    sourceWasOpen: boolean,
    token: number,
  ) {
    checkedDraft = undefined;
    buildProblems = initialDiagnostics;
    let appliedPrevious = false;
    if (previousPreview !== undefined && previousPreview !== canonical) {
      buildProblems = await loadedPlayer.applySource(previousPreview);
      if (sceneRequest !== token || player !== loadedPlayer) return;
      compiled = previousPreview;
      appliedPrevious = true;
    }
    if (editor.value === compiled) {
      failedSource = undefined;
      status.textContent = '';
    }
    if (!panel.hidden && !sourceWasOpen) {
      syncOpenPanelDiagnostics(loadedPlayer, compiled);
    }
    renderDiagnostics();
    previousPreview = undefined;
    timeline.setDocument(loadedPlayer);
    updateKeyframes();
    if (appliedPrevious) {
      seek(seconds);
    } else {
      const target = Math.min(Math.max(0, seconds), loadedPlayer.duration);
      if (Math.abs((loadedPlayer.time ?? 0) - target) >= 1e-4) seek(seconds);
      else {
        seconds = target;
        paint();
      }
    }
    if (autoplay && (sourceWasOpen || panel.hidden)) play();
    signalDocument();
    if (buildTimer === undefined) buildPending = editor.value !== compiled;
  }

  function start(autoplay: boolean, token = ++sceneRequest) {
    const promise = (async () => {
      cancelDraftCheck();
      const hadFocus = document.activeElement === controls;
      const sourceWasOpen = !panel.hidden;
      if (sourceWasOpen) highlight.setVisible(true);
      problem = false;
      canCheckDraftWithoutPreview = false;
      busy = true;
      updateControls();
      closeRecording(shell);
      try {
        const loaded = await loadPlayer(shell, {
          initialSource: canonical,
          initialTime: seconds,
          editorDiagnostics: workspace || sourceWasOpen,
        });
        if (sceneRequest !== token) return;
        player = loaded;
        await finishPlayerLoad(loaded, loaded.buildDiagnostics ?? [], autoplay, sourceWasOpen, token);
      } catch (error) {
        if (sceneRequest !== token || isCancellationError(error)) return;
        if (editor.value === canonical && diagnosticsFrom(error).length) showDiagnostics(error, false);
        fail(error);
      } finally {
        if (pendingStart?.token === token) pendingStart = undefined;
        if (sceneRequest === token) {
          busy = false;
          updateControls();
          if (hadFocus && document.activeElement === document.body) {
            const fallback = shell.querySelector<HTMLButtonElement>('.scene-fallback:not([hidden]) .watch-recording');
            (fallback ?? controls).focus({preventScroll: true});
          }
          updateDownload();
          await buildDraft();
        }
      }
    })();
    pendingStart = {token, promise};
    return promise;
  }

  async function switchLoadedScene(autoplay: boolean, token: number) {
    const currentPlayer = player;
    if (!currentPlayer?.loadScene) return;
    const sourceWasOpen = !panel.hidden;
    if (sourceWasOpen) highlight.setVisible(true);
    problem = false;
    canCheckDraftWithoutPreview = false;
    busy = true;
    updateControls();
    closeRecording(shell);
    try {
      const diags = await currentPlayer.loadScene({
        src: shell.dataset.source!,
        source: canonical,
        vars: localeVarsFor(canonical, shell.dataset.source, document.documentElement.lang) ?? {},
        time: seconds,
        title: shell.dataset.title,
        editorDiagnostics: workspace || sourceWasOpen,
      });
      if (sceneRequest !== token || player !== currentPlayer) return;
      await finishPlayerLoad(currentPlayer, diags, autoplay, sourceWasOpen, token);
    } catch (error) {
      if (sceneRequest !== token || isCancellationError(error)) return;
      if (editor.value === canonical && diagnosticsFrom(error).length) showDiagnostics(error, false);
      fail(error);
    } finally {
      if (sceneRequest === token) {
        busy = false;
        updateControls();
        updateDownload();
        await buildDraft();
      }
    }
  }

  async function buildDraft() {
    if (!player && !canStaticCheck()) {
      buildPending = false;
      return;
    }
    if (busy || draftCheck || !id || !buildPending || reading) return;
    buildPending = false;
    if (!player) {
      await checkDraftWithoutPreview();
      return;
    }
    const submitted = editor.value;
    const replay = replaySource?.source === submitted ? replaySource : undefined;
    replaySource = undefined;
    if (submitted === compiled) {
      renderDiagnostics();
      return;
    }
    const preview = player;
    const token = sceneRequest;
    busy = true;
    updateControls();
    try {
      const items = await preview.applySource(submitted);
      if (sceneRequest !== token || player !== preview) return;
      // applySource resets the runtime clock. Restore the visible playhead and
      // preserve its playback state without restarting the film.
      compiled = submitted;
      buildProblems = items;
      if (editor.value === submitted) {
        failedSource = undefined;
        renderDiagnostics();
        if (currentErrorCount === 0) pulseBuildReady();
      }
      timeline.setDocument(preview);
      updateKeyframes();
      if (replay && editor.value === submitted) {
        seek(replay.time);
        play();
      } else {
        seconds = Math.min(seconds, preview.duration);
        preview.seek(seconds);
        if (seconds >= preview.duration) pause();
        paint();
      }
      signalDocument();
    } catch (error) {
      if (sceneRequest === token && !isCancellationError(error) && player === preview && editor.value === submitted) {
        showDiagnostics(error, true);
        if (replay && panel.hidden && presetStatus) presetStatus.textContent = status.textContent;
      }
    } finally {
      if (sceneRequest === token) {
        busy = false;
        updateControls();
        updateDownload();
        void buildDraft();
      }
    }
  }

  async function checkDraftWithoutPreview() {
    const source = editor.value;
    const path = shell.dataset.source!;
    const previous = checkedDraft?.path === path ? checkedDraft.result.modules : undefined;
    const controller = new AbortController();
    draftCheck = controller;
    const current = () => draftCheck === controller && !controller.signal.aborted && !player && !reading
      && editor.value === source && shell.dataset.source === path;
    diagnostics.setAttribute('data-pending', '');
    diagnosticCounts.textContent = t('web-client-diagnostics-checking');
    try {
      const sdk = await loadPlayerModule(shell.dataset.module!);
      if (!current()) return;
      if (!sdk.checkSourceProject) {
        diagnostics.removeAttribute('data-pending');
        diagnosticCounts.textContent = t('web-client-diagnostics-unchecked');
        syncDiagnosticBadges();
        return;
      }
      const result = await sdk.checkSourceProject(source, new URL(path, document.baseURI).href, controller.signal, previous);
      if (!current()) return;
      checkedDraft = {source, path, result};
      failedSource = undefined;
      status.textContent = '';
      diagnostics.removeAttribute('data-pending');
      showProblems(result.diagnostics.map(diagnostic => ({diagnostic})));
      syncDiagnosticBadges();
    } catch (error) {
      if (current()) {
        if (checkedDraft?.source === source && checkedDraft.path === path) checkedDraft = undefined;
        showDiagnostics(error, false);
      }
    } finally {
      if (draftCheck === controller) {
        draftCheck = undefined;
        updateDownload();
        void buildDraft();
      }
    }
  }

  function cancelDraftCheck() {
    const controller = draftCheck;
    draftCheck = undefined;
    controller?.abort();
  }

  function cancelQueuedBuild() {
    cancelDraftCheck();
    window.clearTimeout(buildTimer);
    buildTimer = undefined;
    buildPending = false;
    replaySource = undefined;
  }

  function queueBuild() {
    cancelQueuedBuild();
    buildTimer = window.setTimeout(() => {
      buildTimer = undefined;
      buildPending = true;
      void buildDraft();
    }, 350);
  }

  function showSource() {
    signalInteraction();
    if (panel.hidden) setPanel(true);
  }

  function snapshot(): EditorDraft | undefined {
    if (!id) return;
    return {
      scene: id, source: editor.value, compiled, time: player?.time ?? selectedTime,
      selection: draftSelection(editor), scroll: editor.scrollTop, sourceOpen: !panel.hidden, savedCopy,
    };
  }

  let selectedTime: number | undefined;

  function setReading(value: boolean) {
    if (value) cancelDraftCheck();
    reading = value;
    updateControls();
    updateDownload();
    if (!reading && !player && workspace && problem && canCheckDraftWithoutPreview && !currentCheckedDraft()) {
      buildPending = true;
      void buildDraft();
    }
  }

  function sourceError(error: unknown) {
    const message = t('web-client-editor-source-failed') + ' ' + readableError(error, t);
    const sceneStatus = shell.querySelector('.scene-status');
    if (player) {
      if (sceneStatus) sceneStatus.textContent = message;
    } else {
      const stageError = shell.querySelector<HTMLElement>('[data-stage-error]');
      if (sceneStatus) sceneStatus.textContent = stageError ? '' : message;
      showStageError(shell, 'compile-error', message);
      if (!id) problem = true;
    }
    paint();
    setReading(false);
  }

  function replaceScene(scene: SceneSource) {
    cancelQueuedBuild();
    pause();
    const token = ++sceneRequest;
    const reusePlayer = Boolean(player && typeof player.loadScene === 'function');
    if (!reusePlayer) {
      resetPlayer(shell);
      player = undefined;
    }
    buildProblems = [];
    checkedDraft = undefined;
    id = scene.id;
    shell.dataset.source = scene.path;
    shell.dataset.title = scene.title;
    mount.setAttribute('aria-label', t('web-client-playback', {title: scene.title}));
    filename.textContent = `${id}.amx`;
    original = scene.source;
    compiled = canonical = scene.canonical;
    previousPreview = scene.draft?.compiled;
    savedCopy = scene.draft?.savedCopy ?? null;
    selectedTime = scene.draft?.time ?? scene.time;
    seconds = selectedTime ?? 0;
    editor.value = scene.draft?.source ?? original;
    editor.scrollTop = 0;
    clearDiagnostics();
    timeline.setDocument({duration: Math.max(1, seconds)});
    signalDocument();
    if (scene.draft) restoreEditor(scene.draft);
    reading = false;
    renderSource();
    paint();
    const autoplay = selectedTime === undefined && !media.matches;
    if (reusePlayer) void switchLoadedScene(autoplay, token);
    else void start(autoplay, token);
  }

  function restoreEditor(draft: EditorDraft) {
    editor.value = draft.source;
    if (draft.sourceOpen !== undefined) setPanel(draft.sourceOpen, false);
    editor.setSelectionRange(...draft.selection);
    editor.scrollTop = draft.scroll;
  }

  function changeParameter(name: string, value: number, replayFrom = 0) {
    const source = withOverride(editor.value, name, value);
    cancelQueuedBuild();
    clearDiagnostics();
    if (presetStatus) presetStatus.textContent = '';
    editor.value = source;
    renderSource();
    replaySource = {source, time: replayFrom};
    buildPending = true;
    return player ? buildDraft() : busy ? Promise.resolve() : start(false);
  }

  if (workspace || (sample.hasAttribute('data-source-open') && !sample.hasAttribute('data-deferred'))) highlight.setVisible(true);
  editor.addEventListener('focus', () => highlight.setVisible(true), {once: true});
  inspect.addEventListener('click', () => {
    if (panel.hidden) showSource();
    else setPanel(false);
  });
  sample.querySelector<HTMLButtonElement>('[data-experiment-token]')?.addEventListener('click', event => {
    const {experimentToken, experimentTime, experimentValue} = (event.currentTarget as HTMLButtonElement).dataset;
    const lines = editor.value.split('\n');
    const line = lines.findIndex(text => text.includes(experimentToken!));
    showSource();
    if (player) seek(Number(experimentTime));
    if (line >= 0) {
      const start = lines[line].indexOf(experimentToken!);
      const offset = experimentValue ? experimentToken!.lastIndexOf(experimentValue) : -1;
      selectLine(line + 1, start + Math.max(offset, 0), offset >= 0 ? experimentValue!.length : experimentToken!.length);
    }
  });
  slider.addEventListener('change', revealCurrentCell);
  replayEdit?.addEventListener('click', () => {
    signalInteraction();
    seek(0);
    play();
  });
  reset.addEventListener('click', async () => {
    if (workspace && hasUnsaved()) {
      const confirmed = await confirmDialog({
        title: t('web-dialog-confirm-reset-title'),
        message: t('web-client-editor-confirm-reset'),
        confirmLabel: t('web-dialog-confirm-reset'),
        cancelLabel: t('web-dialog-cancel'),
        danger: true,
      });
      if (!confirmed) return;
    }
    cancelQueuedBuild();
    editor.value = original;
    editor.scrollTop = 0;
    clearDiagnostics();
    if (presetStatus) presetStatus.textContent = '';
    renderSource();
    updateControls();
    buildPending = true;
    void buildDraft();
  });
  editor.addEventListener('input', event => {
    clearDiagnostics();
    if (!(event as InputEvent).isComposing) queueBuild();
    renderSource();
    updateControls();
    if (presetStatus) presetStatus.textContent = '';
  });
  stageRetry?.addEventListener('click', () => {
    signalInteraction();
    if (busy || reading) return;
    if (!id) { sample.dispatchEvent(new Event('scene-retry')); return; }
    if (!player) void start(true);
  });
  stageOpenSource?.addEventListener('click', () => {
    showSource();
  });
  collapsedErrors?.addEventListener('click', () => {
    showSource();
    diagnostics.open = true;
    diagnostics.focus();
  });
  editor.addEventListener('compositionstart', cancelQueuedBuild);
  editor.addEventListener('compositionend', queueBuild);
  for (const control of presets) {
    const eventName = control instanceof HTMLSelectElement ? 'change' : 'click';
    control.addEventListener(eventName, () => {
      if (!player || busy) return;
      const hadFocus = document.activeElement === control;
      try {
        void changeParameter(control.name, Number(control.value), Number(control.dataset.replayFrom || 0)).finally(() => {
          if (hadFocus && !control.disabled && document.activeElement === document.body) {
            control.focus({preventScroll: true});
          }
        });
      } catch (error) {
        if (presetStatus) presetStatus.textContent = readableError(error, t);
        updateControls();
      }
    });
  }
  controls.addEventListener('click', () => {
    signalInteraction();
    if (!id) { sample.dispatchEvent(new Event('scene-retry')); return; }
    if (!player) { void start(true); return; }
    if (playing) seek(player!.time);
    else play();
  });
  media.addEventListener('change', () => { if (media.matches && playing) seek(player!.time); });
  shell.addEventListener('amxframediagnostics', event => {
    if (event.target === player && editor.value === compiled && failedSource === undefined) renderDiagnostics();
  });
  shell.addEventListener('amxerror', event => {
    if (player) fail((event as CustomEvent).detail.error);
  });
  projectDownload?.addEventListener('click', () => { void downloadProject(); });
  download?.addEventListener('click', () => {
    if (!download.hasAttribute('href')) return;
    savedCopy = editor.value;
    projectMessage = undefined;
    // Let the link start its Blob download before refreshing its URL.
    window.setTimeout(updateDownload, 0);
  });

  if (transferred) restoreEditor(transferred);
  if (!workspace) transferEditor(transferKey, snapshot);
  renderSource();
  clearDiagnostics();
  updateControls();
  const autoplay = sample.hasAttribute('data-autoplay');
  const deferred = sample.hasAttribute('data-deferred');
  if (id && !deferred) void start(autoplay && !transferred && !media.matches);
  return {
    seek, pause, play, showSource, selectLine, changeParameter, snapshot, hasUnsaved, setReading, sourceError, replaceScene,
    enableHighlight: () => highlight.setVisible(true),
    mount: (auto = false) => {
      if (!panel.hidden) highlight.setVisible(true);
      if (player) return Promise.resolve();
      if (pendingStart && pendingStart.token === sceneRequest) return pendingStart.promise;
      return start(auto && !media.matches);
    },
    get loaded() { return Boolean(player); },
    get timelineMarkers() { return player ? player.timelineMarkers ?? [] : undefined; },
  };
}
