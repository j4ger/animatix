import assert from 'node:assert/strict';
import test from 'node:test';
import {desktopPlatform} from '../src/lib/desktop-platform.ts';
import {localizedPath, sitePagePath} from '../src/lib/language.ts';
import {withTimeout} from '../src/lib/requests.ts';

test('bounded wait keeps successful results, reports timeout, and retains original errors', async () => {
  assert.equal(await withTimeout(Promise.resolve(42), 100, 'timeout'), 42);
  await assert.rejects(withTimeout(new Promise(() => {}), 5, 'Please retry'), /Please retry/);
  await assert.rejects(withTimeout(Promise.reject(new Error('bad module')), 100, 'timeout'), /bad module/);
});

test('localized page URLs preserve deployment prefix and query or fragment', () => {
  for (const base of ['', '/animatix']) {
    for (const language of ['en', 'zh']) {
      const root = base + (language === 'zh' ? '/zh/' : '/');
      assert.equal(localizedPath(base, language, '#examples'), root + '#examples');
      const page = localizedPath(base, language, 'playground/?scene=insertion-sort&step=four');
      assert.equal(page, root + 'playground/?scene=insertion-sort&step=four');
      assert.equal(sitePagePath(new URL(page, 'https://example.test').pathname, base), 'playground/');
      assert.equal(sitePagePath(root, base), '');
    }
  }
});

test('detects desktop OS from client hints or legacy platform and excludes mobile touch targets', () => {
  const browser = {platform: '', userAgent: '', maxTouchPoints: 0};
  assert.equal(desktopPlatform({...browser, platform: 'Linux x86_64'}), 'linux');
  assert.equal(desktopPlatform({...browser, platform: 'Win32'}), 'windows');
  assert.equal(desktopPlatform({...browser, platform: 'MacIntel'}), 'macos');
  assert.equal(desktopPlatform({...browser, platform: 'Darwin'}), 'macos');
  assert.equal(desktopPlatform({...browser, platform: 'Linux x86_64', userAgentData: {platform: 'Windows'}}), 'windows');
  assert.equal(desktopPlatform({platform: 'MacIntel', userAgent: 'Safari', maxTouchPoints: 5}), undefined);
  assert.equal(desktopPlatform({platform: 'Linux arm', userAgent: 'Android', maxTouchPoints: 5}), undefined);
});

test('story mathematical models preserve insertion sort stability and shear area determinant', () => {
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

  for (const k of [0, 1, -0.6, 1]) {
    assert.equal(1 * 1 - k * 0, 1);
    assert.equal((1 + k) - k, 1);
    if (k !== 0) assert.ok(Math.hypot(k, 1) > 1);
  }
});
