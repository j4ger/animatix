import assert from 'node:assert/strict';
import {readFileSync} from 'node:fs';
import test from 'node:test';

import {downloadFilename, externalDownloadFiles, withSharedLayout} from '../src/lib/portable-source.ts';

test('downloaded AMX includes its layout and retains edited scene data', () => {
  const layout = readFileSync(new URL('../../content/templates/layout.amx', import.meta.url), 'utf8');
  const draft = 'import "../templates/layout.amx"\n\nlet start_pattern = 1\n';
  const portable = withSharedLayout(draft, layout);
  assert.ok(portable.startsWith(layout.trimEnd()));
  assert.ok(portable.endsWith('\n\nlet start_pattern = 1\n'));
  assert.equal(withSharedLayout('let s = "example"\n', layout), 'let s = "example"\n');
});

test('export lists resolved modules and assets, excluding the layout only when inlined', () => {
  const base = 'https://example.com/content/scenes/main.amx';
  const source = 'import "../templates/layout.amx"\nimport "tile.amx"';
  const dependencies = {
    modules: ['../templates/layout.amx', 'tile.amx', './tile.amx'],
    assets: ['https://example.com/content/scenes/swatches.svg', 'https://cdn.example.com/img/stamp.png?token=private', 'data:image/png;base64,abc'],
  };
  assert.deepEqual(externalDownloadFiles(source, dependencies, base, true),
    ['tile.amx', '/content/scenes/swatches.svg', 'https://cdn.example.com/img/stamp.png']);
  assert.deepEqual(externalDownloadFiles(source, {modules: ['../templates/layout.amx'], assets: []}, base, false),
    ['../templates/layout.amx']);
});

test('export uses a distinct filename for edited examples', () => {
  assert.equal(downloadFilename('first-move', false), 'first-move.amx');
  assert.equal(downloadFilename('first-move', true), 'first-move-edited.amx');
});
