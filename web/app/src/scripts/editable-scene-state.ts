import type {EditorDraft} from '../lib/editor-transfer';
import type {PlayerDiagnostic} from '../lib/errors';

export interface SceneSource {
  id: string;
  path: string;
  title: string;
  canonical: string;
  source: string;
  time?: number;
  draft?: EditorDraft;
}

export interface TimelineMarkerLike {
  kind: string;
  t: number;
  line?: number;
}

export interface TimedCell<T = unknown> {
  element?: T;
  time: number;
}

export interface PlayControlLabelInput {
  problem: boolean;
  playing: boolean;
  seconds: number;
  duration: number;
}

export type PlayControlLabelKey =
  | 'web-client-retry'
  | 'web-client-pause'
  | 'web-client-replay'
  | 'web-client-play';

export interface ControlAvailabilityInput {
  busy: boolean;
  reading: boolean;
  stageErrorVisible: boolean;
  hasPlayer: boolean;
  hasId: boolean;
  editorValue: string;
  compiled: string;
  canonical: string;
  original: string;
}

export interface ControlAvailability {
  controlsDisabled: boolean;
  stageRetryDisabled: boolean;
  sliderDisabled: boolean;
  replayEditHidden: boolean;
  resetDisabled: boolean;
  editorReadOnly: boolean;
  sceneBusy: boolean;
  presetsDisabled: boolean;
}

export interface DisabledProjectReasonInput {
  hasProjectDownload: boolean;
  projectDownloadDisabled: boolean;
  hasProjectExport: boolean;
  failedSource: string | undefined;
  source: string;
  reading: boolean;
  hasId: boolean;
  busy: boolean;
  hasDraftCheck: boolean;
  hasBuildTimer: boolean;
  buildPending: boolean;
  compiled: string;
  hasPlayer: boolean;
  canStaticCheck: boolean;
  checked: boolean;
  hasSnapshotProvider: boolean;
}

export type DisabledProjectReasonKey =
  | 'web-client-export-packing'
  | 'web-client-export-fix-errors'
  | 'web-client-export-checking'
  | 'web-client-export-unsupported'
  | 'web-client-export-unverified';

export interface ExportNoticeInput {
  canDownload: boolean;
  fileCount: number;
  hasProjectExport: boolean;
  projectMessage: string | undefined;
  savedCopy: string | null;
  editorValue: string;
}

export type ExportStatusKind = 'packing' | 'message' | 'downloaded' | 'none';

export interface ExportNoticeState {
  filesHidden: boolean;
  statusKind: ExportStatusKind;
  panelHidden: boolean;
}

export interface LineSelectionRange {
  start: number;
  end: number;
  prefixEnd: number;
}

export interface ExperimentTokenMatch {
  line: number;
  from: number;
  length: number;
}

export interface DiagnosticBadgeState {
  severity: 'error' | 'warning' | undefined;
  collapsedHidden: boolean;
  errorCount: number;
}

export interface FrameDiagnosticItem {
  scene?: string | null;
  diagnostic: PlayerDiagnostic;
}

export interface MergedDiagnosticEntry {
  diagnostic: PlayerDiagnostic;
  scene?: string | null;
  phase?: 'render';
}

export interface ReplaceScenePlan {
  filename: string;
  previousPreview: string | undefined;
  savedCopy: string | null;
  selectedTime: number | undefined;
  seconds: number;
  editorValue: string;
  timelineDuration: number;
  autoplay: boolean;
}

export interface FinishLoadSeekPlan {
  action: 'seek' | 'paint';
  target: number;
}

export function formatClockSeconds(seconds: number): string {
  return `${seconds.toFixed(2)}s`;
}

export function clampSeekTime(time: number, maxDuration: number): number {
  return Math.min(Math.max(0, time), maxDuration);
}

export function resolvePlayControlKey(input: PlayControlLabelInput): PlayControlLabelKey {
  if (input.problem) return 'web-client-retry';
  if (input.playing) return 'web-client-pause';
  if (input.seconds >= input.duration) return 'web-client-replay';
  return 'web-client-play';
}

export function computeControlAvailability(input: ControlAvailabilityInput): ControlAvailability {
  const locked = input.busy || input.reading;
  return {
    controlsDisabled: locked || input.stageErrorVisible,
    stageRetryDisabled: locked,
    sliderDisabled: locked || !input.hasPlayer,
    replayEditHidden: locked || !input.hasPlayer || input.editorValue !== input.compiled || input.compiled === input.canonical,
    resetDisabled: input.reading || !input.hasId || (input.editorValue === input.original && input.compiled === input.original),
    editorReadOnly: input.reading || !input.hasId,
    sceneBusy: locked,
    presetsDisabled: input.busy || !input.hasPlayer,
  };
}

export function hasUnsavedChanges(editorValue: string, original: string, savedCopy: string | null): boolean {
  return editorValue !== original && editorValue !== savedCopy;
}

export function buildTransferKey(sampleId: string, hasAutoplay: boolean): string {
  return hasAutoplay ? 'home' : `example.${sampleId}`;
}

export function buildTimedCells<T>(
  markers: readonly TimelineMarkerLike[],
  rowsByLine: ReadonlyMap<number, T>,
): TimedCell<T>[] {
  return markers
    .filter(marker => marker.kind === 'keyframe' || marker.kind === 'scene')
    .map(marker => ({time: marker.t, element: marker.line ? rowsByLine.get(marker.line) : undefined}));
}

