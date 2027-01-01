import assert from 'node:assert/strict';
import test from 'node:test';

const {
  initPlaygroundSliders,
  replaceTopLevelScalar,
  scanTopLevelScalars,
} = await import('../src/scripts/param-sliders.ts');

test('scanTopLevelScalars handles LF and CRLF sources and ignores nested bindings', () => {
  const lf = [
    'let speed = 1.5 // 0.5..4 step 0.25',
    'scene {',
    '  let inner = 99',
    '}',
    'let damping = -0.25',
  ].join('\n');
  const crlf = lf.replaceAll('\n', '\r\n');

  const expected = [
    {name: 'speed', value: 1.5, line: 1, comment: ' 0.5..4 step 0.25'},
    {name: 'damping', value: -0.25, line: 5, comment: ''},
  ];
  assert.deepEqual(scanTopLevelScalars(lf), expected);
  assert.deepEqual(scanTopLevelScalars(crlf), expected);
});

test('replaceTopLevelScalar preserves LF/CRLF line endings and comments', () => {
  const crlf = 'let speed = 1.5 // 0.5..4\r\nlet count = 3\r\n';
  const updated = replaceTopLevelScalar(crlf, 'speed', 2.75);
  assert.equal(updated, 'let speed = 2.75 // 0.5..4\r\nlet count = 3\r\n');
  assert.equal(replaceTopLevelScalar(crlf, 'missing', 1), null);
});

test('scanTopLevelScalars and replaceTopLevelScalar support unit suffixes such as deg', () => {
  const source = 'let cut = 0.5\nlet pitch = 24deg // 10..45 step 1\n';
  assert.deepEqual(scanTopLevelScalars(source), [
    {name: 'cut', value: 0.5, line: 1, comment: ''},
    {name: 'pitch', value: 24, line: 2, comment: ' 10..45 step 1'},
  ]);
  assert.equal(
    replaceTopLevelScalar(source, 'pitch', 32),
    'let cut = 0.5\nlet pitch = 32deg // 10..45 step 1\n',
  );
});

test('initPlaygroundSliders resyncs thumbs on scene-reset and clears pulse on scene switch', () => {
  function makeEmitter() {
    const listeners = new Map();
    return {
      addEventListener(type, fn) {
        const list = listeners.get(type) ?? [];
        list.push(fn);
        listeners.set(type, list);
      },
      dispatchEvent(ev) {
        for (const fn of listeners.get(ev.type) ?? []) fn(ev);
        return true;
      },
    };
  }

  function makeEl(tag) {
    const emitter = makeEmitter();
    return {
      tagName: tag.toUpperCase(),
      className: '',
      children: [],
      hidden: false,
      value: '',
      textContent: '',
      min: '',
      max: '',
      step: '',
      type: '',
      name: '',
      append(...nodes) { this.children.push(...nodes); },
      replaceChildren(...nodes) { this.children = [...nodes]; },
      ...emitter,
    };
  }

  const container = makeEl('div');
  const editor = makeEl('textarea');
  editor.value = 'let speed = 1.5\r\n';

  let pulsedCount = 0;
  const lineEl = {
    classList: {
      remove() {},
      add() { pulsedCount++; },
    },
    offsetWidth: 0,
  };

  const sample = {
    ...makeEmitter(),
    querySelector(sel) {
      if (sel === '[data-param-sliders]') return container;
      if (sel === 'textarea') return editor;
      if (sel.includes('data-line="1"')) return lineEl;
      return null;
    },
  };

  const prevWindow = globalThis.window;
  const prevDocument = globalThis.document;
  const prevRaf = globalThis.requestAnimationFrame;
  const prevCaf = globalThis.cancelAnimationFrame;

  const rafQueue = [];
  globalThis.window = {
    matchMedia: () => ({matches: false}),
    setTimeout: () => 1,
    clearTimeout: () => {},
  };
  globalThis.document = {createElement: makeEl};
  globalThis.requestAnimationFrame = fn => { rafQueue.push(fn); return rafQueue.length; };
  globalThis.cancelAnimationFrame = () => {};

  try {
    const sliders = initPlaygroundSliders(
      sample,
      {applyEditedSource: async () => {}},
      new Map(),
    );
    assert.ok(sliders);
    sliders.renderForScene('demo-a');

    const input = container.children[0].children[1];
    const output = container.children[0].children[0].children[1];
    assert.equal(input.value, '1.5');
    assert.equal(output.value, '1.5');

    // Simulate user dragging slider
    input.value = '2.5';
    input.dispatchEvent({type: 'input'});
    assert.equal(output.value, '2.5');
    assert.equal(pulsedCount, 1);

    // Simulate Reset restoring original source and firing scene-reset
    editor.value = 'let speed = 1.5\r\n';
    sample.dispatchEvent({type: 'scene-reset'});
    assert.equal(input.value, '1.5');
    assert.equal(output.value, '1.5');

    // Switch scene immediately: scene-controls must not trigger stale pulse
    sliders.renderForScene('demo-b');
    sample.dispatchEvent({type: 'scene-controls'});
    while (rafQueue.length) rafQueue.shift()();
    assert.equal(pulsedCount, 1);
  } finally {
    globalThis.window = prevWindow;
    globalThis.document = prevDocument;
    globalThis.requestAnimationFrame = prevRaf;
    globalThis.cancelAnimationFrame = prevCaf;
  }
});
