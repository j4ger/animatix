import assert from 'node:assert/strict';
import {readFileSync} from 'node:fs';
import test from 'node:test';
import {tokenizeAmx} from '../src/lib/amx-static-highlight.ts';

test('tokenizeAmx preserves source verbatim and highlights key AMX roles', () => {
  const source = readFileSync(new URL('../public/sdk-examples/scrub.amx', import.meta.url), 'utf8').trim();
  const tokens = tokenizeAmx(source);

  assert.equal(tokens.map((t) => t.text).join(''), source);

  const byText = new Map(tokens.filter((t) => t.role).map((t) => [t.text, t.role]));
  assert.equal(byText.get('config'), 'keyword');
  assert.equal(byText.get('in_out'), 'enum_member');
  assert.equal(byText.get('#0s'), 'keyframe');
  assert.equal(byText.get('#>0.25s'), 'keyframe');
  assert.equal(byText.get('#cue:start'), 'cue');
  assert.equal(byText.get('#step'), 'cue');
  assert.equal(byText.get('#pause'), 'cue');
  assert.equal(byText.get('tile'), 'label');
  assert.equal(byText.get('Rect'), 'type');
  assert.equal(byText.get('#65d9e8'), 'number');
  assert.equal(byText.get('#ffc36b'), 'number');
});
