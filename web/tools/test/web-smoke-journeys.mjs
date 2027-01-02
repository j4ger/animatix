import {until} from './web-smoke-browser.mjs';
import {assertPaint} from './web-smoke-pixels.mjs';
export const PAINT_TIMEOUT_MS = 45000;
const graphicsCopy = {
  en: 'This browser could not start WebGPU or WebGL2.',
  'zh-Hans': '此浏览器无法启动 WebGPU 或 WebGL2。',
};
const fallbackCopy = {
  en: 'Live playback unavailable.',
  'zh-Hans': '实时播放暂不可用。',
};
const players = `document.querySelectorAll('amx-player')`;
async function cueJourney(cdp, record) {
  const player = `${players}[0]`;
  const value = () => cdp.evaluate(`JSON.stringify(${player}.activeCue)`);
  const expect = async (cue, name) => {
    await until(name, async () => await value() === JSON.stringify(cue));
  };
  await expect({id:'middle',t:1.5}, 'initial paused frame installs cue');
  await cdp.evaluate(`(() => {
    window.cueChanges = [];
    document.addEventListener('amxcuechange', event => {
      if (event.target === ${player}) cueChanges.push(event.detail);
    });
    ${player}.seek(0);
  })()`);
  await expect({id:'start',t:0}, 'backward seek reports start');
  await cdp.evaluate(`${player}.play()`);
  await expect({id:'middle',t:1.5}, 'playback crosses middle cue');
  await cdp.evaluate(`${player}.pause()`);
  const previous = await cdp.evaluate('cueChanges');
  if (previous.length !== 2 || previous[0].time !== 0 ||
      previous[0].cue.id !== 'start' || previous[1].time < 1.5 ||
      previous[1].cue.id !== 'middle') throw Error('Incorrect cue event payloads');

  await cdp.evaluate(`(async () => {
    const source = await (await fetch(${player}.getAttribute('src'))).text();
    window.cueSource = source.replace('#1.5s\\n#cue:middle', '#1.6s\\n#cue:middle');
    await ${player}.applySource(cueSource);
  })()`);
  await expect({id:'middle',t:1.6}, 'retimed cue at the paused frame');
  await cdp.evaluate(`(async () => {
    try { await ${player}.applySource('invalid {'); }
    catch { return; }
    throw Error('Invalid source should not build');
  })()`);
  await expect({id:'middle',t:1.6}, 'failed rebuild retains active cue');
  await cdp.evaluate(`${player}.applySource(cueSource.replaceAll(/^#cue:.*$/gm, ''))`);
  await expect(null, 'removing named cues clears active cue');
  const changes = await cdp.evaluate('cueChanges');
  if (changes.length !== 4 || changes[2].cue?.t !== 1.6 || changes[3].cue !== null) {
    throw Error('Rebuild cue notifications diverged from activeCue');
  }
  record({kind:'cue-changes',changes});
}

