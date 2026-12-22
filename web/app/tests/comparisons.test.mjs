import assert from 'node:assert/strict';
import {existsSync, readFileSync} from 'node:fs';
import test from 'node:test';

import {comparisonGroups, comparisons} from '../src/lib/comparisons.ts';

const examplesRoot = new URL('../../../examples/', import.meta.url);
const webRoot = new URL('../../', import.meta.url);
const manifest = JSON.parse(readFileSync(new URL('manifest.json', examplesRoot), 'utf8'));
const entryById = new Map(manifest.entries.map(entry => [entry.id, entry]));

test('comparisons covers all 11 manifest comparison entries with unique IDs and valid groups', () => {
  const manifestComparisons = manifest.entries
    .filter(entry => entry.kind === 'comparison')
    .map(entry => entry.id)
    .sort();

  const ids = comparisons.map(item => item.id);
  assert.equal(new Set(ids).size, ids.length, 'comparison IDs must be unique');
  assert.deepEqual([...ids].sort(), manifestComparisons);

  const groupedIds = comparisonGroups().flatMap(group => group.entries.map(entry => entry.id));
  assert.deepEqual(groupedIds, ids, 'comparisonGroups must partition comparisons cleanly');
});

test('every comparison entry has valid posters, bilingual copy, upstream links, and matching AMX source', () => {
  for (const item of comparisons) {
    const manifestEntry = entryById.get(item.id);
    assert.ok(manifestEntry, `${item.id} must exist in examples/manifest.json`);
    assert.equal(manifestEntry.public_scene, true, `${item.id} must be public_scene: true`);

    assert.ok(item.posterPath.endsWith('.webp'), `${item.id} posterPath must end with .webp`);
    const posterUrl = new URL(item.posterPath, webRoot);
    assert.ok(existsSync(posterUrl), `${item.id} poster missing: ${item.posterPath}`);

    const amxPath = new URL(manifestEntry.entry, examplesRoot);
    assert.ok(existsSync(amxPath), `${item.id} AMX source missing: ${manifestEntry.entry}`);
    const amxSource = readFileSync(amxPath, 'utf8');

    // Verify tryEdit.code is a verbatim substring of the actual AMX source
    assert.ok(
      amxSource.includes(item.tryEdit.code),
      `${item.id}: tryEdit.code (${JSON.stringify(item.tryEdit.code)}) not found verbatim in ${manifestEntry.entry}`,
    );

    // Verify canvas dimensions match config { canvas: (W, H) } when declared
    const canvasMatch = amxSource.match(/canvas\s*:\s*\(\s*(\d+)\s*,\s*(\d+)\s*\)/);
    if (canvasMatch) {
      assert.equal(item.width, Number(canvasMatch[1]), `${item.id} width mismatch`);
      assert.equal(item.height, Number(canvasMatch[2]), `${item.id} height mismatch`);
    }

    // Verify duration matches config { duration: D } when declared
    const durationMatch = amxSource.match(/duration\s*:\s*([0-9]+(?:\.[0-9]+)?)/);
    if (durationMatch) {
      assert.equal(item.duration, Number(durationMatch[1]), `${item.id} duration mismatch`);
    }

    // Verify upstream URL and code have no placeholder artifacts
    assert.match(item.upstreamUrl, /^https:\/\//, `${item.id} upstreamUrl must use https`);
    assert.ok(!item.upstreamCode.includes('[invalid URL]'), `${item.id} upstreamCode has [invalid URL]`);
    assert.ok(item.upstreamCode.trim().length > 20, `${item.id} upstreamCode must be non-empty`);

    // Verify EN and ZH bilingual copy completeness
    for (const field of [item.title, item.summary, item.upstreamCodeLabel, ...item.highlights]) {
      assert.ok(field.en.trim().length > 0, `${item.id} has empty EN text`);
      assert.ok(field.zh.trim().length > 0, `${item.id} has empty ZH text`);
    }
    assert.ok(item.tryEdit.en.trim().length > 0, `${item.id} tryEdit.en empty`);
    assert.ok(item.tryEdit.zh.trim().length > 0, `${item.id} tryEdit.zh empty`);
  }
});
