import type {CheckedSourceProject, loadPlayer} from './scene';
import {
  resolveDisabledProjectReasonKey,
  resolveExportNoticeState,
  resolveProjectZipName,
  shouldPreserveExportItem,
} from './editable-scene-state';
import {downloadFilename, externalDownloadFiles, withFilmLayout} from '../lib/portable-source';
import {projectFiles, ProjectDownloadError, relocatedProjectEntry} from '../lib/project-download';
import carriage from '../../../../examples/lib/films/carriage.amx?raw';
import sharedLayout from '../../../../examples/lib/layout.amx?raw';

import type {Translate} from '../lib/fluent';
type LoadedPlayer = Awaited<ReturnType<typeof loadPlayer>>;

export interface SceneExportElements {
  download: HTMLAnchorElement | null;
  exportPanel: HTMLElement | null;
  exportNote: HTMLElement | null;
  exportStatus: HTMLElement | null;
  exportFiles: HTMLDetailsElement | null;
  projectDownload: HTMLButtonElement | null;
  projectDownloadWrap: HTMLElement | null;
  filename: HTMLElement;
}

export interface SceneExportContext {
  workspace: boolean;
  t: Translate;
  getId: () => string;
  getSource: () => string;
  getPath: () => string;
  getCanonical: () => string;
  getCompiled: () => string;
  getFailedSource: () => string | undefined;
  getReading: () => boolean;
  getBusy: () => boolean;
  getHasDraftCheck: () => boolean;
  getHasBuildTimer: () => boolean;
  getBuildPending: () => boolean;
  getCanStaticCheck: () => boolean;
  getPlayer: () => LoadedPlayer | undefined;
  getCheckedDraft: () => CheckedSourceProject | undefined;
  getSavedCopy: () => string | null;
  setSavedCopy: (value: string | null) => void;
}

function packProject(files: Record<string, Uint8Array<ArrayBuffer>>, signal: AbortSignal, t: Translate) {
  signal.throwIfAborted();
  return new Promise<Blob>((resolve, reject) => {
    const worker = new Worker(new URL('../lib/project-zip.worker.ts', import.meta.url), {type: 'module'});
    const stop = () => {
      worker.terminate();
      signal.removeEventListener('abort', cancel);
    };
    const cancel = () => { stop(); reject(signal.reason); };
    const fail = (cause?: unknown) => {
      stop();
      const rawDetail = cause instanceof Error
        ? cause.message
        : (typeof ErrorEvent !== 'undefined' && cause instanceof ErrorEvent ? cause.message : '');
      const detail = rawDetail ? `: ${rawDetail}` : '';
      const localized = t('web-client-export-zip-failed', {detail});
      reject(new Error(localized && localized !== 'web-client-export-zip-failed' ? localized : `Could not create project ZIP${detail}`));
    };
    signal.addEventListener('abort', cancel, {once: true});
    worker.onerror = fail;
    worker.onmessageerror = fail;
    worker.onmessage = ({data}) => {
      if (data instanceof Blob) { stop(); resolve(data); }
      else fail();
    };
    // The files are export-owned copies. Transfer them rather than clone them.
    try { worker.postMessage(files, [...new Set(Object.values(files).map(bytes => bytes.buffer))]); }
    catch (error) { fail(error); }
  });
}

