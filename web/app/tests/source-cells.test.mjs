import assert from 'node:assert/strict';
import test from 'node:test';
import {sourceCells} from '../src/lib/source-cells.ts';

test('only tokenizer keyframes start cells and blank rows keep their place', () => {
  const source = 'let message = $$\n#4s\n$$\n\n#0s\n  actor.color = red\n\n#+2s\n  actor.color = blue\n';
  const first = source.indexOf('#0s');
  const second = source.indexOf('#+2s');
  const ranges = [[14, first - 2, 'string'], [first, first + 3, 'keyframe'], [second, second + 4, 'keyframe']];
  assert.deepEqual(sourceCells(source.split('\n'), ranges), [
    {start: 0, end: 3, next: 4, keyframe: false},
    {start: 4, end: 6, next: 7, keyframe: true},
    {start: 7, end: 9, next: 10, keyframe: true},
  ]);
});

test('a keyframe on the first line does not create a blank definitions cell', () => {
  assert.deepEqual(sourceCells(['#0s', ''], [[0, 3, 'keyframe']]), [
    {start: 0, end: 1, next: 2, keyframe: true},
  ]);
});

test('named cues stay in the time header’s cell', () => {
  const source = '#voice@intro\n#cue:start\n  actor.opacity = 1\n';
  const cue = source.indexOf('#cue:start');
  assert.deepEqual(sourceCells(source.split('\n'), [[0, 12, 'keyframe'], [cue, cue + 10, 'cue']]), [
    {start: 0, end: 3, next: 4, keyframe: true},
  ]);
});

test('syntax errors in an earlier block keep subsequent #1s and #>0.5s headers grouped as distinct cells', () => {
  const source = '#0s\n  dot.at = "\n\n#1s\n  dot.opacity = 1\n\n#>0.5s\n  dot.opacity = 0\n';
  const badQuote = source.indexOf('"');
  // Simulate lexical/failed-parse ranges where only the unterminated string is marked and semantic keyframes are absent.
  const ranges = [[badQuote, badQuote + 1, 'string']];
  assert.deepEqual(sourceCells(source.split('\n'), ranges), [
    {start: 0, end: 2, next: 3, keyframe: true},
    {start: 3, end: 5, next: 6, keyframe: true},
    {start: 6, end: 8, next: 9, keyframe: true},
  ]);
});

test('recovery ignores #cue directives, // comments, #hex colors, and multiline $$...$$ strings', () => {
  const source = [
    'let formula = $$',
    '#4s',
    '$$',
    '// #2s',
    'let tint = #ffad08',
    '#ffad08',
    '#1s',
    '#cue:start',
    '  dot.color = #ffad08',
    '',
    '# SceneA',
    '  dot.opacity = 1',
  ].join('\n');
  const mathStart = source.indexOf('$$');
  const mathEnd = source.indexOf('$$', mathStart + 2) + 2;
  const commentStart = source.indexOf('// #2s');
  const commentEnd = commentStart + '// #2s'.length;
  const hexStart = source.indexOf('#ffad08');
  const ranges = [
    [mathStart, mathEnd, 'string'],
    [commentStart, commentEnd, 'comment'],
    [hexStart, hexStart + 7, 'number'],
  ];
  assert.deepEqual(sourceCells(source.split('\n'), ranges), [
    {start: 0, end: 6, next: 6, keyframe: false},
    {start: 6, end: 9, next: 10, keyframe: true},
    {start: 10, end: 12, next: 12, keyframe: true},
  ]);
});
