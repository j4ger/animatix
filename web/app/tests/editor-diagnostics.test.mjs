import assert from 'node:assert/strict';
import test from 'node:test';
import {orderProblems, sourceProblemLine} from '../src/lib/editor-diagnostics.ts';

const problem = (severity, line, rest = {}) => ({diagnostic: {severity, line, ...rest}});

test('diagnostics prioritize errors, then retain source order within each severity', () => {
  const problems = [
    problem('warning', 1), problem('error', 4, {column: 5}),
    problem('error', 4, {column: 2}), problem('error', null),
    problem('info', 2), problem('error', 3),
  ];
  assert.deepEqual(orderProblems(problems), [5, 2, 1, 3, 0, 4].map(i => problems[i]));
});

test('only document locations in the open source can be used as editor jump targets', () => {
  assert.equal(sourceProblemLine(4, problem('warning', 4)), 4);
  assert.equal(sourceProblemLine(4, problem('warning', 4, {scene: 'chapter'})), 4);
  assert.equal(sourceProblemLine(4, problem('warning', 1, {file: 'module.amx'})), undefined);
  assert.equal(sourceProblemLine(4, {...problem('warning', 1), scene: 'second'}), undefined);
  for (const line of [0, 1.5, 5, null]) {
    assert.equal(sourceProblemLine(4, problem('warning', line)), undefined);
  }
});
