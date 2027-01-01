import assert from 'node:assert/strict';
import {readFileSync} from 'node:fs';
import {registerHooks} from 'node:module';
import test from 'node:test';

const stubExports = {
  '../lib/confirm-dialog': 'export const confirmDialog = async () => false;',
  '../lib/requests': 'export const fetchSource = async () => "";',
  '../lib/overrides': 'export const canonicalSceneId = x => x; export const overridesFor = () => []; export const parameterQueryNames = []; export const withOverride = x => x;',
  '../lib/insertion-steps': 'export const insertionId = ""; export const insertionSteps = () => [];',
  '../lib/editor-transfer': 'export const takeEditorTransfer = () => undefined; export const transferEditor = () => {};',
  '../lib/client-ui': 'export const clientUi = () => k => k;',
  './editable-scene': 'export const editableScene = () => ({});',
  './editable-scene-dom': 'export const replaceEditorValue = () => false;',
  './param-sliders': 'export const initPlaygroundSliders = () => ({ sync: () => {}, loadScene: () => {} });',
};

registerHooks({
  resolve(specifier, context, nextResolve) {
    if (context.parentURL?.endsWith('/web/app/src/scripts/playground.ts') && specifier in stubExports) {
      return {url: `stub:${specifier}`, shortCircuit: true};
    }
    return nextResolve(specifier, context);
  },
  load(url, context, nextLoad) {
    if (url.startsWith('stub:')) {
      const key = url.slice(5);
      return {format: 'module', source: stubExports[key], shortCircuit: true};
    }
    return nextLoad(url, context);
  },
});

const {findConfigBlock, splitConfigEntries, readThemeConfig, patchThemeConfig} =
  await import('../src/scripts/playground.ts');

test('findConfigBlock handles nested braces, strings, and comments', () => {
  const source = [
    '// config { theme: "chalk" }',
    'let note = "config { theme: \\"blueprint\\" }"',
    'config {',
    '  // stage size',
    '  canvas: (960, 600),',
    '  runtime_inputs: {"beat", "diagonal", "a } b"},',
    '  font_files: {',
    '    body: "Inter.ttf",',
    '  },',
    '}',
    '#0s',
    '  dot: Circle(10)',
  ].join('\n');

  const block = findConfigBlock(source);
  assert.ok(block);
  assert.equal(source.slice(block.start, block.end).startsWith('config {'), true);
  assert.equal(source.slice(block.start, block.end).endsWith('}'), true);
  assert.ok(block.body.includes('runtime_inputs: {"beat", "diagonal", "a } b"}'));
  assert.ok(block.body.includes('font_files: {'));
});

test('patchThemeConfig preserves nested runtime_inputs in single-line config blocks', () => {
  const source = 'config { canvas: (960, 600), duration: 4.5, runtime_inputs: {"beat", "diagonal", "stress", "onion_skin"} }\n\n#0s\n  dot: Circle(10)\n';
  const patched = patchThemeConfig(source, 'paper', 'light');
  assert.match(patched, /config \{ theme: "paper", appearance: light, canvas: \(960, 600\), duration: 4\.5, runtime_inputs: \{"beat", "diagonal", "stress", "onion_skin"\} \}/);
  assert.deepEqual(readThemeConfig(patched), {theme: 'paper', appearance: 'light'});
});

test('patchThemeConfig strips legacy colorscheme and explicit bg while preserving other keys', () => {
  const withColorscheme = 'config { style: "compact", colorscheme: "editorial-dark", canvas: (1280, 720), ease: in_out, tail: 1s }\n\n#0s\n';
  const patched1 = patchThemeConfig(withColorscheme, 'blueprint', 'dark');
  assert.equal(
    patched1,
    'config { theme: "blueprint", appearance: dark, style: "compact", canvas: (1280, 720), ease: in_out, tail: 1s }\n\n#0s\n',
  );

  const withBg = 'config { canvas: (960, 600), bg: #191816 }\n\n#0s\n';
  const patched2 = patchThemeConfig(withBg, 'paper', 'light');
  assert.equal(
    patched2,
    'config { theme: "paper", appearance: light, canvas: (960, 600) }\n\n#0s\n',
  );
});

