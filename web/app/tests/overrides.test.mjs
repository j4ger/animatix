import assert from 'node:assert/strict';
import test from 'node:test';
import {canonicalSceneId, numericDefault, withOverride, overridesFor} from '../src/lib/overrides.ts';

const RIPPLE_FIXTURE = 'config { canvas: (960, 600) }\nlet start_pattern = 0\n#0s\n  dot: Circle(10)\n';
const SHUTTER_FIXTURE = 'config { canvas: (1280, 720) }\nlet readout_ms = 20\n#0s\n  dot: Circle(10)\n';
const BEAT_FIXTURE = [
  'config { canvas: (960, 600), runtime_inputs: {"beat", "diagonal", "stress", "onion_skin"} }',
  'let beat = 0.12',
  'let diagonal = 0',
  'let stress = 0',
  'let onion_skin = 0',
  '#0s',
  '  dot: Circle(10)',
].join('\n');
const FLAGSHIP_FIXTURE = 'config { canvas: (1280, 720) }\nlet freq = 0.5\n#0s\n  dot: Circle(10)\n';
const OPTICS_FIXTURE = 'config { canvas: (960, 600) }\nlet glow = 0.6\nlet frost = 8\n#0s\n  dot: Circle(10)\n';
const PHYSICS_FIXTURE = 'config { canvas: (960, 600) }\nlet damping = 0.25\nlet restitution = 0.8\n#0s\n  dot: Circle(10)\n';

test('a configured download changes exactly the canonical scalar default', () => {
  const configured = withOverride(RIPPLE_FIXTURE, 'start_pattern', 1);
  assert.equal(configured, RIPPLE_FIXTURE.replace(/^let start_pattern = 0$/m, 'let start_pattern = 1'));
  assert.equal(withOverride(configured, 'start_pattern', 0), RIPPLE_FIXTURE);
  for (const query of ['start_pattern=1', 'preset=1']) {
    assert.deepEqual(overridesFor('ripple-and-cascade', new URLSearchParams(query)), [['start_pattern', 1]]);
  }
});

test('rolling-shutter presets arrive in the editor as a source change', () => {
  for (const n of [0, 10, 20, 35]) {
    const [pair] = overridesFor('rolling-shutter', new URLSearchParams(`readout_ms=${n}`));
    assert.deepEqual(pair, ['readout_ms', n]);
    assert.match(withOverride(SHUTTER_FIXTURE, ...pair), new RegExp(`^let readout_ms = ${n}$`, 'm'));
  }
});

test('query strings cannot inject unsupported scene variables or expressions', () => {
  for (const [id, q] of [
    ['first-move', 'preset=1'],
    ['ripple-and-cascade', 'preset=2'],
    ['rolling-shutter', 'readout_ms=NaN'],
    ['rolling-shutter', 'readout_ms=0%3Balert(1)'],
  ]) {
    assert.deepEqual(overridesFor(id, new URLSearchParams(q)), []);
  }
  assert.throws(() => withOverride('let start_pattern = 0', 'unknown', 1));
  assert.throws(() => withOverride('let start_pattern = 0', 'start_pattern', Infinity));
  assert.throws(() => withOverride('let phase = 0', 'start_pattern', 1));
});

test('the retired spacing sketch opens the Row layout lesson', () => {
  assert.equal(canonicalSceneId('label-spacing'), 'compose');
});

test('the rhythm study carries all three choices into editable source', () => {
  const choices = overridesFor('give-it-a-beat', new URLSearchParams('stress=2&beat=0.20&diagonal=1&onion_skin=1'));
  const edited = choices.reduce((source, [key, value]) => withOverride(source, key, value), BEAT_FIXTURE);
  assert.match(edited, /let beat = 0.2\nlet diagonal = 1\nlet stress = 2/);
  assert.match(edited, /let onion_skin = 0/);
});

test('flagship and micro-scene presets rewrite scalar defaults cleanly', () => {
  assert.match(withOverride(FLAGSHIP_FIXTURE, 'freq', 0.25), /^let freq = 0\.25$/m);
  assert.match(withOverride(FLAGSHIP_FIXTURE, 'freq', 1), /^let freq = 1$/m);
  assert.match(withOverride(OPTICS_FIXTURE, 'glow', 1.4), /^let glow = 1\.4$/m);
  assert.match(withOverride(OPTICS_FIXTURE, 'frost', 16), /^let frost = 16$/m);
  assert.match(withOverride(PHYSICS_FIXTURE, 'damping', 0.75), /^let damping = 0\.75$/m);
  assert.match(withOverride(PHYSICS_FIXTURE, 'restitution', 0.9), /^let restitution = 0\.9$/m);
  assert.deepEqual(
    overridesFor('micro-physics', new URLSearchParams('damping=0.75&restitution=0.90')),
    [['damping', 0.75], ['restitution', 0.9]],
  );
  const sectionFixture = 'let cut = 0.5\nlet pitch = 24deg // angle\n';
  assert.equal(numericDefault(sectionFixture, 'pitch'), 24);
  assert.equal(withOverride(sectionFixture, 'pitch', 30), 'let cut = 0.5\nlet pitch = 30deg // angle\n');
});
