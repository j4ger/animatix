import test from 'node:test';
import assert from 'node:assert/strict';

test('insertion sort model counts comparisons and shifts while preserving equal-key order', () => {
  const a = [{v: 4, id: '4'}, {v: 2, id: '2a'}, {v: 5, id: '5'}, {v: 2, id: '2b'}, {v: 3, id: '3'}];
  let comparisons = 0;
  let shifts = 0;
  for (let i = 1; i < a.length; i++) {
    const key = a[i];
    let j = i - 1;
    while (j >= 0) {
      comparisons++;
      if (a[j].v <= key.v) break;
      a[j + 1] = a[j];
      j--;
      shifts++;
    }
    a[j + 1] = key;
  }
  assert.equal(comparisons, 8);
  assert.equal(shifts, 5);
  assert.deepEqual(a.map(x => x.id), ['2a', '2b', '3', '4', '5']);
});

test('horizontal shear preserves determinant (area) while lengthening non-zero sheared basis vectors', () => {
  for (const k of [0, 1, -0.6, 1]) {
    assert.equal(1 * 1 - k * 0, 1);
    assert.equal((1 + k) - k, 1);
    if (k !== 0) assert.ok(Math.hypot(k, 1) > 1);
  }
});
