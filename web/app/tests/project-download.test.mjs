import test from 'node:test';
import assert from 'node:assert/strict';
import {unzipSync, zipSync} from 'fflate';
import {projectFiles, relocatedProjectEntry} from '../src/lib/project-download.ts';

const url = 'https://example.test/content/scenes/scene.amx';
const local = file => relocatedProjectEntry(new URL(file, url).href);
const signal = AbortSignal.timeout(3000);
const decode = bytes => new TextDecoder().decode(bytes);
const data = bytes => ({byteLength: bytes.byteLength, copyBytes: () => bytes.slice()});

test('archive keeps entry, transitive modules, README.md and both same-named assets in their directories', async () => {
  const source = 'import "../parts/a.amx"\n#0s';
  const a = '../parts/first/icon.svg', b = '../parts/second/icon.svg';
  const bytesA = new Uint8Array([239, 187, 191, 65]), bytesB = new Uint8Array([66]);
  const files = await projectFiles(source, url, {
    modules: [['../parts/a.amx', 'import "second/b.amx"'], ['../parts/second/b.amx', 'pub let color = 1']],
    assets: [
      {kind: 'svg', url: new URL(a, url).href, data: data(bytesA)},
      {kind: 'svg', url: new URL(b, url).href, data: data(bytesB)},
      {kind: 'svg', url: 'data:image/svg+xml,%3Csvg%3E'},
    ],
    relocatedAssets: [
      {kind: 'svg', url: local(a)}, {kind: 'svg', url: local(b)},
      {kind: 'svg', url: 'data:image/svg+xml,%3Csvg%3E'},
    ],
  }, signal);
  const unpacked = unzipSync(zipSync(files, {level: 0}));
  const {entry} = JSON.parse(decode(unpacked['animatix-project.json']));
  assert.equal(entry, 'content/scenes/scene.amx');
  assert.equal(decode(unpacked[entry]), source);
  assert.equal(decode(unpacked['content/parts/a.amx']), 'import "second/b.amx"');
  assert.equal(decode(unpacked['content/parts/second/b.amx']), 'pub let color = 1');
  assert.deepEqual(unpacked['content/parts/first/icon.svg'], bytesA);
  assert.deepEqual(unpacked['content/parts/second/icon.svg'], bytesB);
  assert.match(decode(unpacked['README.md']), /animatix render content\/scenes\/scene\.amx/);
  assert.equal(Object.keys(unpacked).length, 7);
});

test('does not claim a ZIP when a dependency is absolute, ambiguous or outside the portable tree', async () => {
  const wrong = ['https://remote.test/icon.svg', '/content/icon.svg', 'icon.svg?a=b', 'folder%2Ffile.svg', 'nul.svg'];
  for (const dependency of wrong) {
    const href = new URL(dependency, url).href;
    await assert.rejects(projectFiles('#0s', url, {
      modules: [], assets: [{kind: 'svg', url: href}],
      relocatedAssets: [{kind: 'svg', url: new URL(dependency, local(url)).href}],
    }, signal), {reason: 'path'}, dependency);
  }
  for (const modules of [
    [['../../../escape.amx', '#0s']],
    [['icon.amx', '#0s'], ['Icon.amx', '#0s']],
    [['a', '#0s'], ['a/b.amx', '#0s']],
  ]) {
    await assert.rejects(projectFiles('#0s', url, {modules, assets: [], relocatedAssets: []}, signal), {reason: 'path'});
  }
});

test('fetches bytes only for unavailable payloads and refuses a partial archive', async t => {
  const video = new URL('clip.mp4', url).href;
  const project = {modules: [], assets: [{kind: 'video', url: video}],
    relocatedAssets: [{kind: 'video', url: local('clip.mp4')}]};
  const mock = t.mock.method(globalThis, 'fetch', async () => new Response(new Uint8Array([7, 8])));
  const files = await projectFiles('#0s', url, project, signal);
  assert.deepEqual([...files['content/scenes/clip.mp4']], [7, 8]);
  assert.equal(mock.mock.calls[0].arguments[0].href, video);
  mock.mock.mockImplementation(async () => new Response(null, {status: 404}));
  await assert.rejects(projectFiles('#0s', url, project, signal), {reason: 'asset', file: 'content/scenes/clip.mp4'});
  const modules = Array.from({length: 255}, (_, i) => [`module-${i}.amx`, '#0s']);
  await assert.rejects(projectFiles('#0s', url, {modules, assets: [], relocatedAssets: []}, signal), {reason: 'size'});
});

test('rejects oversized or conflicting paths before copying any asset bytes', async () => {
  let copies = 0;
  const cached = byteLength => ({byteLength, copyBytes() { copies++; return new Uint8Array(byteLength); }});
  const makeProject = (a, b, size) => ({
    modules: [],
    assets: [
      {kind: 'svg', url: new URL(a, url).href, data: cached(2)},
      {kind: 'svg', url: new URL(b, url).href, data: cached(size)},
    ],
    relocatedAssets: [{kind: 'svg', url: local(a)}, {kind: 'svg', url: local(b)}],
  });
  await assert.rejects(projectFiles('#0s', url, makeProject('a.svg', 'b.svg', 64 * 1024 * 1024), signal), {reason: 'size'});
  await assert.rejects(projectFiles('#0s', url, makeProject('a.svg', 'A.svg', 2), signal), {reason: 'path'});
  assert.equal(copies, 0);
});

