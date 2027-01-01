import {isCancellationError, isGpuUnavailableError, loadPlayer, loadPlayerModule, localeVarsFor, resetPlayer, showPlaybackFailure, showStageError} from './scene';
import {
  buildTimedCells,
  buildTransferKey,
  clampSeekTime,
  computeControlAvailability,
  computeFinishLoadSeekPlan,
  computeReplaceScenePlan,
  findActiveCell,
  findExperimentTokenRange,
  formatClockSeconds,
  hasUnsavedChanges,
  resolvePlayControlKey,
  type SceneSource,
  type TimedCell,
} from './editable-scene-state';
import {
  bindEditableSceneEvents,
  queryEditableSceneDom,
  replaceEditorValue,
  restartClassAnimation,
  revealCellInEditor,
  selectEditorLineDom,
  syncPresetControls,
} from './editable-scene-dom';
import {createSceneDiagnosticsController} from './editable-scene-diagnostics';
import {createSceneExportController} from './editable-scene-export';
import {confirmDialog} from '../lib/confirm-dialog';
import {diagnosticsFrom, readableError, type PlayerDiagnostic} from '../lib/errors';
import {draftSelection, takeEditorTransfer, transferEditor, type EditorDraft} from '../lib/editor-transfer';
import {clientUi} from '../lib/client-ui';
import {bindTimeline} from '../lib/timeline';
import {bindSourceEditor, type SourceKeyframe} from '../lib/source-highlight';
import {withOverride} from '../lib/overrides';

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

