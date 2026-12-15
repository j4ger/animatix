import assert from 'node:assert/strict';
import test from 'node:test';
import {
  buildTimedCells,
  buildTransferKey,
  clampSeekTime,
  computeControlAvailability,
  computeDiagnosticBadgeState,
  computeFinishLoadSeekPlan,
  computeLineSelectionRange,
  computeReplaceScenePlan,
  fallbackBuildErrorProblems,
  findActiveCell,
  findExperimentTokenRange,
  formatClockSeconds,
  hasUnsavedChanges,
  mergeEditorDiagnostics,
  resolveDisabledProjectReasonKey,
  resolveExportNoticeState,
  resolvePlayControlKey,
  resolveProjectZipName,
  shouldPreserveExportItem,
} from '../src/scripts/editable-scene-state.ts';

test('formatClockSeconds and clampSeekTime clamp and format timeline values', () => {
  assert.equal(formatClockSeconds(0), '0.00s');
  assert.equal(formatClockSeconds(1.5), '1.50s');
  assert.equal(formatClockSeconds(12.345), '12.35s');

  assert.equal(clampSeekTime(-2, 5), 0);
  assert.equal(clampSeekTime(2.5, 5), 2.5);
  assert.equal(clampSeekTime(9, 5), 5);
});

test('resolvePlayControlKey prioritizes retry, pause, replay, and play states', () => {
  assert.equal(resolvePlayControlKey({problem: true, playing: true, seconds: 0, duration: 4}), 'web-client-retry');
  assert.equal(resolvePlayControlKey({problem: false, playing: true, seconds: 1, duration: 4}), 'web-client-pause');
  assert.equal(resolvePlayControlKey({problem: false, playing: false, seconds: 4, duration: 4}), 'web-client-replay');
  assert.equal(resolvePlayControlKey({problem: false, playing: false, seconds: 5, duration: 4}), 'web-client-replay');
  assert.equal(resolvePlayControlKey({problem: false, playing: false, seconds: 1.2, duration: 4}), 'web-client-play');
});

test('computeControlAvailability derives disabled and visibility flags cleanly', () => {
  const ready = computeControlAvailability({
    busy: false,
    reading: false,
    stageErrorVisible: false,
    hasPlayer: true,
    hasId: true,
    editorValue: 'edited',
    compiled: 'edited',
    canonical: 'canon',
    original: 'orig',
  });
  assert.deepEqual(ready, {
    controlsDisabled: false,
    stageRetryDisabled: false,
    sliderDisabled: false,
    replayEditHidden: false,
    resetDisabled: false,
    editorReadOnly: false,
    sceneBusy: false,
    presetsDisabled: false,
  });

  const unchanged = computeControlAvailability({
    busy: false,
    reading: false,
    stageErrorVisible: true,
    hasPlayer: false,
    hasId: true,
    editorValue: 'orig',
    compiled: 'orig',
    canonical: 'orig',
    original: 'orig',
  });
  assert.equal(unchanged.controlsDisabled, true);
  assert.equal(unchanged.stageRetryDisabled, false);
  assert.equal(unchanged.sliderDisabled, true);
  assert.equal(unchanged.replayEditHidden, true);
  assert.equal(unchanged.resetDisabled, true);
  assert.equal(unchanged.editorReadOnly, false);
  assert.equal(unchanged.presetsDisabled, true);

  const loading = computeControlAvailability({
    busy: false,
    reading: true,
    stageErrorVisible: false,
    hasPlayer: true,
    hasId: false,
    editorValue: 'x',
    compiled: 'y',
    canonical: 'y',
    original: 'y',
  });
  assert.equal(loading.controlsDisabled, true);
  assert.equal(loading.stageRetryDisabled, true);
  assert.equal(loading.editorReadOnly, true);
  assert.equal(loading.sceneBusy, true);
});

test('hasUnsavedChanges and buildTransferKey track unsaved edits and storage keys', () => {
  assert.equal(hasUnsavedChanges('a', 'a', null), false);
  assert.equal(hasUnsavedChanges('b', 'a', null), true);
  assert.equal(hasUnsavedChanges('b', 'a', 'b'), false);
  assert.equal(hasUnsavedChanges('c', 'a', 'b'), true);

  assert.equal(buildTransferKey('intro', true), 'home');
  assert.equal(buildTransferKey('intro', false), 'example.intro');
});