export function createSceneExportController(els: SceneExportElements, ctx: SceneExportContext) {
  let downloadUrl: string | undefined;
  let projectExport: {controller: AbortController; source: string; path: string} | undefined;
  let projectMessage: {source: string; path: string; message: string} | undefined;
  let disabledReason: string | undefined;

  els.projectDownloadWrap?.addEventListener('click', () => {
    if (!els.projectDownload?.disabled || !disabledReason) return;
    projectMessage = {path: ctx.getPath(), source: ctx.getSource(), message: disabledReason};
    updateExportNotice([]);
  });

  function syncProjectDownloadTip(reason?: string) {
    disabledReason = reason;
    if (els.exportNote) els.exportNote.textContent = reason ?? '';
    if (!els.projectDownloadWrap) return;
    if (reason) {
      els.projectDownloadWrap.title = reason;
      els.projectDownloadWrap.setAttribute('data-disabled', '');
    } else {
      els.projectDownloadWrap.removeAttribute('title');
      els.projectDownloadWrap.removeAttribute('data-disabled');
    }
  }

  function updateExportNotice(files: string[]) {
    if (!els.exportPanel || !els.exportNote || !els.exportFiles || !els.exportStatus || !els.download) return;
    const canDownload = els.download.hasAttribute('href');
    const notice = resolveExportNoticeState({
      canDownload,
      fileCount: files.length,
      hasProjectExport: Boolean(projectExport),
      projectMessage: projectMessage?.message,
      savedCopy: ctx.getSavedCopy(),
      editorValue: ctx.getSource(),
    });
    els.exportFiles.hidden = notice.filesHidden;
    if (els.exportFiles.hidden) els.exportFiles.open = false;
    els.exportFiles.querySelector('summary')!.textContent = files.length
      ? ctx.t('web-client-export-file-list', {count: files.length}) : '';
    const list = els.exportFiles.querySelector('ul')!;
    if (Array.from(list.children).map(item => item.textContent).join('\n') !== files.join('\n')) {
      list.replaceChildren(...files.map(path => {
        const item = document.createElement('li');
        item.textContent = path;
        return item;
      }));
    }
    els.exportStatus.textContent = notice.statusKind === 'packing'
      ? ctx.t('web-client-export-packing')
      : notice.statusKind === 'message'
        ? (projectMessage?.message ?? '')
        : notice.statusKind === 'downloaded'
          ? ctx.t('web-client-export-downloaded', {filename: els.download.download})
          : '';
    els.exportPanel.hidden = notice.panelHidden;
  }

  function updateDownload() {
    if (!els.download) return;
    if (downloadUrl) {
      const staleUrl = downloadUrl;
      window.setTimeout(() => URL.revokeObjectURL(staleUrl), 2_000);
    }
    downloadUrl = undefined;
    const source = ctx.getSource();
    const path = ctx.getPath();
    const reading = ctx.getReading();
    if (projectExport && !shouldPreserveExportItem(projectExport, reading, source, path)) {
      projectExport.controller.abort();
      projectExport = undefined;
    }
    if (projectMessage && !shouldPreserveExportItem(projectMessage, reading, source, path)) {
      projectMessage = undefined;
    }
    const id = ctx.getId();
    if (!id || reading) {
      els.download.removeAttribute('href');
      if (els.projectDownload) els.projectDownload.disabled = true;
      syncProjectDownloadTip(ctx.t('web-client-export-checking'));
      updateExportNotice([]);
      return;
    }
    // Keep older embedded tutorials' standalone layout behavior. In the
    // Playground the source action promises exactly the visible draft.
    const canonical = ctx.getCanonical();
    const portable = els.projectDownload ? source : withFilmLayout(source, sharedLayout, carriage);
    const edited = Boolean(els.projectDownload) && source !== canonical;
    if (els.projectDownload || portable !== canonical) {
      downloadUrl = URL.createObjectURL(new Blob([portable], {type: 'text/plain'}));
    }
    els.download.href = downloadUrl ?? path;
    els.download.download = downloadFilename(id, edited);
    if (ctx.workspace) els.filename.textContent = els.download.download;
    const player = ctx.getPlayer();
    const draft = player ? undefined : ctx.getCheckedDraft();
    const bundle = draft?.dependencies ?? player?.sourceDependencies;
    const busy = ctx.getBusy();
    const failedSource = ctx.getFailedSource();
    const compiled = ctx.getCompiled();
    const checked = Boolean(bundle && !busy && source !== failedSource && (draft || source === compiled));
    const files = checked && bundle ? externalDownloadFiles(
      source, bundle, new URL(path, document.baseURI).href, portable !== source,
    ) : [];
    const hasSnapshotProvider = Boolean(draft || player?.sourceProject);
    if (els.projectDownload) els.projectDownload.disabled = !checked || !hasSnapshotProvider || !!projectExport;
    const reasonKey = resolveDisabledProjectReasonKey({
      hasProjectDownload: Boolean(els.projectDownload),
      projectDownloadDisabled: Boolean(els.projectDownload?.disabled),
      hasProjectExport: Boolean(projectExport),
      failedSource,
      source,
      reading,
      hasId: Boolean(id),
      busy,
      hasDraftCheck: ctx.getHasDraftCheck(),
      hasBuildTimer: ctx.getHasBuildTimer(),
      buildPending: ctx.getBuildPending(),
      compiled,
      hasPlayer: Boolean(player),
      canStaticCheck: ctx.getCanStaticCheck(),
      checked,
      hasSnapshotProvider,
    });
    syncProjectDownloadTip(reasonKey ? ctx.t(reasonKey) : undefined);
    updateExportNotice(files);
  }

  async function downloadProject() {
    if (!els.projectDownload || els.projectDownload.disabled || !els.download) return;
    const owner = ctx.getPlayer();
    const draft = owner ? undefined : ctx.getCheckedDraft();
    const path = ctx.getPath();
    const source = ctx.getSource();
    const url = new URL(path, document.baseURI).href;
    const name = resolveProjectZipName(els.download.download);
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
      const archive = await packProject(files, controller.signal, ctx.t);
      if (projectExport !== job || owner !== ctx.getPlayer() || ctx.getSource() !== source) return;
      const objectUrl = URL.createObjectURL(archive);
      const link = document.createElement('a');
      link.href = objectUrl;
      link.download = name;
      document.body.append(link);
      link.click();
      link.remove();
      window.setTimeout(() => URL.revokeObjectURL(objectUrl), 30_000);
      ctx.setSavedCopy(source);
      projectMessage = {path, source, message: ctx.t('web-client-export-downloaded', {filename: name})};
    } catch (error) {
      if (controller.signal.aborted || owner !== ctx.getPlayer() || ctx.getSource() !== source) return;
      const message = error instanceof ProjectDownloadError
        ? error.reason === 'size' ? ctx.t('web-client-export-too-large')
          : ctx.t(error.reason === 'asset' ? 'web-client-export-unavailable' : 'web-client-export-nonportable', {file: error.file})
        : ctx.t('web-client-export-failed');
      projectMessage = {path, source, message};
    } finally {
      if (projectExport === job) {
        projectExport = undefined;
        updateDownload();
      }
    }
  }

  function abortExport() {
    projectExport?.controller.abort();
    projectExport = undefined;
  }

  function clearProjectMessage() {
    projectMessage = undefined;
  }

  return {updateDownload, downloadProject, abortExport, clearProjectMessage};
}