export async function journey(cdp, contract, capture, record, checkErrors) {
  const diagnose = async label => {
    if(process.env.SMOKE_DIAGNOSTICS==='1') await cdp.evaluate(`window.__smokeDiagnostics?.sample(${JSON.stringify(label)})`);
  };
  await until('page complete', () => cdp.evaluate(`document.readyState==='complete'`));
  if (!await cdp.evaluate(`!!document.querySelector('body')`)) throw new Error('Missing document body');
  if (contract.action === 'static') {
    const cold = await cdp.evaluate(`({
      players: ${players}.length,
      requests: performance.getEntriesByType('resource').filter(entry =>
        ['.wasm', '.wasm.gz', '.mp4', '/runtime/amx-player.js'].some(suffix =>
          new URL(entry.name).pathname.endsWith(suffix))).length,
    })`);
    if (cold.players || cold.requests) throw new Error('Documentation loaded a player or its runtime');
  }
  for (const path of contract.links || []) {
    const found = await cdp.evaluate(`Array.from(document.querySelectorAll('a[href]')).some(a => {
      const destination = new URL(a.href);
      return destination.pathname + destination.hash === ${JSON.stringify(path)};
    })`);
    if (!found) throw new Error(`Missing navigation link ${path}`);
  }
  if (contract.action === 'static') {
    await checkErrors();
    return;
  }
  if (contract.action === 'api-reference') {
    const cold = await cdp.evaluate(`({
      players: ${players}.length,
      hasBrowser: !!document.querySelector('[data-api-browser]'),
    })`);
    if (cold.players || !cold.hasBrowser) throw new Error('API reference missing browser or loaded unexpected player');
    const result = await cdp.evaluate(`(() => {
      const propTab = document.querySelector('[data-api-tab="properties"]');
      const search = document.querySelector('[data-api-search]');
      const clear = document.querySelector('[data-api-clear]');
      if (!propTab || !search || !clear) throw new Error('Missing API reference controls');
      propTab.click();
      search.value = 'opacity';
      search.dispatchEvent(new Event('input', {bubbles: true}));
      const visible = document.querySelectorAll('[data-api-panel="properties"] [data-api-item="properties"]:not([hidden])').length;
      const syncedSearch = location.search;
      clear.click();
      const restored = document.querySelectorAll('[data-api-panel="properties"] [data-api-item="properties"]:not([hidden])').length;
      return {visible, syncedSearch, restored};
    })()`);
    if (result.visible < 1 || !result.syncedSearch.includes('tab=properties') || !result.syncedSearch.includes('q=opacity') || result.restored <= result.visible) {
      throw new Error('API reference interactive filter failed: ' + JSON.stringify(result));
    }
    await checkErrors();
    return;
  }
  record({kind:'action',action:contract.action,pageTimeMs:await cdp.evaluate('performance.now()')});
  if (contract.action === 'preview') {
    await until('hero plays live', () => cdp.evaluate(`
      document.querySelector('#watch-escapement amx-player')?.time > 0.1
    `));
    await cdp.evaluate(`(() => {
      if (document.querySelectorAll('amx-player').length !== ${contract.players}) {
        throw Error('Unexpected initial homepage player count: ' + document.querySelectorAll('amx-player').length);
      }
      const hero = document.querySelector('#watch-escapement');
      const toggle = hero.querySelector('[data-testid="source-toggle"]');
      toggle.click();
      hero.querySelector('[data-experiment-token]').click();
      const editor = hero.querySelector('[data-testid="source-textarea"]');
      if (hero.querySelector('[data-testid="source-panel"]').hidden || editor.value.slice(editor.selectionStart, editor.selectionEnd) !== '0.5') {
        throw Error('Hero experiment did not select the editable value');
      }
      toggle.click();
      if (!hero.querySelector('[data-testid="source-panel"]').hidden) {
        throw Error('Hero source toggle did not close the source panel');
      }
      if (document.querySelectorAll('[data-testid="featured-gallery"] [data-href*="/films/"], [data-testid="featured-gallery"] [data-href*="/journey/"]').length < 4) throw Error('Invalid featured gallery');
      if (performance.getEntriesByType('resource').some(r => r.name.endsWith('.mp4'))) throw Error('Homepage fetched a fallback recording');
    })()`);
  }
  if (contract.action === 'edit-without-graphics') {
    await offlinePlaygroundJourney(cdp, record);
    return;
  }
  if (contract.action === 'graphics-failure') {
    await graphicsFailureJourney(cdp, contract.locale, record);
    return;
  }
  if (contract.action === 'direct-embed') {
    await directEmbedJourney(cdp, contract, record, checkErrors);
    return;
  }
  const targetPlayers = contract.action === 'preview'
    ? "document.querySelectorAll('#watch-escapement amx-player')"
    : players;
  await until('expected players', async () => {
    await checkErrors();
    return cdp.evaluate(`${targetPlayers}.length===${contract.players}`);
  });
  for (let index = 0; index < contract.players; index++) {
    await cdp.evaluate(`${targetPlayers}[${index}].scrollIntoView({block:'center',behavior:'instant'})`);
    await until(`player ${index} ready`, async () => {
      await checkErrors();
      return cdp.evaluate(`__smoke.ready.has(${targetPlayers}[${index}])`);
    });

    if (contract.action === 'load') await playReadyScene(cdp);
    if (contract.name === 'cues') await cueJourney(cdp, record);
    if (contract.action === 'edit') {
      await diagnosticWarningJourney(cdp);
      await cdp.evaluate(`(() => {
        const code = document.querySelector('[data-testid="source-textarea"]');
        if (!code.value.includes('color: theme.color.accent')) throw Error('Unexpected first-move dot color');
        const source = code.value
          .replace('color: theme.color.accent', 'color: #f46ea0')
          .replace('tail: 1s', 'duration: 4')
          .replace('#>0.5s', '#>0.25s') + '\\n\\n#1.9s';
        if (source === code.value) throw Error('Unexpected first-move source');
        code.value = source;
        code.dispatchEvent(new Event('input', {bubbles: true}));
      })()`);
      await until('new timestamp split a cell', () => cdp.evaluate(`
        Array.from(document.querySelectorAll('.source-cell .keyframe-line')).some(line => line.textContent === '#1.9s')
      `));
      await until('live editor build and updated timeline', async () => {
        await checkErrors();
        return cdp.evaluate(`(() => {
          const player = ${players}[${index}];
          const marks = document.querySelector('[data-testid="timeline-marks"]');
          return player.duration === 4 && !marks.querySelector('[data-t="0.5"]') &&
            marks.querySelector('[data-t="0.25"]')?.style.left === '6.25%';
        })()`);
      });
    }
    await diagnose('before-pause');
    const info = await cdp.evaluate(`(()=>{const p=${players}[${index}];p.pause();return {src:p.getAttribute('src'),duration:p.duration,backend:p.backend,report:p.debugReport?.()};})()`);
    if (!(info.duration > 0)) throw new Error('Invalid public duration');
    if (contract.backend && info.backend !== contract.backend) throw Error(`Expected ${contract.backend}, got ${info.backend}`);
    const samples = contract.samples
      ? contract.samples
      : (contract.motion ? [0, 2.1] : [info.duration * 0.65]).map(time => ({
          time,
          paint: contract.motion ? {color:contract.action==='edit'?'#F46EA0':'#65D9E8',x:(time===0?360:920)/1280,y:0.5,tolerance:0.08} : (contract.paint || {}),
        }));
    for (const {time, paint} of samples) {
      await diagnose(`before-seek-${time}`);
      if (contract.action === 'story') {
        await cdp.evaluate(`(() => {
          const slider = document.querySelector('[data-testid="timeline-scrubber"]');
          slider.value = '${time}';
          slider.dispatchEvent(new Event('input', {bubbles: true}));
        })()`);
      } else {
        await cdp.evaluate(`${players}[${index}].seek(${time})`);
      }
      await diagnose(`after-seek-${time}`);
      let stats, last;
      await until(`paint at ${time}s`, async () => {
        await checkErrors();
        await diagnose(`paint-poll-${time}`);
        try {
          const png = await capture(index, `${index}-${time}`);
          stats = assertPaint(png, paint);
          return true;
        } catch (error) { last = error; return false; }
      }, PAINT_TIMEOUT_MS).catch(error => { throw new Error(`${error.message}: ${last?.message}`); });
      record({kind:'paint',index,time,pageTimeMs:await cdp.evaluate('performance.now()'),...info,stats});
    }
  }

  for (const module of contract.modules || []) {
    const count = await cdp.evaluate(`performance.getEntriesByType('resource').filter(entry=>new URL(entry.name).pathname.endsWith('/dev/smoke/imports/${module}')).length`);
    if (count !== 1) throw new Error(`Expected exactly one on-demand fetch for ${module}, got ${count}`);
  }
  if (contract.action === 'rain-preset') {
    await cdp.evaluate(`(() => {
      const select = document.querySelector('[data-scene-preset]');
      select.value = '35';
      select.dispatchEvent(new Event('change', {bubbles: true}));
    })()`);
    await until('readout preset is edited and the comparison replays', async () => {
      await checkErrors();
      return cdp.evaluate(`!document.querySelector('[data-scene-preset]').disabled &&
        document.querySelector('[data-testid="source-textarea"]').value.includes('let readout_ms = 35') &&
        document.querySelector('amx-player').time >= 10 &&
        document.querySelector('[data-testid="scene-play"]').hasAttribute('data-playing')`);
    });
    await cdp.evaluate(`document.querySelector('[data-testid="source-toggle"]').click()`);
    await until('portable download is available in the inline editor', () => cdp.evaluate(`
      !document.querySelector('[data-testid="source-panel"]').hidden && !document.querySelector('[data-project-download]').disabled
    `));
  }
  if (contract.preset) await presetJourney(cdp, capture, checkErrors, record);
  if (contract.editSource) await inlineEditorJourney(cdp, checkErrors, contract.editSource);
  if (contract.action === 'story') await storyEditorJourney(cdp, checkErrors);
  if (contract.action === 'edit') {
    await cdp.evaluate(`(() => {
      const code = document.querySelector('[data-testid="source-textarea"]');
      code.value = code.value.replace('\\n\\n#1.9s', '') + '\\nthis is deliberately invalid ???';
      window.__submitted = code.value;
      code.dispatchEvent(new Event('input', {bubbles: true}));
    })()`);
    await until('removed timestamp merged its cell', () => cdp.evaluate(`
      document.querySelector('[data-testid="source-editor"][data-highlighted]') &&
      Array.from(document.querySelectorAll('.source-cell .keyframe-line')).map(line => line.textContent).join(',') === '#0s,#>0.25s'
    `));
    await until('visible build diagnostic', () => cdp.evaluate(`
      /[1-9].*error/i.test(document.querySelector('[data-testid="diagnostic-counts"]')?.textContent ?? '') &&
      Boolean(document.querySelector('[data-testid="source-diagnostics"] .diagnostic'))
    `));
    if (!await cdp.evaluate(`document.querySelector('[data-testid="source-textarea"]').value===window.__submitted`)) throw new Error('Failed build changed source');
    const exportDraft = await cdp.evaluate(`(async () => {
      const download = document.querySelector('[data-source-download]');
      return {
        filename: download.download,
        draft: (await (await fetch(download.href)).text()).trimEnd(),
        current: window.__submitted.trimEnd(),
        hasExportNotice: Boolean(document.querySelector('[data-project-download-tip]')?.title.trim()),
        filesHidden: document.querySelector('[data-source-export-files]').hidden,
        projectDisabled: document.querySelector('[data-project-download]').disabled,
      };
    })()`);
    if (exportDraft.filename !== 'first-move-edited.amx' ||
        exportDraft.draft !== exportDraft.current ||
        !exportDraft.hasExportNotice || !exportDraft.filesHidden || !exportDraft.projectDisabled) {
      throw new Error('An invalid draft must offer its own source without claiming the preview dependency list');
    }
    // A failed edit must retain the last successful scene, not merely its DOM.
    await cdp.evaluate(`(() => {
      const slider = document.querySelector('[data-testid="timeline-scrubber"]');
      for (const time of [1, 2.1]) {
        slider.value = String(time);
        slider.dispatchEvent(new Event('input', {bubbles: true}));
      }
      if (document.querySelector('[data-testid="scene-clock"]').textContent !== '2.10s') {
        throw Error('The time label did not follow the last paused seek');
      }
    })()`);
    assertPaint(await capture(0,'retained'), {color:'#F46EA0',x:920/1280,y:0.5,tolerance:0.08});
    await playgroundSwitchJourney(cdp);
  }
  if (contract.action === 'preview') {
    await editorialSpreadsJourney(cdp, record, checkErrors);
  }
  const resources = await cdp.evaluate(`performance.getEntriesByType('resource').map(x=>({name:new URL(x.name).pathname,startMs:x.startTime,durationMs:x.duration,bytes:x.transferSize}))`);
  if (resources.some(x=>x.name.endsWith('.mp4'))) throw Error('Live playback fetched a recording');
  const fonts = resources.filter(x=>/\/fonts\/.*\.gz$/.test(x.name));
  if (contract.fonts !== undefined && Boolean(fonts.length) !== contract.fonts) throw new Error(`Font contract violated: expected ${contract.fonts}, requests ${fonts.length}`);
  const events = await cdp.evaluate(`__smoke.events`);
  record({kind:'resources',resources,events});
  await checkErrors();
}

