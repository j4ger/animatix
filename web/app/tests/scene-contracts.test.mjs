import assert from 'node:assert/strict';
import test from 'node:test';
import {insertionSteps, sourceCues} from '../src/lib/insertion-steps.ts';

const INSERTION_FIXTURE = [
  'config { theme: "paper", appearance: "light", canvas: (960, 600) }',
  '',
  '#0s',
  '  sorted: Row, at: (480, 300) {',
  '    card0: Rect((80, 100))',
  '    card1: Rect((80, 100))',
  '    card2: Rect((80, 100))',
  '  }',
  '  key: Rect((80, 100)), at: (700, 300)',
  '  caption: Text("Start"), at: (480, 90)',
  '',
  '#3.7s',
  '  caption.text = "Shift 5"',
  '  sorted[2].at = (600, 300) [1.25s, in_out]',
  '',
  '#>2s',
  '  caption.text = "Shift 4"',
  '  sorted[1].at = (500, 300) [1.25s, in_out]',
  '',
  '#>0.5s',
  '  caption.text = "Insert 3"',
  '  key.at = (400, 300) [1.5s, in_out]',
].join('\n');

test('every inspectable move identifies its original AMX line and cue', () => {
  const steps = insertionSteps(INSERTION_FIXTURE);
  assert.deepEqual(steps.map(step => [step.id, step.start, step.duration]), [
    ['five', 3.7, 1.25], ['four', 6.95, 1.25], ['key', 8.7, 1.5],
  ]);
  for (const step of steps) {
    assert.equal(INSERTION_FIXTURE.split('\n')[step.line - 1].trim(), step.code);
  }
});

test('editing a move in the Playground follows the new cue and duration', () => {
  const edited = INSERTION_FIXTURE
    .replace('#>2s', '#7s')
    .replace('sorted[1].at = (500, 300) [1.25s, in_out]', 'sorted[1].at = (500, 300) [1.6s, in_out]');
  const steps = insertionSteps('// Added line\n' + edited);
  const move = steps.find(step => step.id === 'four');
  assert.equal(move.start, 7);
  assert.equal(move.duration, 1.6);
  assert.equal(move.line, insertionSteps(INSERTION_FIXTURE)[1].line + 1);
  // Relative-end `#>` cascades downstream moves when `sorted[1].at` runs 7s -> 8.6s + 0.5s = 9.1s.
  assert.equal(steps.find(step => step.id === 'key').start, 9.1);
});

test('steps still resolve against older drafts with named actors', () => {
  const previous = INSERTION_FIXTURE.replace('sorted[2].at', 'five.at').replace('sorted[1].at', 'four.at');
  assert.deepEqual(insertionSteps(previous).map(({id, start}) => [id, start]), [
    ['five', 3.7], ['four', 6.95], ['key', 8.7],
  ]);
});

test('the source navigator resolves absolute, relative (#+), and relative-end (#>) cues', () => {
  const cues = sourceCues(INSERTION_FIXTURE);
  assert.equal(cues.length, INSERTION_FIXTURE.match(/^#/gm).length);
  assert.deepEqual(sourceCues('// #4s\n#0s\n#750ms // reveal\n#1.2s').map(({line, time}) => [line, time]), [
    [2, 0], [3, 0.75], [4, 1.2],
  ]);
  const relative = [
    '#0s',
    '  a: Rect((10, 10))',
    '  a.at = (50, 10) [700ms]',
    '#+500ms',
    '  fade_in(a) [500ms]',
    '#>0.2s [400ms]',
    '  a.opacity = 0.5',
    '#>',
    '  a.opacity = 1 [300ms, delay: 100ms]',
    '#>-0.2s',
    '  a.scale = 1.1',
    '#>-5s',
    '  a.scale = 1',
  ].join('\n');
  assert.deepEqual(sourceCues(relative).map(({label, time}) => [label, time]), [
    ['0s', 0],
    ['+500ms', 0.5],
    ['>0.2s', 1.2],
    ['>', 1.6],
    ['>-0.2s', 1.8],
    ['>-5s', 0],
  ]);
});
