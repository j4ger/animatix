import test from 'node:test';
import assert from 'node:assert/strict';
import {readFileSync,existsSync} from 'node:fs';
import {homeFilms, microScenes, smallExamples} from '../src/lib/home-films.ts';
import {techniques} from '../src/lib/techniques.ts';
const src = path=>new URL(path,import.meta.url);
test('all techniques have unique canonical source and a teaching intent',()=>{
 assert.equal(techniques.length,4);assert.equal(new Set(techniques.map(x=>x.id)).size,4);
 for(const t of techniques){assert.ok(t.goal&&t.explanation&&t.exercise&&t.rule);assert.ok(existsSync(src(`../../content/scenes/${t.file}.amx`)));}
});
test('the artifact publishes current content, not legacy sources or developer tools',()=>{
 const script=readFileSync(src('../../../web/tools/site/site-artifact.sh'),'utf8');
 assert.match(script,/entries=\(logo\.svg assets content\)/);
 assert.match(script,/cp -R web\/app\/dist\/\./);
 assert.doesNotMatch(script,/entries=\([^)]*\b(?:demos|tour|recipes|scenes|dev)\b/);
});
test('each curated work has a provenance-bound recording',()=>{
 const source=readFileSync(src('../src/lib/content.ts'),'utf8').split('export const lessons')[0];
 const ids=[...source.matchAll(/id: '([^']+)'/g)].map(m=>m[1]);
 const manifest=JSON.parse(readFileSync(src('../../content/preview-manifest.json'),'utf8'));
 assert.deepEqual(manifest.works.map(w=>w.id).sort(),ids.sort());
 for(const w of manifest.works){assert.equal(w.width,1280);assert.equal(w.height,720);assert.equal(w.fps,'24/1');}
});

test('the home curates one hero and six companions; all films retain fallback media', () => {
  const manifest = JSON.parse(readFileSync(src('../../content/preview-manifest.json'), 'utf8'));
  const ids = homeFilms('en').map(film => film.id);
  assert.deepEqual(homeFilms('zh').map(film => film.id), ids);
  assert.equal(new Set(ids).size, ids.length);
  assert.deepEqual(homeFilms('en').filter(f => f.featured).map(f => f.id), [
    'sideways-circle', 'wagon-wheel', 'rain-umbrella', 'three-shadows', 'torn-ticket', 'quiet-carriage', 'piston-stroke',
  ]);
  assert.deepEqual(manifest.films.map(film => film.id).sort(), homeFilms('en').flatMap(f => f.localized ? [f.id, f.id + '-zh-Hans'] : [f.id]).sort());
  for (const film of manifest.films) {
    assert.equal(film.fps, film.id.startsWith('wagon-wheel') ? '48/1' : (film.id.startsWith('rain-umbrella') || film.id.startsWith('sideways-circle')) ? '30/1' : '24/1');
    assert.ok(film.duration_seconds > film.poster_time_seconds);
  }
  const labs = microScenes('en');
  assert.equal(labs.length, 4);
  assert.equal(new Set(labs.map(scene => scene.id)).size, 4);
  for (const lab of labs) {
    const source = readFileSync(src(`../../content/scenes/${lab.id}.amx`), 'utf8');
    assert.ok(existsSync(src(`../../content/posters/${lab.id}.webp`)));
    for (const control of lab.controls) {
      assert.match(source, new RegExp(`^let ${control.name} = `, 'm'), `${lab.id} defines ${control.name}`);
    }
  }
  const sketches = smallExamples('en');
  assert.equal(new Set(sketches.map(example => example.id)).size, 6);
  for (const {id, edit} of sketches) {
    const source = readFileSync(src(`../../content/scenes/${id}.amx`), 'utf8');
    assert.ok(source.includes(edit), id + ' has an editable value');
    assert.ok(existsSync(src(`../../content/posters/mini-${id}.webp`)));
  }
});