async function diagnosticWarningJourney(cdp) {
  await cdp.evaluate(`(() => {
    const editor = document.querySelector('[data-testid="source-textarea"]');
    window.__beforeWarning = {source: editor.value, duration: document.querySelector('amx-player').duration};
    editor.value = ${JSON.stringify([
      'config { duration: 2, canvas_size: (320, 180) }',
      'art: Rect, size: (20, 20)',
      '#0s',
    ].join('\n'))};
    editor.dispatchEvent(new Event('input', {bubbles:true}));
  })()`);
  await until('successful build lists the never-revealed warning', () => cdp.evaluate(`
    document.querySelector('amx-player').duration === 2 &&
    document.querySelector('[data-testid="source-diagnostics"] button[data-severity="warning"]')?.textContent.includes('never revealed')
  `));
  await cdp.evaluate(`(() => {
    const panel = document.querySelector('[data-testid="source-diagnostics"]');
    panel.open = true;
    [...panel.querySelectorAll('button')].find(row => row.textContent.includes('never revealed')).click();
    const editor = document.querySelector('[data-testid="source-textarea"]');
    const line = editor.value.slice(0, editor.selectionStart).split('\\n').length;
    if (line !== 2 || !editor.closest('[data-testid="source-editor"]').querySelector('[data-line="2"][data-diagnostic="warning"]')) {
      throw Error('The warning must mark and select the unrevealed declaration');
    }
    editor.value = window.__beforeWarning.source;
    editor.dispatchEvent(new Event('input', {bubbles:true}));
  })()`);
  await until('recovery clears the stale warning and restores the preview', () => cdp.evaluate(`
    ![...document.querySelectorAll('[data-testid="source-diagnostics"] .diagnostic')].some(row => row.textContent.includes('never revealed')) &&
    document.querySelector('amx-player').duration === window.__beforeWarning.duration
  `));
}

