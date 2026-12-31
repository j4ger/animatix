import assert from 'node:assert/strict';
import {existsSync, readFileSync} from 'node:fs';
import {registerHooks, stripTypeScriptTypes} from 'node:module';
import test from 'node:test';
import {fileURLToPath} from 'node:url';

registerHooks({
  resolve(specifier, context, nextResolve) {
    if (context.parentURL?.includes('/web/app/src/lib/') && specifier.startsWith('./') && !/\.[a-z]+$/i.test(specifier)) {
      return nextResolve(`${specifier}.ts`, context);
    }
    return nextResolve(specifier, context);
  },
  load(url, context, nextLoad) {
    if (url.endsWith('/web/app/src/lib/content.ts')) {
      const raw = readFileSync(fileURLToPath(url), 'utf8').replaceAll('import.meta.env.BASE_URL', "'/'");
      return {format: 'module', source: stripTypeScriptTypes(raw), shortCircuit: true};
    }
    return nextLoad(url, context);
  },
});

const {catalogSpecimens} = await import('../src/lib/catalog.ts');
const {playgroundSceneGroups, playgroundScenes} = await import('../src/lib/scene-catalog.ts');

const examplesRoot = new URL('../../../examples/', import.meta.url);
const manifest = JSON.parse(readFileSync(new URL('manifest.json', examplesRoot), 'utf8'));
const diskScenes = manifest.entries
  .filter(entry => entry.public_scene)
  .map(entry => entry.id)
  .sort();
const catalogIds = catalogSpecimens.map(specimen => specimen.id).sort();
const expectedAllIds = [...diskScenes, ...catalogIds].sort();

test('playgroundSceneGroups covers all 53 public AMX scenes plus 16 visual catalog specimens in EN and ZH', () => {
  assert.equal(diskScenes.length, 53);
  assert.equal(catalogIds.length, 16);
  const enGroups = playgroundSceneGroups('en');
  const zhGroups = playgroundSceneGroups('zh');

  assert.equal(enGroups.length, 8);
  assert.equal(zhGroups.length, 8);
  assert.deepEqual(
    enGroups.map(group => group.id),
    ['interactive', 'getting-started', 'physics', 'math', 'spatial', 'techniques', 'comparisons', 'catalog'],
  );

  for (let i = 0; i < enGroups.length; i++) {
    assert.ok(enGroups[i].label.trim().length > 0, `EN group ${i} needs a non-empty label`);
    assert.ok(zhGroups[i].label.trim().length > 0, `ZH group ${i} needs a non-empty label`);
    assert.notEqual(enGroups[i].label, zhGroups[i].label);
    assert.deepEqual(
      enGroups[i].scenes.map(scene => scene.id),
      zhGroups[i].scenes.map(scene => scene.id),
    );
    for (const scene of enGroups[i].scenes) assert.ok(scene.title.trim().length > 0);
    for (const scene of zhGroups[i].scenes) assert.ok(scene.title.trim().length > 0);
  }

  const catalogGroup = enGroups.find(group => group.id === 'catalog');
  assert.ok(catalogGroup);
  for (const scene of catalogGroup.scenes) {
    assert.ok(scene.sourcePath?.startsWith('content/catalog/'), `expected catalog sourcePath on ${scene.id}`);
    const file = scene.sourcePath.slice('content/catalog/'.length);
    assert.ok(
      existsSync(new URL(`reference/${file}`, examplesRoot)),
      `missing catalog source examples/reference/${file}`,
    );
  }

  const enIds = enGroups.flatMap(group => group.scenes.map(scene => scene.id));
  const zhIds = zhGroups.flatMap(group => group.scenes.map(scene => scene.id));
  assert.equal(new Set(enIds).size, expectedAllIds.length, 'must have zero duplicate scene IDs');
  assert.deepEqual([...enIds].sort(), expectedAllIds);
  assert.deepEqual([...zhIds].sort(), expectedAllIds);
  assert.deepEqual(playgroundScenes('en').map(scene => scene.id), enIds);
  assert.deepEqual(playgroundScenes('zh').map(scene => scene.id), zhIds);
});
