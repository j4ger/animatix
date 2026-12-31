import test from 'node:test';
import assert from 'node:assert/strict';
import {readFileSync, existsSync} from 'node:fs';
import {registerHooks} from 'node:module';

registerHooks({
  resolve(specifier, context, nextResolve) {
    if (
      context.parentURL?.includes('/web/app/src/lib/') &&
      specifier.startsWith('./') &&
      !/\.[a-z]+$/i.test(specifier)
    ) {
      return nextResolve(`${specifier}.ts`, context);
    }
    return nextResolve(specifier, context);
  },
});

const {
  featuredGalleryFilms,
  galleryEntries,
  galleryGroups,
  works,
} = await import('../src/lib/gallery.ts');
const {galleryFilms: homeFilms, galleryInteractive: microScenes, smallExamples} = await import('../src/lib/gallery.ts');
const {techniques} = await import('../src/lib/techniques.ts');

const src = path => new URL(path, import.meta.url);
const examplesManifest = JSON.parse(readFileSync(src('../../../examples/manifest.json'), 'utf8'));
const sceneFile = id => {
  const entry = examplesManifest.entries.find(e => e.id === id);
  assert.ok(entry, `missing manifest entry for ${id}`);
  return src(`../../../examples/${entry.entry}`);
};

test('all techniques have unique canonical source and a teaching intent', () => {
  assert.equal(techniques.length, 8);
  assert.equal(new Set(techniques.map(x => x.id)).size, 8);
  for (const t of techniques) {
    assert.ok(t.goal && t.explanation && t.exercise && t.rule);
    assert.ok(existsSync(sceneFile(t.file)));
  }
});

test('the artifact publishes current content, not legacy sources or developer tools', () => {
  const script = readFileSync(src('../../../web/tools/site/site-artifact.sh'), 'utf8');
  assert.match(script, /entries=\(logo\.svg assets content\)/);
  assert.match(script, /cp -R web\/app\/dist\/\./);
  assert.doesNotMatch(script, /entries=\([^)]*\b(?:demos|tour|recipes|scenes|dev)\b/);
});

test('each curated work has a provenance-bound poster', () => {
  const ids = works.map(w => w.id);
  const manifest = JSON.parse(readFileSync(src('../../content/preview-manifest.json'), 'utf8'));
  assert.deepEqual(manifest.works.map(w => w.id).sort(), [...ids].sort());
  for (const w of manifest.works) {
    assert.equal(w.width, 1280);
    assert.equal(w.height, 720);
    assert.equal(w.fps, '24/1');
  }
});

test('unified gallery organizes all 18 showcase works into 3 film domains with 4 flagship hero films and valid posters', () => {
  const enGroups = galleryGroups('en');
  const zhGroups = galleryGroups('zh');
  assert.deepEqual(enGroups.map(g => g.id), ['physics', 'math', 'spatial']);
  assert.deepEqual(zhGroups.map(g => g.id), ['physics', 'math', 'spatial']);

  const enEntries = galleryEntries('en');
  const zhEntries = galleryEntries('zh');
  assert.equal(enEntries.length, 18);
  assert.equal(new Set(enEntries.map(e => e.id)).size, 18);
  assert.deepEqual(enEntries.map(e => e.id), zhEntries.map(e => e.id));

  for (const entry of [...enEntries, ...zhEntries]) {
    assert.ok(existsSync(sceneFile(entry.id)), `${entry.id} scene exists`);
    assert.ok(existsSync(src(`../../${entry.posterPath}`)), `${entry.posterPath} poster exists`);
  }

  assert.deepEqual(
    featuredGalleryFilms('en').map(f => f.id),
    ['camera-lens', 'double-pendulum', 'fourier-sketchbook', 'sideways-circle'],
  );
  assert.deepEqual(
    featuredGalleryFilms('zh').map(f => f.id),
    ['camera-lens', 'double-pendulum', 'fourier-sketchbook', 'sideways-circle'],
  );
});

test('all films, interactive labs, and small examples retain provenance-bound posters and controls', () => {
  const manifest = JSON.parse(readFileSync(src('../../content/preview-manifest.json'), 'utf8'));
  const ids = homeFilms('en').map(film => film.id);
  assert.deepEqual(homeFilms('zh').map(film => film.id), ids);
  assert.equal(new Set(ids).size, ids.length);
  assert.deepEqual(
    manifest.films.map(film => film.id).sort(),
    homeFilms('en').flatMap(f => (f.localized ? [f.id, f.id + '-zh-Hans'] : [f.id])).sort(),
  );
  for (const film of manifest.films) {
    assert.equal(
      film.fps,
      film.id.startsWith('wagon-wheel') ? '48/1' : film.id.startsWith('rain-umbrella') ? '30/1' : '24/1',
    );
    assert.ok(film.duration_seconds > film.poster_time_seconds);
  }

  const labs = microScenes('en');
  assert.equal(labs.length, 4);
  assert.equal(new Set(labs.map(scene => scene.id)).size, 4);
  for (const lab of labs) {
    const source = readFileSync(sceneFile(lab.id), 'utf8');
    assert.ok(existsSync(src(`../../content/posters/${lab.id}.webp`)));
    for (const control of lab.controls) {
      assert.match(source, new RegExp(`^let ${control.name} = `, 'm'), `${lab.id} defines ${control.name}`);
    }
  }

  const sketches = smallExamples('en');
  assert.equal(new Set(sketches.map(example => example.id)).size, 6);
  for (const {id, edit} of sketches) {
    const source = readFileSync(sceneFile(id), 'utf8');
    assert.ok(source.includes(edit), id + ' has an editable value');
    assert.ok(existsSync(src(`../../content/posters/mini-${id}.webp`)));
  }
});