async function offlinePlaygroundJourney(cdp, record) {
  const graphics = JSON.stringify(graphicsCopy.en);
  const stageErrorReady = `!document.querySelector('[data-stage-error]').hidden &&
    document.querySelector('[data-stage-error-detail]').textContent.trim().startsWith(${graphics}) &&
    !document.querySelector('[data-testid="scene-status"]').textContent.trim()`;
  await until('canonical source and ZIP checked without a renderer', () => cdp.evaluate(`
    ${stageErrorReady} &&
    !document.querySelector('amx-player') &&
    !document.querySelector('[data-project-download]').disabled
  `));
  await cdp.evaluate(`(() => {
    const editor = document.querySelector('[data-testid="source-textarea"]');
    window.__originalOfflineSource = editor.value;
    editor.value += '\\n  dot.at = "';
    editor.dispatchEvent(new Event('input', {bubbles: true}));
  })()`);
  await until('malformed draft is diagnosed without hiding the renderer status', () => cdp.evaluate(`
    ${stageErrorReady} &&
    /[1-9].*error/i.test(document.querySelector('[data-testid="diagnostic-counts"]').textContent) &&
    document.querySelector('[data-project-download]').disabled &&
    Boolean(document.querySelector('[data-source-download]').href)
  `));
  const downloadedDraft = await cdp.evaluate(`(async () => {
    const source = await (await fetch(document.querySelector('[data-source-download]').href)).text();
    return source === document.querySelector('[data-testid="source-textarea"]').value;
  })()`);
  if (!downloadedDraft) throw Error('The standalone download must retain even a malformed draft');
  await cdp.evaluate(`(() => {
    const editor = document.querySelector('[data-testid="source-textarea"]');
    editor.value = 'import "../lib/layout.amx"\\n' + __originalOfflineSource +
      '\\n  qa_poster: Image, source: "../posters/first-move.png", at: (260, 200), size: (100, 100)\\n';
    editor.dispatchEvent(new Event('input', {bubbles: true}));
  })()`);
  await until('corrected draft with imported module and image can export', () => cdp.evaluate(`
    !document.querySelector('[data-project-download]').disabled &&
    ${stageErrorReady}
  `));
  await cdp.evaluate(`(() => {
    const click = HTMLAnchorElement.prototype.click;
    HTMLAnchorElement.prototype.click = function() {
      if (!this.download.endsWith('.zip')) return click.call(this);
      HTMLAnchorElement.prototype.click = click;
      window.__offlineZip = fetch(this.href).then(r => r.arrayBuffer()).then(bytes =>
        new TextDecoder().decode(bytes));
    };
    document.querySelector('[data-project-download]').click();
  })()`);
  await until('GPU-independent ZIP is generated with source, import and image', () => cdp.evaluate(`(async () => {
    if (!window.__offlineZip) return false;
    const archive = await __offlineZip;
    if (!archive.startsWith('PK') ||
        !['animatix-project.json', 'scenes/first-move.amx', 'lib/layout.amx', 'posters/first-move.png']
          .every(name => archive.includes(name))) throw Error('Incomplete GPU-independent project ZIP');
    return true;
  })()`));
  record({kind:'offline-playground', diagnosedBrokenDraft:true, archivedRelativeResources:true});
}