export function findActiveCell<T>(
  timedCells: readonly TimedCell<T>[],
  seconds: number,
  isCompiledCurrent: boolean,
): T | undefined {
  if (!isCompiledCurrent) return undefined;
  for (let index = timedCells.length - 1; index >= 0; index -= 1) {
    if (timedCells[index].time <= seconds + 0.001) return timedCells[index].element;
  }
  return undefined;
}

export function resolveDisabledProjectReasonKey(
  input: DisabledProjectReasonInput,
): DisabledProjectReasonKey | undefined {
  if (!input.hasProjectDownload || !input.projectDownloadDisabled) return undefined;
  if (input.hasProjectExport) return 'web-client-export-packing';
  if (input.failedSource !== undefined && input.source === input.failedSource) {
    return 'web-client-export-fix-errors';
  }
  if (
    input.reading ||
    !input.hasId ||
    input.busy ||
    input.hasDraftCheck ||
    input.hasBuildTimer ||
    input.buildPending ||
    (input.source !== input.compiled && (input.hasPlayer || input.canStaticCheck))
  ) {
    return 'web-client-export-checking';
  }
  if (input.checked && !input.hasSnapshotProvider) return 'web-client-export-unsupported';
  return 'web-client-export-unverified';
}

export function resolveExportNoticeState(input: ExportNoticeInput): ExportNoticeState {
  const filesHidden = !input.canDownload || input.fileCount === 0;
  let statusKind: ExportStatusKind = 'none';
  if (input.hasProjectExport) {
    statusKind = 'packing';
  } else if (input.projectMessage !== undefined) {
    statusKind = 'message';
  } else if (input.canDownload && input.savedCopy === input.editorValue) {
    statusKind = 'downloaded';
  }
  const hasStatus = statusKind === 'packing'
    || statusKind === 'downloaded'
    || (statusKind === 'message' && Boolean(input.projectMessage));
  return {
    filesHidden,
    statusKind,
    panelHidden: !hasStatus && filesHidden,
  };
}

export function resolveProjectZipName(amxFilename: string): string {
  return amxFilename.replace(/\.amx$/, '.zip');
}

export function shouldPreserveExportItem(
  item: {source: string; path: string} | undefined,
  reading: boolean,
  source: string,
  path: string,
): boolean {
  return Boolean(item && !reading && item.source === source && item.path === path);
}

export function computeLineSelectionRange(
  source: string,
  line: number,
  from = 0,
  length?: number,
): LineSelectionRange {
  const lines = source.split('\n');
  const start = lines.slice(0, line - 1).reduce((offset, text) => offset + text.length + 1, 0);
  const end = start + (length === undefined ? lines[line - 1]?.length ?? 0 : from + length);
  return {
    start: start + from,
    end,
    prefixEnd: start + from,
  };
}

export function findExperimentTokenRange(
  source: string,
  token: string,
  value?: string,
): ExperimentTokenMatch | undefined {
  const lines = source.split('\n');
  const lineIndex = lines.findIndex(text => text.includes(token));
  if (lineIndex < 0) return undefined;
  const start = lines[lineIndex].indexOf(token);
  const offset = value ? token.lastIndexOf(value) : -1;
  return {
    line: lineIndex + 1,
    from: start + Math.max(offset, 0),
    length: offset >= 0 && value ? value.length : token.length,
  };
}

export function computeDiagnosticBadgeState(
  errorCount: number,
  warningCount: number,
  panelHidden: boolean,
): DiagnosticBadgeState {
  const severity = errorCount > 0 ? 'error' : warningCount > 0 ? 'warning' : undefined;
  return {
    severity,
    collapsedHidden: !panelHidden || errorCount === 0,
    errorCount,
  };
}

export function mergeEditorDiagnostics(
  buildProblems: readonly PlayerDiagnostic[],
  frameDiagnostics: readonly FrameDiagnosticItem[],
): MergedDiagnosticEntry[] {
  return [
    ...buildProblems.map(diagnostic => ({diagnostic})),
    ...frameDiagnostics.map(({scene, diagnostic}) => ({
      scene,
      diagnostic,
      phase: 'render' as const,
    })),
  ];
}

export function fallbackBuildErrorProblems(
  items: readonly PlayerDiagnostic[],
  fallbackMessage: string,
): MergedDiagnosticEntry[] {
  if (items.length) return items.map(diagnostic => ({diagnostic}));
  return [{diagnostic: {severity: 'error', phase: 'build', message: fallbackMessage}}];
}

export function computeReplaceScenePlan(scene: SceneSource, reducedMotion: boolean): ReplaceScenePlan {
  const selectedTime = scene.draft?.time ?? scene.time;
  const seconds = selectedTime ?? 0;
  return {
    filename: `${scene.id}.amx`,
    previousPreview: scene.draft?.compiled,
    savedCopy: scene.draft?.savedCopy ?? null,
    selectedTime,
    seconds,
    editorValue: scene.draft?.source ?? scene.source,
    timelineDuration: Math.max(1, seconds),
    autoplay: selectedTime === undefined && !reducedMotion,
  };
}

export function computeFinishLoadSeekPlan(
  appliedPrevious: boolean,
  seconds: number,
  duration: number,
  playerTime: number | undefined,
): FinishLoadSeekPlan {
  if (appliedPrevious) return {action: 'seek', target: seconds};
  const target = clampSeekTime(seconds, duration);
  if (Math.abs((playerTime ?? 0) - target) >= 1e-4) return {action: 'seek', target: seconds};
  return {action: 'paint', target};
}
