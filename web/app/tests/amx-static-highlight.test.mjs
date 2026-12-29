import assert from 'node:assert/strict';
import {readFileSync} from 'node:fs';
import test from 'node:test';
import {KEYWORDS, tokenizeAmx} from '../src/lib/amx-static-highlight.ts';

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

  const extra = tokenizeAmx('sequence {\n  #2b\n  match x { null => 1.5b }\n}');
  const extraRoles = new Map(extra.filter((t) => t.role).map((t) => [t.text, t.role]));
  assert.equal(extraRoles.get('sequence'), 'keyword');
  assert.equal(extraRoles.get('match'), 'keyword');
  assert.equal(extraRoles.get('null'), 'keyword');
  assert.equal(extraRoles.get('#2b'), 'keyframe');
  assert.equal(extraRoles.get('1.5b'), 'number');
});

test('KEYWORDS stays synchronized with Rust animatix-syntax builtins::KEYWORDS', () => {
  const rustBuiltins = readFileSync(
    new URL('../../../crates/animatix-syntax/src/builtins.rs', import.meta.url),
    'utf8',
  );
  const blockMatch = rustBuiltins.match(/pub const KEYWORDS:\s*&\[&str\]\s*=\s*&\[([\s\S]*?)\];/);
  assert.ok(blockMatch, 'expected KEYWORDS constant in crates/animatix-syntax/src/builtins.rs');
  const rustKeywords = [...blockMatch[1].matchAll(/"([^"]+)"/g)].map((m) => m[1]);
  assert.ok(rustKeywords.length > 0);
  for (const kw of rustKeywords) {
    assert.ok(KEYWORDS.has(kw), `missing Rust keyword '${kw}' in amx-static-highlight.ts`);
  }
  for (const literal of ['true', 'false', 'null']) {
    assert.ok(KEYWORDS.has(literal), `missing literal '${literal}' in amx-static-highlight.ts`);
  }
});

test('KEYWORDS stays synchronized with Rust animatix-syntax builtins::KEYWORDS', () => {
  const rustBuiltins = readFileSync(
    new URL('../../../crates/animatix-syntax/src/builtins.rs', import.meta.url),
    'utf8',
  );
  const blockMatch = rustBuiltins.match(/pub const KEYWORDS:\s*&\[&str\]\s*=\s*&\[([\s\S]*?)\];/);
  assert.ok(blockMatch, 'expected KEYWORDS constant in crates/animatix-syntax/src/builtins.rs');
  const rustKeywords = [...blockMatch[1].matchAll(/"([^"]+)"/g)].map((m) => m[1]);
  assert.ok(rustKeywords.length > 0);
  for (const kw of rustKeywords) {
    assert.ok(KEYWORDS.has(kw), `missing Rust keyword '${kw}' in amx-static-highlight.ts`);
  }
  for (const literal of ['true', 'false', 'null']) {
    assert.ok(KEYWORDS.has(literal), `missing literal '${literal}' in amx-static-highlight.ts`);
  }
});