async function playgroundSwitchJourney(cdp) {
  const choose = async (id, accept, expectedPrompts) => {
    const previous = await cdp.evaluate(`document.querySelector('[data-testid="playground-scene-select"]').value`);
    await cdp.evaluate(`(() => {
      const selector = document.querySelector('[data-testid="playground-scene-select"]');
      window.__confirmCalls = 0;
      window.__origConfirm = window.confirm;
      window.confirm = () => { window.__confirmCalls++; return false; };
      selector.value = ${JSON.stringify(id)};
      selector.dispatchEvent(new Event('change', {bubbles: true}));
    })()`);
    try {
      if (expectedPrompts) {
        await until('custom confirmation dialog opens', () => cdp.evaluate(`
          Boolean(document.querySelector('[data-confirm-dialog][open]')) &&
          document.querySelector('[data-testid="playground-scene-select"]').value === ${JSON.stringify(previous)}
        `));
        await cdp.evaluate(`
          document.querySelector(${accept ? "'[data-confirm-accept]'" : "'[data-confirm-cancel]'"}).click()
        `);
        await until('custom confirmation dialog closes', () => cdp.evaluate(`
          !document.querySelector('[data-confirm-dialog][open]')
        `));
      }
      const calls = await cdp.evaluate(`window.__confirmCalls`);
      if (calls !== 0) throw Error('Native window.confirm must not be called');
      if (!expectedPrompts && await cdp.evaluate(`Boolean(document.querySelector('[data-confirm-dialog][open]'))`)) {
        throw Error('Unexpected confirmation dialog when source is clean');
      }
    } finally {
      await cdp.evaluate(`(() => {
        if (window.__origConfirm) window.confirm = window.__origConfirm;
        delete window.__origConfirm;
        delete window.__confirmCalls;
      })()`);
    }
  };
  const loaded = id => until(`selected ${id} without an Open button`, () => cdp.evaluate(`(() => {
    const id = ${JSON.stringify(id)};
    const selector = document.querySelector('[data-testid="playground-scene-select"]');
    const player = document.querySelector('amx-player');
    return selector.value === id && !selector.disabled &&
      new URLSearchParams(location.search).get('scene') === id &&
      player?.getAttribute('src').endsWith('/' + id + '.amx') && __smoke.ready.has(player);
  })()`));

  await cdp.evaluate(`window.__previewBeforeSwitch = document.querySelector('amx-player')`);
  await choose('compose', false, 1);
  if (!await cdp.evaluate(`
    document.querySelector('[data-testid="playground-scene-select"]').value === 'first-move' &&
    document.querySelector('[data-testid="source-textarea"]').value === window.__submitted &&
    document.querySelector('amx-player') === window.__previewBeforeSwitch &&
    new URLSearchParams(location.search).get('scene') === 'first-move'
  `)) throw Error('Cancelling scene selection must retain the source, selection and preview');

  await choose('compose', true, 1);
  await loaded('compose');
  await choose('ripple-and-cascade', true, 0);
  await loaded('ripple-and-cascade');
  if (!await cdp.evaluate(`
    document.querySelector('[data-scene-filename]').textContent === 'ripple-and-cascade.amx' &&
    document.querySelector('[data-source-download]').download === 'ripple-and-cascade.amx'
  `)) throw Error('Playground filename and download must use the selected scene name');
  await choose('first-move', true, 0);
  await loaded('first-move');
}

async function playReadyScene(cdp) {
  await until('preloaded preview with enabled controls', () => cdp.evaluate(`
    document.querySelector('[data-testid="scene-placeholder"]').hidden &&
    !document.querySelector('[data-testid="scene-surface"]').hasAttribute('aria-busy') &&
    !document.querySelector('[data-testid="scene-play"]').disabled
  `));
  await cdp.evaluate(`(() => {
    const surface = document.querySelector('[data-testid="scene-surface"]');
    const action = document.querySelector('[data-testid="scene-play"]');
    const player = document.querySelector('amx-player');
    if (player.time !== 0) throw Error('The preloaded scene must wait at the first frame');
    if (!action.getClientRects().length || action.getBoundingClientRect().top < surface.getBoundingClientRect().bottom) {
      throw Error('Editable scene playback controls must sit under the picture');
    }
    action.focus();
    action.click();
    if (surface.hasAttribute('aria-busy') || player !== document.querySelector('amx-player')) {
      throw Error('Play must reuse the prepared preview');
    }
  })()`);
  await until('Play advances the prepared scene', () => cdp.evaluate(`document.querySelector('amx-player').time > 0`));
  await cdp.evaluate(`document.querySelector('[data-testid="scene-play"]').click()`);
}