test('only export-enabled players retain bytes alongside decoded textual assets', async t => {
  const {fetchPreparedAssets} = await import('../../embed/src/player/runtime.js');
  const original = new Uint8Array([239, 187, 191, 60, 115, 118, 103, 47, 62]);
  t.mock.method(globalThis, 'fetch', async () => new Response(original));
  const runtime = {root: url};
  const assets = [{id: 'icon', kind: 'svg', url: 'icon.svg'}];
  const [ordinary] = await fetchPreparedAssets(runtime, assets, signal);
  const [editable] = await fetchPreparedAssets(runtime, assets, signal, new Map(), true);
  assert.deepEqual(ordinary, {id: 'icon', payload: '<svg/>'});
  assert.deepEqual(editable, {...ordinary, bytes: original});
});

test('a broken draft recovers to an exportable project without a renderer', async () => {
  const {inspectSourceProject} = await import('../../embed/src/player/source-project.js');
  const broken = 'import "../parts/code.amx"\n# invalid';
  const fixed = 'import "../parts/code.amx"\n#0s';
  const importKey = '../parts/code.amx';
  const moduleSource = 'pub let value = 42';
  const resource = './examples/entry.rs';
  const parseError = {severity: 'error', code: 'parse-error', line: 2};
  const recoveryNote = {severity: 'warning', code: 'recovered-line', line: 3};
  const requests = [];
  let freed = 0;
  const module = {
    prepare_source(text, modules, vars, entry) {
      assert.deepEqual(vars, {});
      const hasModule = modules[importKey] === moduleSource;
      const analysis = text === broken
        ? {ok: false, diagnostics: [parseError]}
        : hasModule
          ? {ok: true, diagnostics: [], assets: [{id: 'code', kind: 'source-text', url: new URL(resource, entry).href}]}
          : {ok: false, missing_imports: [importKey]};
      return {analysis: () => analysis, free: () => freed++};
    },
    editor_diagnostics: text => text === broken ? [recoveryNote] : [],
    create_player_for_backend: () => assert.fail('CPU check initialized a renderer'),
  };
  const originalFetch = globalThis.fetch;
  globalThis.fetch = async request => {
    const href = String(request);
    requests.push(href);
    if (href === new URL(importKey, url).href) return new Response(moduleSource);
    if (href === new URL(resource, url).href) return new Response('fn main() {}\n');
    assert.fail(`unexpected request: ${href}`);
  };
  try {
    await assert.rejects(inspectSourceProject(module, broken, url, signal), error => {
      assert.deepEqual(error.diagnostics, [parseError, recoveryNote]);
      return true;
    });
    const checked = await inspectSourceProject(module, fixed, url, signal);
    assert.deepEqual(checked.diagnostics, []);
    assert.deepEqual(checked.dependencies, {modules: [importKey], assets: [new URL(resource, url).href]});
    assert.deepEqual(requests, [new URL(importKey, url).href], 'source checking does not eagerly fetch asset bytes');
    const snapshot = checked.project(relocatedProjectEntry(url));
    const files = await projectFiles(fixed, url, snapshot, signal);
    assert.equal(decode(files['content/scenes/scene.amx']), fixed);
    assert.equal(decode(files['content/parts/code.amx']), moduleSource);
    assert.equal(decode(files['content/scenes/examples/entry.rs']), 'fn main() {}\n');
    assert.equal(freed, 4, 'each parse attempt, including relocation, frees its Wasm handle');
  } finally {
    globalThis.fetch = originalFetch;
  }
});

test('cancelling a renderer-free draft check releases its pending import graph', async () => {
  const {inspectSourceProject} = await import('../../embed/src/player/source-project.js');
  const controller = new AbortController();
  const oldFetch = globalThis.fetch;
  let entered;
  const fetching = new Promise(resolve => { entered = resolve; });
  let prepared = 0;
  let freed = 0;
  const module = {
    prepare_source() {
      prepared++;
      return {analysis: () => ({ok: false, missing_imports: ['old.amx']}), free: () => { freed++; }};
    },
    editor_diagnostics: () => assert.fail('a stale import must not be analyzed'),
  };
  globalThis.fetch = async (_url, {signal}) => new Promise((_, reject) => {
    signal.addEventListener('abort', () => reject(signal.reason), {once: true});
    entered();
  });
  try {
    const result = inspectSourceProject(module, 'import "old.amx"', url, controller.signal);
    await fetching;
    controller.abort();
    await assert.rejects(result, {name: 'AbortError'});
    assert.equal(prepared, 1);
    assert.equal(freed, 1);
  } finally {
    controller.abort();
    globalThis.fetch = oldFetch;
  }
});

test('README shell commands single-quote entry filenames containing spaces or shell metacharacters', async () => {
  const specialUrl = "https://example.test/content/scenes/my%20scene's%20%241.amx";
  const files = await projectFiles('#0s', specialUrl, {
    modules: [],
    assets: [],
    relocatedAssets: [],
  }, signal);
  const readme = decode(files['README.md']);
  assert.match(readme, /animatix check 'content\/scenes\/my scene'\\''s \$1\.amx'/);
  assert.match(readme, /animatix render 'content\/scenes\/my scene'\\''s \$1\.amx' -o output\.mp4/);
});