function bindEditableScene(sample: HTMLElement) {
  const dom = queryEditableSceneDom(sample);
  const {
    shell, controls, controlText, slider, clock, inspect, panel, editor, guide,
    replayEdit, reset, status, presets, presetStatus, download,
    stageRetry, stageOpenSource, filename, mount, diagnostics,
  } = dom;
  const timeline = bindTimeline(slider, time => { signalInteraction(); seek(time); });
  const highlight = bindSourceEditor(editor, () => loadPlayerModule(shell.dataset.module!), updateKeyframes);

  const media = matchMedia('(prefers-reduced-motion: reduce)');
  const workspace = sample.hasAttribute('data-workspace');
  let id = workspace ? '' : sample.id;
  let original = editor.value;
  let canonical = original;
  let savedCopy: string | null = null;
  const transferKey = buildTransferKey(sample.id, sample.hasAttribute('data-autoplay'));
  const stored = workspace ? undefined : takeEditorTransfer(transferKey);
  const transferred = stored?.scene === id ? stored : undefined;
  let previousPreview = transferred?.compiled;
  let compiled = original;
  let sourceKeyframes: SourceKeyframe[] = [];
  let timedCells: TimedCell<HTMLElement>[] = [];
  let activeCell: HTMLElement | undefined;
  let player: Awaited<ReturnType<typeof loadPlayer>> | undefined;
  let sceneRequest = 0;
  let pendingStart: {token: number; promise: Promise<void>} | undefined;
  let frame = 0;
  let playing = false;
  let seconds = transferred?.time ?? 0;
  let selectedTime: number | undefined;
  let problem = false;
  let canCheckDraftWithoutPreview = false;
  const canStaticCheck = () => workspace && problem && canCheckDraftWithoutPreview;
  let busy = false;
  let reading = workspace;
  let buildTimer: number | undefined;
  let buildPending = false;
  let replaySource: {source: string; time: number} | undefined;
  let jumpFlashCleanup: (() => void) | undefined;

  const hasUnsaved = () => hasUnsavedChanges(editor.value, original, savedCopy);
  const signalInteraction = () => sample.dispatchEvent(new Event('scene-interaction'));
  const signalDocument = () => sample.dispatchEvent(new Event('scene-document'));

  const diag = createSceneDiagnosticsController({
    dom,
    t,
    selectLine,
    markDiagnosticLines: highlight.markDiagnosticLines,
    getCompiled: () => compiled,
    getReading: () => reading,
    getCanStaticCheck: canStaticCheck,
    getPlayer: () => player,
    getSceneRequest: () => sceneRequest,
    onUpdateDownload: () => exporter.updateDownload(),
    onBuildDraft: () => { void buildDraft(); },
  });

  const exporter = createSceneExportController(dom, {
    workspace,
    t,
    getId: () => id,
    getSource: () => editor.value,
    getPath: () => shell.dataset.source!,
    getCanonical: () => canonical,
    getCompiled: () => compiled,
    getFailedSource: () => diag.failedSource,
    getReading: () => reading,
    getBusy: () => busy,
    getHasDraftCheck: () => diag.hasDraftCheck,
    getHasBuildTimer: () => buildTimer !== undefined,
    getBuildPending: () => buildPending,
    getCanStaticCheck: canStaticCheck,
    getPlayer: () => player,
    getCheckedDraft: diag.currentCheckedDraft,
    getSavedCopy: () => savedCopy,
    setSavedCopy: value => { savedCopy = value; },
  });

  function markCurrentCell() {
    const next = findActiveCell(timedCells, seconds, editor.value === compiled);
    if (next === activeCell) return;
    activeCell?.removeAttribute('data-current');
    activeCell = next;
    activeCell?.setAttribute('data-current', '');
  }

  function updateKeyframes(keyframes: SourceKeyframe[] = sourceKeyframes) {
    sourceKeyframes = keyframes;
    const rows = new Map(keyframes.map(({line, element}) => [line, element]));
    timedCells = buildTimedCells(player?.timelineMarkers ?? [], rows);
    markCurrentCell();
  }

  function renderSource() {
    updateKeyframes([]);
    highlight.render();
    exporter.updateDownload();
  }

  function paint() {
    const duration = Number(slider.max);
    timeline.paint(seconds);
    clock.value = formatClockSeconds(seconds);
    controls.toggleAttribute('data-playing', playing);
    controlText.textContent = t(resolvePlayControlKey({problem, playing, seconds, duration}));
    if (!panel.hidden) markCurrentCell();
  }

  function updateControls() {
    const surface = shell.querySelector<HTMLElement>('.scene-surface');
    const stageErrorVisible = problem && Boolean(shell.querySelector('[data-stage-error]:not([hidden])')) && !surface?.hidden;
    const state = computeControlAvailability({
      busy,
      reading,
      stageErrorVisible,
      hasPlayer: Boolean(player),
      hasId: Boolean(id),
      editorValue: editor.value,
      compiled,
      canonical,
      original,
    });
    controls.disabled = state.controlsDisabled;
    if (stageRetry) stageRetry.disabled = state.stageRetryDisabled;
    slider.disabled = state.sliderDisabled;
    if (replayEdit) replayEdit.hidden = state.replayEditHidden;
    reset.disabled = state.resetDisabled;
    editor.readOnly = state.editorReadOnly;
    sample.toggleAttribute('data-scene-busy', state.sceneBusy);
    syncPresetControls(presets, compiled, state.presetsDisabled);
    sample.dispatchEvent(new Event('scene-controls'));
  }

  function pause() {
    cancelAnimationFrame(frame);
    player?.pause();
    playing = false;
  }

  function seek(time: number) {
    pause();
    seconds = clampSeekTime(time, Number(slider.max));
    player?.seek(seconds);
    paint();
  }

  function selectLine(line: number, from = 0, length?: number) {
    selectEditorLineDom(editor, line, from, length, highlight.sync);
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
    const clear = restartClassAnimation(target, 'is-jump-flash', 450, () => {
      if (jumpFlashCleanup === clear) jumpFlashCleanup = undefined;
    });
    jumpFlashCleanup = clear;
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

  function setPanel(open: boolean, interactive = true) {
    const anchor = interactive ? inspect.getBoundingClientRect().top : 0;
    panel.hidden = !open;
    highlight.setVisible(open);
    sample.toggleAttribute('data-source-open', open);
    inspect.setAttribute('aria-expanded', String(open));
    inspect.querySelector('span')!.textContent = open ? t('web-client-hide-source') : t('web-client-view-source');
    if (stageOpenSource) stageOpenSource.hidden = open;
    if (open && player && !reading) diag.syncOpenPanel(player, compiled);
    diag.syncBadges();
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
    cancelQueuedBuild();
    pause();
    if (player && compiled !== original) previousPreview = compiled;
    player = undefined;
    resetPlayer(shell);
    compiled = canonical;
    diag.resetUnchecked();
    problem = true;
    canCheckDraftWithoutPreview = isGpuUnavailableError(error);
    exporter.abortExport();
    exporter.updateDownload();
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
    diag.clearCheckedDraft();
    diag.setBuildProblems(initialDiagnostics);
    let appliedPrevious = false;
    if (previousPreview !== undefined && previousPreview !== canonical) {
      diag.setBuildProblems(await loadedPlayer.applySource(previousPreview));
      if (sceneRequest !== token || player !== loadedPlayer) return;
      compiled = previousPreview;
      appliedPrevious = true;
    }
    if (editor.value === compiled) {
      diag.clearFailedSource();
      status.textContent = '';
    }
    if (!panel.hidden && !sourceWasOpen) diag.syncOpenPanel(loadedPlayer, compiled);
    diag.render();
    previousPreview = undefined;
    timeline.setDocument(loadedPlayer);
    updateKeyframes();
    const seekPlan = computeFinishLoadSeekPlan(appliedPrevious, seconds, loadedPlayer.duration, loadedPlayer.time);
    if (seekPlan.action === 'seek') seek(seekPlan.target);
    else {
      seconds = seekPlan.target;
      paint();
    }
    if (autoplay && (sourceWasOpen || panel.hidden)) play();
    signalDocument();
    if (buildTimer === undefined) buildPending = editor.value !== compiled;
  }

  function start(autoplay: boolean, token = ++sceneRequest) {
    const promise = (async () => {
      diag.cancelDraftCheck();
      const hadFocus = document.activeElement === controls;
      const sourceWasOpen = !panel.hidden;
      if (sourceWasOpen) highlight.setVisible(true);
      problem = false;
      canCheckDraftWithoutPreview = false;
      busy = true;
      updateControls();
      try {
        const loaded = await loadPlayer(shell, {
          initialSource: canonical,
          initialTime: seconds,
          editorDiagnostics: workspace || sourceWasOpen,
          autoplay,
        });
        if (sceneRequest !== token) return;
        player = loaded;
        await finishPlayerLoad(loaded, loaded.buildDiagnostics ?? [], autoplay, sourceWasOpen, token);
      } catch (error) {
        if (sceneRequest !== token || isCancellationError(error)) return;
        if (editor.value === canonical && diagnosticsFrom(error).length) diag.showError(error, false);
        fail(error);
      } finally {
        if (pendingStart?.token === token) pendingStart = undefined;
        if (sceneRequest === token) {
          busy = false;
          updateControls();
          if (hadFocus && document.activeElement === document.body) {
            controls.focus({preventScroll: true});
          }
          exporter.updateDownload();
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
      if (editor.value === canonical && diagnosticsFrom(error).length) diag.showError(error, false);
      fail(error);
    } finally {
      if (sceneRequest === token) {
        busy = false;
        updateControls();
        exporter.updateDownload();
        await buildDraft();
      }
    }
  }

  async function buildDraft() {
    if (!player && !canStaticCheck()) {
      buildPending = false;
      return;
    }
    if (busy || diag.hasDraftCheck || !id || !buildPending || reading) return;
    buildPending = false;
    if (!player) {
      await diag.checkDraftWithoutPreview();
      return;
    }
    const submitted = editor.value;
    const replay = replaySource?.source === submitted ? replaySource : undefined;
    replaySource = undefined;
    if (submitted === compiled) {
      diag.render();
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
      diag.setBuildProblems(items);
      if (editor.value === submitted) {
        diag.clearFailedSource();
        diag.render();
        if (diag.errorCount === 0) diag.pulseBuildReady();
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
        diag.showError(error, true);
        if (replay && panel.hidden && presetStatus) presetStatus.textContent = status.textContent;
      }
    } finally {
      if (sceneRequest === token) {
        busy = false;
        updateControls();
        exporter.updateDownload();
        void buildDraft();
      }
    }
  }

  function cancelQueuedBuild() {
    diag.cancelDraftCheck();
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

  function setReading(value: boolean) {
    if (value) diag.cancelDraftCheck();
    reading = value;
    sample.toggleAttribute('data-scene-reading', value);
    panel.setAttribute('aria-busy', String(value));
    updateControls();
    exporter.updateDownload();
    if (!reading && !player && workspace && problem && canCheckDraftWithoutPreview && !diag.currentCheckedDraft()) {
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
    const plan = computeReplaceScenePlan(scene, media.matches);
    diag.setBuildProblems([]);
    diag.clearCheckedDraft();
    id = scene.id;
    shell.dataset.source = scene.path;
    shell.dataset.title = scene.title;
    mount.setAttribute('aria-label', t('web-client-playback', {title: scene.title}));
    filename.textContent = plan.filename;
    original = scene.source;
    compiled = canonical = scene.canonical;
    previousPreview = plan.previousPreview;
    savedCopy = plan.savedCopy;
    selectedTime = plan.selectedTime;
    seconds = plan.seconds;
    editor.value = plan.editorValue;
    editor.scrollTop = 0;
    diag.clear();
    timeline.setDocument({duration: plan.timelineDuration});
    signalDocument();
    if (scene.draft) restoreEditor(scene.draft);
    reading = false;
    renderSource();
    paint();
    if (reusePlayer) void switchLoadedScene(plan.autoplay, token);
    else void start(plan.autoplay, token);
  }

  function restoreEditor(draft: EditorDraft) {
    editor.value = draft.source;
    if (draft.sourceOpen !== undefined) setPanel(draft.sourceOpen, false);
    editor.setSelectionRange(...draft.selection);
    editor.scrollTop = draft.scroll;
  }

  let programmaticEdit = false;
  function setEditorSourcePreservingUndo(source: string) {
    programmaticEdit = true;
    try {
      replaceEditorValue(editor, source);
    } finally {
      programmaticEdit = false;
    }
  }

  function changeParameter(name: string, value: number, replayFrom = 0) {
    const source = withOverride(editor.value, name, value);
    cancelQueuedBuild();
    diag.clear();
    if (presetStatus) presetStatus.textContent = '';
    setEditorSourcePreservingUndo(source);
    renderSource();
    replaySource = {source, time: replayFrom};
    buildPending = true;
    return player ? buildDraft() : busy ? Promise.resolve() : start(false);
  }

  function applyEditedSource(source: string) {
    if (source === editor.value) return Promise.resolve();
    cancelQueuedBuild();
    diag.clear();
    if (presetStatus) presetStatus.textContent = '';
    setEditorSourcePreservingUndo(source);
    renderSource();
    updateControls();
    buildPending = true;
    return player ? buildDraft() : busy ? Promise.resolve() : start(false);
  }

  if (workspace || (sample.hasAttribute('data-source-open') && !sample.hasAttribute('data-deferred'))) highlight.setVisible(true);
  bindEditableSceneEvents({
    sample, dom, media, workspace, t,
    onFocusEditor: () => highlight.setVisible(true),
    onTogglePanel: () => { if (panel.hidden) showSource(); else setPanel(false); },
    onExperimentToken: (experimentToken, experimentTime, experimentValue) => {
      const match = findExperimentTokenRange(editor.value, experimentToken, experimentValue);
      showSource();
      if (player) seek(Number(experimentTime));
      if (match) selectLine(match.line, match.from, match.length);
    },
    onRevealCurrentCell: () => revealCellInEditor(panel.hidden, activeCell, guide, editor, highlight.sync),
    onReplayEdit: () => { signalInteraction(); seek(0); play(); },
    onReset: async () => {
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
      savedCopy = null;
      editor.value = original;
      editor.scrollTop = 0;
      sample.dispatchEvent(new Event('scene-reset'));
      diag.clear();
      if (presetStatus) presetStatus.textContent = '';
      renderSource();
      updateControls();
      buildPending = true;
      void buildDraft();
    },
    onEditorInput: isComposing => {
      if (programmaticEdit) return;
      diag.clear();
      if (!isComposing) queueBuild();
      renderSource();
      updateControls();
      if (presetStatus) presetStatus.textContent = '';
    },
    onCompositionStart: cancelQueuedBuild,
    onCompositionEnd: queueBuild,
    onStageRetry: () => {
      signalInteraction();
      if (busy || reading) return;
      if (!id) { sample.dispatchEvent(new Event('scene-retry')); return; }
      if (!player) void start(true);
    },
    onStageOpenSource: showSource,
    onCollapsedErrors: () => {
      showSource();
      diagnostics.open = true;
      (diagnostics.querySelector<HTMLElement>('summary') ?? diagnostics).focus();
    },
    onPresetChange: control => {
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
    },
    onControlClick: () => {
      signalInteraction();
      if (!id) { sample.dispatchEvent(new Event('scene-retry')); return; }
      if (!player) { void start(true); return; }
      if (playing) seek(player!.time);
      else play();
    },
    onReducedMotionChange: () => { if (media.matches && playing) seek(player!.time); },
    onFrameDiagnostics: target => {
      if (target === player && editor.value === compiled && diag.failedSource === undefined) diag.render();
    },
    onAmxError: error => { if (player) fail(error); },
    onProjectDownload: () => { void exporter.downloadProject(); },
    onSourceDownload: () => {
      if (!download?.hasAttribute('href')) return;
      savedCopy = editor.value;
      exporter.clearProjectMessage();
      // Let the link start its Blob download before refreshing its URL.
      window.setTimeout(exporter.updateDownload, 0);
    },
  });

  if (transferred) restoreEditor(transferred);
  if (!workspace) transferEditor(transferKey, snapshot);
  renderSource();
  diag.clear();
  updateControls();
  const autoplay = sample.hasAttribute('data-autoplay');
  const deferred = sample.hasAttribute('data-deferred');
  if (id && !deferred) void start(autoplay && !transferred && !media.matches);
  return {
    seek, pause, play, showSource, selectLine, changeParameter, applyEditedSource, snapshot, hasUnsaved, setReading, sourceError, replaceScene,
    enableHighlight: () => highlight.setVisible(true),
    mount: (auto = false) => {
      if (!panel.hidden) highlight.setVisible(true);
      if (player) return Promise.resolve();
      if (pendingStart && pendingStart.token === sceneRequest) return pendingStart.promise;
      return start(auto && !media.matches);
    },
    get loaded() { return Boolean(player); },
    get playing() { return playing; },
    get timelineMarkers() { return player ? player.timelineMarkers ?? [] : undefined; },
  };
}