test('patchThemeConfig preserves multiline comments and nested font_files', () => {
  const source = [
    'config {',
    '  // Stage setup',
    '  canvas: (1280, 720), // 16:9 HD',
    '  colorscheme: "editorial-dark", // legacy',
    '  bg: #090b0f,',
    '  font_files: {',
    '    // primary face',
    '    body: "Inter.ttf",',
    '    mono: "JetBrainsMono.ttf",',
    '  },',
    '  tail: 1s',
    '}',
  ].join('\n');

  const patched = patchThemeConfig(source, 'chalk', 'dark');
  assert.ok(patched.includes('  theme: "chalk",'));
  assert.ok(patched.includes('  appearance: dark,'));
  assert.ok(patched.includes('  // Stage setup\n'));
  assert.ok(patched.includes('  canvas: (1280, 720), // 16:9 HD\n'));
  assert.ok(patched.includes('body: "Inter.ttf",'));
  assert.ok(patched.includes('mono: "JetBrainsMono.ttf",'));
  assert.ok(patched.includes('  tail: 1s,'));
  assert.ok(!patched.includes('colorscheme:'));
  assert.ok(!patched.includes('bg:'));
});

test('patchThemeConfig inserts config after leading comments and import lines', () => {
  const withImports = [
    '// Scene description',
    'import "../templates/layout.amx"',
    'import "../templates/helpers.amx"',
    '',
    'let x = 1',
  ].join('\n');
  assert.equal(
    patchThemeConfig(withImports, 'paper', 'light'),
    [
      '// Scene description',
      'import "../templates/layout.amx"',
      'import "../templates/helpers.amx"',
      '',
      'config { theme: "paper", appearance: light }',
      '',
      'let x = 1',
    ].join('\n'),
  );

  const withCommentOnly = '// Leading note\npub component Leaf() {}\n';
  assert.equal(
    patchThemeConfig(withCommentOnly, 'studio', 'dark'),
    '// Leading note\nconfig { theme: "studio", appearance: dark }\n\npub component Leaf() {}\n',
  );

  const plain = '#0s\n  dot: Circle(10)\n';
  assert.equal(
    patchThemeConfig(plain, 'chalk', 'dark'),
    'config { theme: "chalk", appearance: dark }\n\n#0s\n  dot: Circle(10)\n',
  );
});

test('readThemeConfig infers toolbar state from legacy colorscheme', () => {
  assert.deepEqual(readThemeConfig('config { colorscheme: "paper" }'), {theme: 'paper', appearance: 'light'});
  assert.deepEqual(readThemeConfig('config { colorscheme: "blueprint" }'), {theme: 'blueprint', appearance: 'dark'});
  assert.deepEqual(readThemeConfig('config { colorscheme: "chalkboard" }'), {theme: 'chalk', appearance: 'dark'});
  assert.deepEqual(readThemeConfig('config { colorscheme: "editorial-dark" }'), {theme: 'studio', appearance: 'dark'});
  assert.deepEqual(readThemeConfig('config { colorscheme: "studio-dark" }'), {theme: 'studio', appearance: 'dark'});
  assert.deepEqual(readThemeConfig('config { colorscheme: "default-light" }'), {theme: 'studio', appearance: 'light'});
  assert.deepEqual(
    readThemeConfig('config { theme: "chalk", appearance: "light", colorscheme: "paper" }'),
    {theme: 'chalk', appearance: 'light'},
  );
});

test('patchThemeConfig works cleanly across all public scenes', () => {
  const examplesRoot = new URL('../../../examples/', import.meta.url);
  const manifest = JSON.parse(readFileSync(new URL('manifest.json', examplesRoot), 'utf8'));
  const files = manifest.entries.filter(e => e.public_scene).map(e => e.entry).sort();
  assert.ok(files.length > 0, 'expected public scenes in examples/manifest.json');

  for (const file of files) {
    const source = readFileSync(new URL(file, examplesRoot), 'utf8');
    const patched = patchThemeConfig(source, 'paper', 'light');
    assert.deepEqual(readThemeConfig(patched), {theme: 'paper', appearance: 'light'}, `failed on ${file}`);

    const block = findConfigBlock(patched);
    assert.ok(block, `missing config block after patch on ${file}`);
    const entries = splitConfigEntries(block.body);
    assert.ok(!entries.some(e => e.key === 'colorscheme'), `colorscheme left behind on ${file}`);
    assert.ok(!entries.some(e => e.key === 'bg'), `bg left behind on ${file}`);

    // Ensure no import line appears after the config block
    const afterConfig = patched.slice(block.end);
    assert.ok(!/^\s*import\s+"/m.test(afterConfig), `config inserted before import on ${file}`);
  }
});
