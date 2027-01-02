import assert from 'node:assert/strict';
import {registerHooks} from 'node:module';
import test from 'node:test';
import {fileURLToPath} from 'node:url';
import {compileLabels} from '../fluent-labels.mjs';
import {playerStyles} from '../../embed/src/player/styles.js';

registerHooks({
  load(url, context, nextLoad) {
    if (!url.endsWith('.ftl')) return nextLoad(url, context);
    const labels = compileLabels(fileURLToPath(url));
    return {
      format: 'module',
      shortCircuit: true,
      source: 'export default ' + JSON.stringify(labels),
    };
  },
});

function installBrowserStubs() {
  globalThis.location ??= {search: '', href: 'http://localhost/'};
  globalThis.matchMedia ??= () => ({matches: false, addEventListener() {}, removeEventListener() {}});
  globalThis.addEventListener ??= () => {};
  globalThis.window ??= {matchMedia: globalThis.matchMedia, devicePixelRatio: 1, addEventListener() {}};
  globalThis.document ??= {addEventListener() {}, removeEventListener() {}, hidden: false};
  globalThis.HTMLElement ??= class {};
}

test('_displayGeometry uses Math.max for fit="cover" and Math.min for fit="contain" within raster caps', async () => {
  installBrowserStubs();
  const {budgetMethods} = await import('../../embed/src/player/budget.js');
  const {ASPECTS} = await import('../../embed/src/player/core.js');

  const host = Object.assign(Object.create(budgetMethods), {
    _deviceBox: {w: 960, h: 540},
    _fitMode: 'contain',
    _fit() {
      return this._fitMode;
    },
  });

  // 960x560 scene inside 960x540 16:9 box:
  // contain fits shorter axis (540 / 560), cover fills wider axis (960 / 960 = 1.0)
  const containScale = host._displayGeometry(960, 560);
  assert.ok(Math.abs(containScale - 540 / 560) < 1e-6);

  host._fitMode = 'cover';
  const coverScale = host._displayGeometry(960, 560);
  assert.equal(coverScale, 1);

  // Oversized 4K display box remains bounded by MAX_RASTER_PIXELS / MAX_SUPERSAMPLE
  host._deviceBox = {w: 7680, h: 4320};
  const cappedScale = host._displayGeometry(1280, 720);
  assert.ok(cappedScale <= 2.0);
  assert.ok(1280 * 720 * cappedScale * cappedScale <= 3686400 + 1);
  assert.equal(ASPECTS['16:10'], 16 / 10);
});

test('_mapPointerToScene accounts for cropped axis under fit="cover" vs letterboxed axis under fit="contain"', async () => {
  installBrowserStubs();
  const {inputMethods} = await import('../../embed/src/player/input.js');

  // 960x560 scene rendered inside a 960x540 (16:9) element:
  // Under fit="cover", scale = max(960/960, 540/560) = 1.0; top/bottom crop by 10px each (offsetY = -10).
  const host = Object.assign(Object.create(inputMethods), {
    _fitMode: 'cover',
    _fit() {
      return this._fitMode;
    },
    _player: {width: () => 960, height: () => 560},
    _canvas: {
      getBoundingClientRect: () => ({left: 0, top: 0, width: 960, height: 540}),
    },
  });

  const topEdgeCover = host._mapPointerToScene(480, 0);
  assert.ok(Math.abs(topEdgeCover.x - 480) < 1e-6);
  assert.ok(Math.abs(topEdgeCover.y - 10) < 1e-6);

  const centerCover = host._mapPointerToScene(480, 270);
  assert.ok(Math.abs(centerCover.x - 480) < 1e-6);
  assert.ok(Math.abs(centerCover.y - 280) < 1e-6);

  // Under fit="contain", scale = min(960/960, 540/560) = 540/560; top edge maps to y=0.
  host._fitMode = 'contain';
  const topEdgeContain = host._mapPointerToScene(480, 0);
  assert.ok(Math.abs(topEdgeContain.y - 0) < 1e-6);
});

test('_applyFit preserves loaded non-16:9 scene ratio on fit="cover" -> "contain" round-trip', async () => {
  installBrowserStubs();
  const {AmxPlayerBase} = await import('../../embed/src/player/base.js');

  const host = Object.assign(Object.create(AmxPlayerBase.prototype), {
    _attrs: new Map([['fit', 'cover']]),
    getAttribute(k) {
      return this._attrs.get(k) ?? null;
    },
    _player: {},
    _stage: {style: {aspectRatio: '960 / 560', position: '', inset: ''}},
    _canvas: {width: 960, height: 560, style: {objectFit: 'contain'}},
  });

  host._applyFit();
  assert.equal(host._stage.style.aspectRatio, '');
  assert.equal(host._canvas.style.objectFit, 'cover');

  host._attrs.set('fit', 'contain');
  host._applyFit();
  assert.equal(host._stage.style.aspectRatio, '960 / 560');
  assert.equal(host._canvas.style.objectFit, 'contain');
});

test('playerStyles includes :host(:fullscreen) constraint', () => {
  assert.match(playerStyles, /:host\(:fullscreen\)/);
});