test('buildTimedCells and findActiveCell resolve current keyframe cell with tolerance', () => {
  const rows = new Map([
    [1, 'row-1'],
    [5, 'row-5'],
    [9, 'row-9'],
  ]);
  const cells = buildTimedCells(
    [
      {kind: 'keyframe', t: 0, line: 1},
      {kind: 'cue', t: 1, line: 5},
      {kind: 'scene', t: 2.5, line: 5},
      {kind: 'keyframe', t: 4, line: 9},
    ],
    rows,
  );
  assert.deepEqual(cells, [
    {time: 0, element: 'row-1'},
    {time: 2.5, element: 'row-5'},
    {time: 4, element: 'row-9'},
  ]);
  assert.equal(findActiveCell(cells, 0, true), 'row-1');
  assert.equal(findActiveCell(cells, 2.4995, true), 'row-5');
  assert.equal(findActiveCell(cells, 5, true), 'row-9');
  assert.equal(findActiveCell(cells, 5, false), undefined);
});

test('resolveDisabledProjectReasonKey covers packing, errors, checking, unsupported, and unverified', () => {
  const base = {
    hasProjectDownload: true,
    projectDownloadDisabled: true,
    hasProjectExport: false,
    failedSource: undefined,
    source: 'let x = 1',
    reading: false,
    hasId: true,
    busy: false,
    hasDraftCheck: false,
    hasBuildTimer: false,
    buildPending: false,
    compiled: 'let x = 1',
    hasPlayer: true,
    canStaticCheck: false,
    checked: false,
    hasSnapshotProvider: true,
  };

  assert.equal(resolveDisabledProjectReasonKey({...base, projectDownloadDisabled: false}), undefined);
  assert.equal(resolveDisabledProjectReasonKey({...base, hasProjectExport: true}), 'web-client-export-packing');
  assert.equal(resolveDisabledProjectReasonKey({...base, failedSource: 'let x = 1'}), 'web-client-export-fix-errors');
  assert.equal(resolveDisabledProjectReasonKey({...base, busy: true}), 'web-client-export-checking');
  assert.equal(resolveDisabledProjectReasonKey({...base, compiled: 'let x = 0'}), 'web-client-export-checking');
  assert.equal(
    resolveDisabledProjectReasonKey({...base, checked: true, hasSnapshotProvider: false}),
    'web-client-export-unsupported',
  );
  assert.equal(resolveDisabledProjectReasonKey(base), 'web-client-export-unverified');
});

test('resolveExportNoticeState, resolveProjectZipName, and shouldPreserveExportItem', () => {
  assert.equal(resolveProjectZipName('demo.amx'), 'demo.zip');
  assert.equal(resolveProjectZipName('demo-edited.amx'), 'demo-edited.zip');
  assert.equal(resolveProjectZipName('demo.txt'), 'demo.txt');

  assert.equal(shouldPreserveExportItem({source: 'a', path: '/p'}, false, 'a', '/p'), true);
  assert.equal(shouldPreserveExportItem({source: 'a', path: '/p'}, true, 'a', '/p'), false);
  assert.equal(shouldPreserveExportItem({source: 'a', path: '/p'}, false, 'b', '/p'), false);

  assert.deepEqual(
    resolveExportNoticeState({
      canDownload: true,
      fileCount: 2,
      hasProjectExport: false,
      projectMessage: undefined,
      savedCopy: null,
      editorValue: 'a',
    }),
    {filesHidden: false, statusKind: 'none', panelHidden: false},
  );
  assert.deepEqual(
    resolveExportNoticeState({
      canDownload: true,
      fileCount: 0,
      hasProjectExport: true,
      projectMessage: undefined,
      savedCopy: null,
      editorValue: 'a',
    }),
    {filesHidden: true, statusKind: 'packing', panelHidden: false},
  );
  assert.deepEqual(
    resolveExportNoticeState({
      canDownload: true,
      fileCount: 0,
      hasProjectExport: false,
      projectMessage: undefined,
      savedCopy: 'a',
      editorValue: 'a',
    }),
    {filesHidden: true, statusKind: 'downloaded', panelHidden: false},
  );
  assert.deepEqual(
    resolveExportNoticeState({
      canDownload: false,
      fileCount: 3,
      hasProjectExport: false,
      projectMessage: undefined,
      savedCopy: 'a',
      editorValue: 'a',
    }),
    {filesHidden: true, statusKind: 'none', panelHidden: true},
  );
});

