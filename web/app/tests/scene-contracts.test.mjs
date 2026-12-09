import assert from 'node:assert/strict';
import {readFileSync} from 'node:fs';
import test from 'node:test';
import {inspectPng} from '../../tools/test/web-smoke-pixels.mjs';
import {insertionSteps, sourceCues} from '../src/lib/insertion-steps.ts';

const source = readFileSync(new URL('../../content/scenes/insertion-sort.amx', import.meta.url), 'utf8');

test('the insertion sort poster fills the authored insertion sort frame', () => {
  const poster = readFileSync(new URL('../../content/posters/insertion-sort.png', import.meta.url));
  const {width, height, pixels} = inspectPng(poster);
  const [, sceneWidth, sceneHeight] = source.match(/(?:canvas_size|canvas):\s*\((\d+),\s*(\d+)\)/);
  assert.deepEqual([width, height], [Number(sceneWidth), Number(sceneHeight)]);
  const lowerRight = (Math.floor(height * 0.95) * width + Math.floor(width * 0.95)) * 4;
  const [r, g, b, a] = pixels.subarray(lowerRight, lowerRight + 4);
  assert.ok(Math.min(r, g, b) > 180 && a === 255, 'the paper backdrop reaches the lower-right corner');
});

test('every inspectable move identifies its original AMX line and cue', () => {
  const steps = insertionSteps(source);
  assert.deepEqual(steps.map(step => [step.id, step.start, step.duration]), [
    ['five', 3.7, 1.25], ['four', 6.95, 1.25], ['key', 8.7, 1.5],
  ]);
  for (const step of steps) {
    assert.equal(source.split('\n')[step.line - 1].trim(), step.code);
  }
});

test('editing a move in the Playground follows the new cue and duration', () => {
  const edited = source.replace(/(#>0\.45s\s*\n\s*caption[^\n]*\n\s*sorted\[1\]\.at)/, (_, rest) =>
    rest.replace('#>0.45s', '#7s')).replace(/sorted\[1\]\.at[^\n]+/, line => line.replace('1.25s', '1.6s'));
  const steps = insertionSteps('// Added line\n' + edited);
  const move = steps.find(step => step.id === 'four');
  assert.equal(move.start, 7);
  assert.equal(move.duration, 1.6);
  assert.equal(move.line, insertionSteps(source)[1].line + 1);
  // Relative-end `#>` cascades downstream moves when `sorted[1].at` grows by 0.35s from 7s -> 8.6s + 0.5s = 9.1s.
  assert.equal(steps.find(step => step.id === 'key').start, 9.1);
});

test('steps still resolve against older drafts with named actors', () => {
  const previous = source.replace('sorted[2].at', 'five.at').replace('sorted[1].at', 'four.at');
  assert.deepEqual(insertionSteps(previous).map(({id, start}) => [id, start]), [
    ['five', 3.7], ['four', 6.95], ['key', 8.7],
  ]);
});

test('the source navigator resolves absolute, relative (#+), and relative-end (#>) cues', () => {
  const cues = sourceCues(source);
  assert.equal(cues.length, source.match(/^#/gm).length);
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