async function graphicsFailureJourney(cdp, locale, record) {
  async function failedWithPoster() {
    await until('graphics failure with poster', () => cdp.evaluate(`
      !document.querySelector('[data-testid="scene-placeholder"]').hidden &&
      !document.querySelector('[data-stage-error]').hidden &&
      !document.querySelector('amx-player') &&
      document.querySelector('[data-scene-preset]').disabled
    `));
  }
  async function checkCopy() {
    const copy = await cdp.evaluate(`({
      lang: document.documentElement.lang,
      visible: !document.querySelector('[data-stage-error]').hidden,
      message: document.querySelector('[data-stage-error-detail]').textContent.trim(),
      status: document.querySelector('[data-testid="scene-status"]').textContent.trim(),
      mp4Fetched: performance.getEntriesByType('resource').some(entry => new URL(entry.name).pathname.endsWith('.mp4')),
    })`);
    const expected = graphicsCopy[locale];
    if (copy.lang !== locale || !copy.visible || copy.message !== expected || copy.status !== '' || copy.mp4Fetched) {
      throw Error('Unexpected ' + locale + ' graphics failure state ' + JSON.stringify(copy));
    }
  }
  await failedWithPoster();
  await checkCopy();
  await cdp.evaluate(`(() => {
    const retry = document.querySelector('[data-testid="scene-play"]');
    retry.focus();
    retry.click();
  })()`);
  await failedWithPoster();
  await checkCopy();
  record({kind:'graphics-failure', locale, liveRetry:true});
}

async function directEmbedJourney(cdp, {base = '', forceGraphicsFailure}, record, checkErrors) {
  const module = JSON.stringify(base + '/runtime/amx-player.js');
  const source = JSON.stringify(base + '/content/scenes/first-move.amx');
  await cdp.evaluate(`(async () => {
    await import(${module});
    const player = document.createElement('amx-player');
    player.lang = 'zh-Hans';
    player.setAttribute('controls', '');
    player.setAttribute('eager', '');
    player.setAttribute('src', ${source});
    player.addEventListener('amxerror', event => {
      window.__directPlayerError = event.detail;
    });
    document.querySelector('main').prepend(player);
  })()`);
  const player = "document.querySelector('amx-player')";
  if (forceGraphicsFailure) {
    await until('direct player error veil', () => cdp.evaluate(`
      window.__directPlayerError &&
      !!${player}.shadowRoot?.querySelector('.veil.error .retry-btn')
    `));
    const failure = await cdp.evaluate(`({
      kind: window.__directPlayerError.kind,
      message: ${player}.shadowRoot.querySelector('.veil.error > div').textContent,
      retry: ${player}.shadowRoot.querySelector('.retry-btn').textContent,
    })`);
    if (failure.kind !== 'capability') throw Error('Direct embed did not report a capability failure');
    if (failure.message !== graphicsCopy['zh-Hans'] || failure.retry !== '重试') {
      throw Error('Unexpected direct embed failure copy ' + JSON.stringify(failure));
    }
  } else {
    await until('direct player ready', async () => {
      await checkErrors();
      return cdp.evaluate(`__smoke.ready.has(${player})`);
    });
    const controls = await cdp.evaluate(`({
      region: ${player}.shadowRoot.querySelector('.amx-transport').getAttribute('aria-label'),
      timeline: ${player}.shadowRoot.querySelector('.amx-timeline').getAttribute('aria-label'),
      play: ${player}.shadowRoot.querySelector('.play-toggle').getAttribute('aria-label'),
    })`);
    if (controls.region !== '播放控制' || controls.timeline !== '时间轴' || controls.play !== '重播') {
      throw Error('Unexpected Chinese resting controls in direct embed ' + JSON.stringify(controls));
    }
    await cdp.evaluate(`${player}.pause(); ${player}.seek(0);`);
    await until('Chinese start control', () => cdp.evaluate(`
      ${player}.shadowRoot.querySelector('.play-toggle')?.getAttribute('aria-label') === '播放'
    `));
  }
  record({kind:'direct-embed', locale:'zh-Hans', graphicsFailure:Boolean(forceGraphicsFailure)});
}

async function presetJourney(cdp, capture, checkErrors, record) {
  await cdp.evaluate(`(()=>{const input=document.querySelector('[data-scene-preset]');if(input.disabled)throw Error('Preset control did not enable after load');input.value='1';input.dispatchEvent(new Event('change',{bubbles:true}));})()`);
  await until('preset applied', async()=>{
    await checkErrors();
    return cdp.evaluate(`(() => {
      const input = document.querySelector('[data-scene-preset]');
      const status = input.closest('.scene-presets').querySelector('[role=status]').textContent;
      if (status) throw Error(status);
      return !input.disabled && input.value === '1';
    })()`);
  });
  const result=await cdp.evaluate(`(async()=>{
    const player=document.querySelector('amx-player');
    const draft=document.querySelector('[data-testid="source-textarea"]').value;
    const download=document.querySelector('[data-source-download]').href;
    if(!download.startsWith('blob:'))throw Error('Preset download is not the configured source');
    const source=await (await fetch(download)).text();
    player.pause();player.seek(6);
    return {draft,source};
  })()`);
  if (!containsPortableLayout(result.source, result.draft) || !/^let start_pattern = 1$/m.test(result.source)) {
    throw Error('Preset download did not preserve the draft body and include its layout');
  }
  await until('full grid painted with the cascade preset', async () => {
    await checkErrors();
    try {
      return assertPaint(await capture(0, 'preset-1')).coverage > 0.07;
    } catch {
      return false;
    }
  }, PAINT_TIMEOUT_MS);
  record({kind:'preset',value:1,downloadMatches:true});
}