test('computeLineSelectionRange and findExperimentTokenRange compute exact offsets', () => {
  const source = [
    'config { canvas: (960, 600) }',
    'let speed = 1.5',
    '#0s',
    '  dot: Circle(12)',
  ].join('\n');

  const fullLine2 = computeLineSelectionRange(source, 2);
  assert.equal(source.slice(fullLine2.start, fullLine2.end), 'let speed = 1.5');

  const partialLine2 = computeLineSelectionRange(source, 2, 12, 3);
  assert.equal(source.slice(partialLine2.start, partialLine2.end), '1.5');
  assert.equal(partialLine2.prefixEnd, partialLine2.start);

  const matchWithValue = findExperimentTokenRange(source, 'let speed = 1.5', '1.5');
  assert.deepEqual(matchWithValue, {line: 2, from: 12, length: 3});

  const matchWholeToken = findExperimentTokenRange(source, 'Circle(12)');
  assert.deepEqual(matchWholeToken, {line: 4, from: 7, length: 10});

  assert.equal(findExperimentTokenRange(source, 'missing_token'), undefined);
});

test('computeDiagnosticBadgeState, mergeEditorDiagnostics, and fallbackBuildErrorProblems', () => {
  assert.deepEqual(computeDiagnosticBadgeState(2, 1, true), {
    severity: 'error',
    collapsedHidden: false,
    errorCount: 2,
  });
  assert.deepEqual(computeDiagnosticBadgeState(2, 0, false), {
    severity: 'error',
    collapsedHidden: true,
    errorCount: 2,
  });
  assert.deepEqual(computeDiagnosticBadgeState(0, 3, true), {
    severity: 'warning',
    collapsedHidden: true,
    errorCount: 0,
  });
  assert.deepEqual(computeDiagnosticBadgeState(0, 0, true), {
    severity: undefined,
    collapsedHidden: true,
    errorCount: 0,
  });

  const buildDiag = {severity: 'warning', phase: 'build', message: 'unused'};
  const frameDiag = {severity: 'error', phase: 'render', message: 'overflow'};
  assert.deepEqual(
    mergeEditorDiagnostics([buildDiag], [{scene: 'intro', diagnostic: frameDiag}]),
    [
      {diagnostic: buildDiag},
      {scene: 'intro', diagnostic: frameDiag, phase: 'render'},
    ],
  );

  assert.deepEqual(fallbackBuildErrorProblems([], 'Failed to compile'), [
    {diagnostic: {severity: 'error', phase: 'build', message: 'Failed to compile'}},
  ]);
  assert.deepEqual(fallbackBuildErrorProblems([buildDiag], 'ignored'), [{diagnostic: buildDiag}]);
});

test('computeReplaceScenePlan and computeFinishLoadSeekPlan handle drafts and seek thresholds', () => {
  const freshPlan = computeReplaceScenePlan(
    {
      id: 'hello',
      path: '/content/scenes/hello.amx',
      title: 'Hello',
      canonical: 'canon',
      source: 'orig',
    },
    false,
  );
  assert.deepEqual(freshPlan, {
    filename: 'hello.amx',
    previousPreview: undefined,
    savedCopy: null,
    selectedTime: undefined,
    seconds: 0,
    editorValue: 'orig',
    timelineDuration: 1,
    autoplay: true,
  });

  const draftPlan = computeReplaceScenePlan(
    {
      id: 'hello',
      path: '/content/scenes/hello.amx',
      title: 'Hello',
      canonical: 'canon',
      source: 'orig',
      time: 1.5,
      draft: {
        scene: 'hello',
        source: 'draft-src',
        compiled: 'draft-compiled',
        time: 2.25,
        selection: [0, 0],
        scroll: 10,
        savedCopy: 'draft-src',
      },
    },
    false,
  );
  assert.equal(draftPlan.seconds, 2.25);
  assert.equal(draftPlan.timelineDuration, 2.25);
  assert.equal(draftPlan.editorValue, 'draft-src');
  assert.equal(draftPlan.previousPreview, 'draft-compiled');
  assert.equal(draftPlan.savedCopy, 'draft-src');
  assert.equal(draftPlan.autoplay, false);

  assert.deepEqual(computeFinishLoadSeekPlan(true, 1.5, 4, 1.5), {action: 'seek', target: 1.5});
  assert.deepEqual(computeFinishLoadSeekPlan(false, 1.5, 4, 1.5), {action: 'paint', target: 1.5});
  assert.deepEqual(computeFinishLoadSeekPlan(false, 1.5, 4, 0), {action: 'seek', target: 1.5});
  assert.deepEqual(computeFinishLoadSeekPlan(false, 8, 4, 4), {action: 'paint', target: 4});
});
