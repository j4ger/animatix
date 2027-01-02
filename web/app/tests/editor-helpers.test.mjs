import assert from 'node:assert/strict';
import {readFileSync} from 'node:fs';
import test from 'node:test';
import {orderProblems, sourceProblemLine} from '../src/lib/editor-diagnostics.ts';
import {diagnosticSelection} from '../src/lib/errors.ts';
import {downloadFilename, externalDownloadFiles, withSharedLayout} from '../src/lib/portable-source.ts';

const problem = (severity, line, rest = {}) => ({diagnostic: {severity, line, ...rest}});

test('diagnostics prioritize errors, retain source order, and gate jump targets to open source', () => {
  const problems = [
    problem('warning', 1), problem('error', 4, {column: 5}),
    problem('error', 4, {column: 2}), problem('error', null),
    problem('info', 2), problem('error', 3),
  ];
  assert.deepEqual(orderProblems(problems), [5, 2, 1, 3, 0, 4].map(i => problems[i]));

  assert.equal(sourceProblemLine(4, problem('warning', 4)), 4);
  assert.equal(sourceProblemLine(4, problem('warning', 4, {scene: 'chapter'})), 4);
  assert.equal(sourceProblemLine(4, problem('warning', 1, {file: 'module.amx'})), undefined);
  assert.equal(sourceProblemLine(4, {...problem('warning', 1), scene: 'second'}), undefined);
  for (const line of [0, 1.5, 5, null]) {
    assert.equal(sourceProblemLine(4, problem('warning', line)), undefined);
  }
});

test('diagnosticSelection maps UTF-16 spans, authored labels, and collision ranges while skipping external files', () => {
  const source = '// 😀\r\nmsg: "中文🎬\nend';
  const start = source.indexOf('"');
  const bytes = Buffer.byteLength(source.slice(0, start));
  assert.deepEqual(diagnosticSelection(source, {line: 2, span: [bytes, Buffer.byteLength(source)]}), {
    from: 5, length: source.length - start,
  });
  assert.deepEqual(diagnosticSelection('😀x', {line: 1, column: 2}), {from: 2, length: 1});

  assert.deepEqual(diagnosticSelection('  actor: Rect', {line: 1, column: 3, subject: 'actor'}), {from: 2, length: 5});
  assert.deepEqual(diagnosticSelection('  other: Rect', {line: 1, column: 3, subject: 'actor'}), {from: 2, length: 1});
  assert.equal(diagnosticSelection('  actor: Rect', {file: 'other.amx', line: 1, column: 3}), undefined);

  const collisionSrc = 'left: Group { disk: Rect }\nright: Group {\n  disk: Rect\n}';
  const warning = {
    line: 3, column: 3, end_line: 3, end_column: 7,
    subject: 'galaxy.disk',
    previous_declaration: {line: 1, column: 15, end_line: 1, end_column: 19},
  };
  assert.deepEqual(diagnosticSelection(collisionSrc, warning), {from: 2, length: 4});
  assert.deepEqual(diagnosticSelection(collisionSrc, warning.previous_declaration), {from: 14, length: 4});
  assert.deepEqual(
    diagnosticSelection('🌌 disk', {line: 1, column: 3, end_line: 1, end_column: 7}),
    {from: 3, length: 4},
  );
  assert.equal(diagnosticSelection(collisionSrc, {...warning.previous_declaration, file: 'chapters/remote.amx'}), undefined);
});

test('portable-source inlines shared layout, resolves external download files, and names edited files', () => {
  const layout = readFileSync(new URL('../../../examples/lib/layout.amx', import.meta.url), 'utf8');
  const draft = 'import "../lib/layout.amx"\n\nlet start_pattern = 1\n';
  const portable = withSharedLayout(draft, layout);
  assert.ok(portable.startsWith(layout.trimEnd()));
  assert.ok(portable.endsWith('\n\nlet start_pattern = 1\n'));
  assert.equal(withSharedLayout('let s = "example"\n', layout), 'let s = "example"\n');

  const base = 'https://example.com/content/scenes/main.amx';
  const source = 'import "../lib/layout.amx"\nimport "tile.amx"';
  const dependencies = {
    modules: ['../lib/layout.amx', 'tile.amx', './tile.amx'],
    assets: [
      'https://example.com/content/scenes/swatches.svg',
      'https://cdn.example.com/img/stamp.png?token=private',
      'data:image/png;base64,abc',
    ],
  };
  assert.deepEqual(
    externalDownloadFiles(source, dependencies, base, true),
    ['tile.amx', '/content/scenes/swatches.svg', 'https://cdn.example.com/img/stamp.png'],
  );
  assert.deepEqual(
    externalDownloadFiles(source, {modules: ['../lib/layout.amx'], assets: []}, base, false),
    ['../lib/layout.amx'],
  );
  assert.equal(downloadFilename('first-move', false), 'first-move.amx');
  assert.equal(downloadFilename('first-move', true), 'first-move-edited.amx');
});