async function inlineEditorJourney(cdp, checkErrors, {duration, stamp}) {
  const editedStamp = stamp + 0.25;
  await cdp.evaluate(`(() => {
    const address = location.href;
    document.querySelector('[data-testid="source-toggle"]').click();
    const source = document.querySelector('[data-testid="source-textarea"]');
    if (!source.getClientRects().length || location.href !== address) throw Error('Source must open in place');
    source.value = source.value.replace('duration: ${duration}', 'duration: ${duration + 2}').replace('#${stamp}s', '#${editedStamp}s');
    source.dispatchEvent(new Event('input', {bubbles:true}));
  })()`);
  await until('inline edit rebuilt the timeline', async () => {
    await checkErrors();
    return cdp.evaluate(`document.querySelector('amx-player').duration === ${duration + 2} &&
      !!document.querySelector('[data-testid="timeline-marks"] [data-t="${editedStamp}"]')`);
  });
  await cdp.evaluate(`document.querySelector('[data-testid="source-reset"]').click()`);
  await until('inline editor reset', () => cdp.evaluate(`document.querySelector('amx-player').duration === ${duration} &&
    !document.querySelector('[data-testid="timeline-marks"] [data-t="${editedStamp}"]')`));
}

async function storyEditorJourney(cdp, checkErrors) {
  await until('story exposes the three AMX cue names', () => cdp.evaluate(`
    JSON.stringify(document.querySelector('amx-player').timelineMarkers
      .filter(marker => marker.kind === 'cue').map(({id, t}) => [id, t])) ===
      JSON.stringify([['train', 0], ['speaker', 8], ['ear', 16]])
  `));
  await scrollStory(cdp, 0.5, 4);
  await scrollStory(cdp, 1, 8);
  await scrollStory(cdp, 0, 0);

  try {
    await cdp.send('Emulation.setDeviceMetricsOverride', {width: 620, height: 850, deviceScaleFactor: 1, mobile: false});
    await until('story switched to its narrow layout', () => cdp.evaluate(`matchMedia('(max-width: 740px)').matches`));
    await scrollStory(cdp, 1, 8);
    await scrollStory(cdp, 0.5, 4);
    await cdp.send('Emulation.setEmulatedMedia', {features: [{name: 'prefers-reduced-motion', value: 'reduce'}]});
    await scrollStory(cdp, 0.8, 8);
    await scrollStory(cdp, 0.2, 0);
  } finally {
    await cdp.send('Emulation.setEmulatedMedia', {features: []});
    await cdp.send('Emulation.setDeviceMetricsOverride', {width: 1440, height: 1000, deviceScaleFactor: 1, mobile: false});
  }

  await cdp.evaluate(`(() => {
    document.querySelector('[data-testid="source-toggle"]').click();
    const editor = document.querySelector('[data-testid="source-textarea"]');
    editor.value = editor.value.replace('#8s\\n#cue:speaker', '#9s\\n#cue:speaker');
    editor.dispatchEvent(new Event('input', {bubbles: true}));
  })()`);
  await until('editing AMX moves the speaker cue to 9 seconds', () => cdp.evaluate(`
    document.querySelector('amx-player').timelineMarkers.some(m => m.id === 'speaker' && m.t === 9)
  `));
  const retained = await cdp.evaluate(`(async () => {
    const player = document.querySelector('amx-player');
    const installed = JSON.stringify(player.timelineMarkers);
    try { await player.applySource('config {'); } catch {
      return JSON.stringify(player.timelineMarkers) === installed;
    }
    return false;
  })()`);
  if (!retained) throw Error('A failed build changed the installed cue snapshot');
  await cdp.evaluate(`document.querySelector('[data-testid="source-toggle"]').click()`);
  await scrollStory(cdp, 1, 9);

  await cdp.evaluate(`(() => {
    document.querySelector('[data-testid="source-toggle"]').click();
    const editor = document.querySelector('[data-testid="source-textarea"]');
    editor.value = editor.value.replace('#cue:speaker', '#cue:renamed');
    editor.dispatchEvent(new Event('input', {bubbles: true}));
  })()`);
  await until('a missing cue is reported without disabling playback', () => cdp.evaluate(`
    document.querySelector('[data-cue-status]').textContent.includes('speaker') &&
      !document.querySelector('[data-testid="scene-play"]').disabled
  `));
  await cdp.evaluate(`document.querySelector('[data-testid="source-reset"]').click()`);
  await until('reset restores the original cue binding', () => cdp.evaluate(`
    !document.querySelector('[data-cue-status]').textContent &&
      document.querySelector('amx-player').timelineMarkers.some(m => m.id === 'speaker' && m.t === 8)
  `));

  await cdp.evaluate(`document.querySelector('[data-edit-film="half"]').click()`);
  await until('half strength edits and replays the scene inline', async () => {
    await checkErrors();
    return cdp.evaluate(`(() => {
      const editor = document.querySelector('[data-testid="source-textarea"]');
      const download = document.querySelector('[data-source-download]');
      return editor.getClientRects().length && editor.value.includes('let speaker_level = 0.5') &&
        !(document.querySelector('[data-testid="scene-play"]').disabled) && download.href.startsWith('blob:') &&
        location.pathname.endsWith('/journey/');
    })()`);
  });
  const result = await cdp.evaluate(`(async () => ({
    draft: document.querySelector('[data-testid="source-textarea"]').value,
    source: await (await fetch(document.querySelector('[data-source-download]').href)).text(),
  }))()`);
  if (!containsPortableLayout(result.source, result.draft)) {
    throw Error('Journey download did not preserve the edited scene and include its layout');
  }
}

