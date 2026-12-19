import test from 'node:test';
import assert from 'node:assert/strict';
import {existsSync, readFileSync} from 'node:fs';
import {catalogCategories, catalogSpecimens} from '../src/lib/catalog.ts';

const catalogDir = new URL('../../../examples/reference/', import.meta.url);

test('catalog defines 16 unique specimens balanced 4 per category', () => {
  assert.equal(catalogCategories.length, 4);
  assert.equal(catalogSpecimens.length, 16);

  const ids = new Set(catalogSpecimens.map(item => item.id));
  const files = new Set(catalogSpecimens.map(item => item.file));
  assert.equal(ids.size, 16, 'specimen IDs must be unique');
  assert.equal(files.size, 16, 'specimen filenames must be unique');

  const categoryIds = new Set(catalogCategories.map(cat => cat.id));
  for (const cat of catalogCategories) {
    assert.ok(cat.label.en.trim().length > 0, `${cat.id} needs EN label`);
    assert.ok(cat.label.zh.trim().length > 0, `${cat.id} needs ZH label`);
    const count = catalogSpecimens.filter(item => item.category === cat.id).length;
    assert.equal(count, 4, `category ${cat.id} should contain 4 specimens`);
  }
  for (const item of catalogSpecimens) {
    assert.ok(categoryIds.has(item.category), `unknown category ${item.category}`);
  }
});

test('catalog copy is complete in EN and ZH without interrogative punctuation', () => {
  for (const item of catalogSpecimens) {
    for (const [field, value] of [
      ['title.en', item.title.en],
      ['title.zh', item.title.zh],
      ['description.en', item.description.en],
      ['description.zh', item.description.zh],
      ['syntax', item.syntax],
    ]) {
      assert.ok(value.trim().length > 0, `${item.id}.${field} must be non-empty`);
      assert.doesNotMatch(value, /[?？]/, `${item.id}.${field} must not use interrogative punctuation`);
    }
  }
});

test('every catalog AMX file exists and is concise, self-contained, and well-formed', () => {
  for (const item of catalogSpecimens) {
    assert.match(item.file, /^[a-z0-9-]+\.amx$/, `${item.file} must be kebab-case .amx`);
    const fileUrl = new URL(item.file, catalogDir);
    assert.ok(existsSync(fileUrl), `missing catalog file: ${item.file}`);

    const source = readFileSync(fileUrl, 'utf8').trimEnd();
    const lines = source.split('\n');
    assert.ok(lines.length >= 5 && lines.length <= 12, `${item.file} has ${lines.length} lines (expected 5–12)`);
    assert.match(lines[0], /^config\s*\{.*canvas:\s*\(800,\s*450\)/, `${item.file} must start with 800x450 config`);
    assert.match(source, /^#0s$/m, `${item.file} must declare a #0s keyframe`);
    assert.doesNotMatch(source, /^\s*import\s+/m, `${item.file} must not rely on external imports`);
    assert.doesNotMatch(source, /https?:\/\//i, `${item.file} must not reference external URLs`);
  }
});
