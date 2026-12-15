import {loadPlayerModule, type CheckedSourceProject, type loadPlayer} from './scene';
import {
  fallbackBuildErrorProblems,
  mergeEditorDiagnostics,
} from './editable-scene-state';
import {
  restartClassAnimation,
  syncDiagnosticBadgeDom,
  type EditableSceneDom,
} from './editable-scene-dom';
import {diagnosticsFrom, readableError, type PlayerDiagnostic} from '../lib/errors';
import {bindEditorDiagnostics} from '../lib/editor-diagnostics';

import type {Translate} from '../lib/fluent';
type LoadedPlayer = Awaited<ReturnType<typeof loadPlayer>>;

export interface SceneDiagnosticsContext {
  dom: EditableSceneDom;
  t: Translate;
  selectLine: (line: number, from?: number, length?: number) => void;
  markDiagnosticLines: (lines: ReadonlyMap<number, NonNullable<PlayerDiagnostic['severity']>>) => void;
  getCompiled: () => string;
  getReading: () => boolean;
  getCanStaticCheck: () => boolean;
  getPlayer: () => LoadedPlayer | undefined;
  getSceneRequest: () => number;
  onUpdateDownload: () => void;
  onBuildDraft: () => void;
}

export function createSceneDiagnosticsController(ctx: SceneDiagnosticsContext) {
  const {dom, t} = ctx;
  const {shell, panel, editor, status, diagnostics, diagnosticCounts, collapsedErrors} = dom;
  const showProblems = bindEditorDiagnostics(
    diagnostics,
    t,
    () => editor.value,
    ctx.selectLine,
    ctx.markDiagnosticLines,
  );

  let buildProblems: readonly PlayerDiagnostic[] = [];
  let checkedDraft: {source: string; path: string; result: CheckedSourceProject} | undefined;
  let draftCheck: AbortController | undefined;
  let failedSource: string | undefined;
  let currentErrorCount = 0;
  let buildReadyCleanup: (() => void) | undefined;

  function syncBadges() {
    currentErrorCount = syncDiagnosticBadgeDom(diagnostics, diagnosticCounts, collapsedErrors, panel.hidden, t);
  }

  function pulseBuildReady() {
    buildReadyCleanup?.();
    buildReadyCleanup = undefined;
    const clear = restartClassAnimation(diagnosticCounts, 'is-build-ready', 260, () => {
      if (buildReadyCleanup === clear) buildReadyCleanup = undefined;
    });
    buildReadyCleanup = clear;
  }

  function currentCheckedDraft() {
    return checkedDraft?.source === editor.value && checkedDraft.path === shell.dataset.source
      ? checkedDraft.result : undefined;
  }

  function render() {
    const player = ctx.getPlayer();
    if (!player || editor.value !== ctx.getCompiled() || editor.value === failedSource) return;
    diagnostics.removeAttribute('data-pending');
    showProblems(mergeEditorDiagnostics(buildProblems, player.frameDiagnostics?.diagnostics ?? []));
    syncBadges();
  }

  function clear() {
    buildReadyCleanup?.();
    status.textContent = '';
    failedSource = undefined;
    showProblems([]);
    const checking = Boolean(ctx.getPlayer()) || ctx.getCanStaticCheck();
    diagnostics.toggleAttribute('data-pending', checking);
    diagnosticCounts.textContent = t(checking ? 'web-client-diagnostics-checking' : 'web-client-diagnostics-unchecked');
    syncBadges();
  }

  function showError(error: unknown, retained: boolean) {
    const problems = fallbackBuildErrorProblems(diagnosticsFrom(error), readableError(error, t));
    diagnostics.removeAttribute('data-pending');
    failedSource = editor.value;
    status.textContent = retained ? t('web-client-editor-preview-retained') : '';
    showProblems(problems, true);
    syncBadges();
    ctx.onUpdateDownload();
  }

  function resetUnchecked() {
    if (failedSource !== undefined) return;
    showProblems([]);
    diagnostics.removeAttribute('data-pending');
    diagnosticCounts.textContent = t('web-client-diagnostics-unchecked');
    syncBadges();
  }

  function syncOpenPanel(targetPlayer: LoadedPlayer, targetCompiled: string) {
    targetPlayer.setAttribute('data-editor-diagnostics', '');
    const token = ctx.getSceneRequest();
    void targetPlayer.ensureEditorDiagnostics?.().then(diags => {
      if (
        ctx.getSceneRequest() === token &&
        ctx.getPlayer() === targetPlayer &&
        !panel.hidden &&
        ctx.getCompiled() === targetCompiled &&
        editor.value === targetCompiled &&
        failedSource === undefined
      ) {
        buildProblems = diags;
        render();
      }
    });
  }

  function cancelDraftCheck() {
    const controller = draftCheck;
    draftCheck = undefined;
    controller?.abort();
  }

  async function checkDraftWithoutPreview() {
    const source = editor.value;
    const path = shell.dataset.source!;
    const previous = checkedDraft?.path === path ? checkedDraft.result.modules : undefined;
    const controller = new AbortController();
    draftCheck = controller;
    const current = () => draftCheck === controller && !controller.signal.aborted && !ctx.getPlayer() && !ctx.getReading()
      && editor.value === source && shell.dataset.source === path;
    diagnostics.setAttribute('data-pending', '');
    diagnosticCounts.textContent = t('web-client-diagnostics-checking');
    try {
      const sdk = await loadPlayerModule(shell.dataset.module!);
      if (!current()) return;
      if (!sdk.checkSourceProject) {
        diagnostics.removeAttribute('data-pending');
        diagnosticCounts.textContent = t('web-client-diagnostics-unchecked');
        syncBadges();
        return;
      }
      const result = await sdk.checkSourceProject(source, new URL(path, document.baseURI).href, controller.signal, previous);
      if (!current()) return;
      checkedDraft = {source, path, result};
      failedSource = undefined;
      status.textContent = '';
      diagnostics.removeAttribute('data-pending');
      showProblems(result.diagnostics.map(diagnostic => ({diagnostic})));
      syncBadges();
    } catch (error) {
      if (current()) {
        if (checkedDraft?.source === source && checkedDraft.path === path) checkedDraft = undefined;
        showError(error, false);
      }
    } finally {
      if (draftCheck === controller) {
        draftCheck = undefined;
        ctx.onUpdateDownload();
        ctx.onBuildDraft();
      }
    }
  }

  return {
    render,
    clear,
    showError,
    resetUnchecked,
    syncBadges,
    pulseBuildReady,
    syncOpenPanel,
    cancelDraftCheck,
    checkDraftWithoutPreview,
    currentCheckedDraft,
    setBuildProblems: (items: readonly PlayerDiagnostic[]) => { buildProblems = items; },
    clearCheckedDraft: () => { checkedDraft = undefined; },
    clearFailedSource: () => { failedSource = undefined; },
    get failedSource() { return failedSource; },
    get hasDraftCheck() { return Boolean(draftCheck); },
    get errorCount() { return currentErrorCount; },
  };
}