async function scrollStory(cdp, progress, seconds) {
  await cdp.evaluate(`(async () => {
    await new Promise(resolve => requestAnimationFrame(resolve));
    const speaker = document.querySelector('#speaker').getBoundingClientRect();
    const film = document.querySelector('.film');
    const narrow = matchMedia('(max-width: 740px)').matches;
    const offset = narrow ? -film.offsetHeight - 20 : (speaker.height - innerHeight) / 2;
    const stop = Math.max(0, Math.min(document.documentElement.scrollHeight - innerHeight,
      speaker.top + scrollY + offset));
    window.scrollTo({top: stop * ${progress}, behavior: 'instant'});
  })()`);
  await until('reading scroll seeks to ' + seconds + ' seconds', () => cdp.evaluate(`
    Math.abs(document.querySelector('amx-player').time - ${seconds}) < 0.04
  `));
}

function containsPortableLayout(source, draft) {
  const relativeImport = /^import "\.\.\/(?:templates|lib)\/(?:layout|films\/carriage)\.amx"\n/m;
  if (!relativeImport.test(draft)) {
    return source.trim() === draft.trim() && !/^import "\.\.\//m.test(source);
  }
  const sceneBody = draft.split(relativeImport)[1];
  return !!sceneBody && source.endsWith(sceneBody) && (source.includes('pub component SceneCaption') || source.includes('pub component WindowSeat')) && !/^import /m.test(source);
}

async function editorialSpreadsJourney(cdp, record, checkErrors) {
  await cdp.evaluate(`(() => {
    const el = document.querySelector('#examples');
    if (!el) throw Error('Missing #examples section');
    el.scrollIntoView({block: 'center', behavior: 'instant'});
  })()`);
  await until('editorial spreads live player ready', async () => {
    await checkErrors();
    return cdp.evaluate(`(() => {
      const mount = document.querySelector('#examples [data-stage-mount]');
      const player = mount?.querySelector('amx-player');
      return Boolean(mount?.classList.contains('is-ready') && player && player.duration > 0);
    })()`);
  });
  const started = Date.now();
  await cdp.evaluate(`(() => {
    const mount = document.querySelector('#examples [data-stage-mount]');
    window.__spreadPlayer = mount.querySelector('amx-player');
    const row = document.querySelector('#examples [data-index-row="1"]');
    row.dispatchEvent(new MouseEvent('mouseenter', {bubbles: true}));
    const poster = document.querySelector('#examples [data-stage-poster]');
    if (!poster?.getAttribute('src')?.includes('double-pendulum-chaos')) {
      throw Error('Hover did not swap poster immediately');
    }
  })()`);
  await until('editorial spreads hover switch reuses player', async () => {
    await checkErrors();
    return cdp.evaluate(`(() => {
      const mount = document.querySelector('#examples [data-stage-mount]');
      const players = mount.querySelectorAll('amx-player');
      return mount.classList.contains('is-ready') &&
        players.length === 1 &&
        players[0] === window.__spreadPlayer &&
        Math.abs(players[0].duration - 20) < 0.5;
    })()`);
  });
  const switchMs = Date.now() - started;
  const scrub = await cdp.evaluate(`(() => {
    const media = document.querySelector('#examples [data-stage-link]');
    const rect = media.getBoundingClientRect();
    media.dispatchEvent(new MouseEvent('mousemove', {
      bubbles: true,
      clientX: rect.left + rect.width * 0.5,
      clientY: rect.top + rect.height * 0.5,
    }));
    const player = window.__spreadPlayer;
    const fill = document.querySelector('#examples [data-scrub-fill]')?.style.transform || '';
    const time = player.time;
    media.dispatchEvent(new MouseEvent('mouseleave', {bubbles: true}));
    return {time, fill};
  })()`);
  const fillScale = /^scaleX\((0(?:\.\d+)?|1(?:\.0+)?)\)$/.exec(scrub.fill);
  if (!(scrub.time >= 9 && scrub.time <= 11) || !fillScale || Number(fillScale[1]) <= 0) {
    throw Error('EditorialSpreads mouse scrub did not seek live player: ' + JSON.stringify(scrub));
  }
  record({kind: 'editorial-spreads-live', reusedPlayer: true, switchMs, scrubbedTime: scrub.time});
}
