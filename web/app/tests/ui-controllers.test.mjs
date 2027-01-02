import './ts-loader-helper.mjs';
import assert from 'node:assert/strict';
import {readFileSync} from 'node:fs';
import test from 'node:test';

// Minimal zero-dependency DOM fake sufficient for controller state-machine tests.
class FakeClassList {
  #set = new Set();
  add(...names) { for (const n of names) if (n) this.#set.add(n); }
  remove(...names) { for (const n of names) this.#set.delete(n); }
  contains(name) { return this.#set.has(name); }
  toggle(name, force) {
    const on = force !== undefined ? Boolean(force) : !this.#set.has(name);
    if (on) this.#set.add(name);
    else this.#set.delete(name);
    return on;
  }
}

function camelToDash(key) {
  return key.replace(/[A-Z]/g, m => `-${m.toLowerCase()}`);
}

class FakeElement extends EventTarget {
  constructor(tagName = 'div', attrs = {}) {
    super();
    this.tagName = tagName.toUpperCase();
    this.classList = new FakeClassList();
    this.style = {};
    this.children = [];
    this.parentElement = null;
    this.textContent = '';
    this.value = '';
    this.href = '';
    this.src = '';
    this.id = '';
    this.tabIndex = 0;
    this.offsetWidth = 100;
    this.#attrs = new Map();
    this._rect = {left: 0, top: 0, width: 200, height: 100};
    this.dataset = new Proxy({}, {
      get: (_, prop) => {
        if (typeof prop !== 'string') return undefined;
        return this.#attrs.get(`data-${camelToDash(prop)}`);
      },
      set: (_, prop, val) => {
        if (typeof prop === 'string') {
          this.#attrs.set(`data-${camelToDash(prop)}`, String(val));
        }
        return true;
      },
      deleteProperty: (_, prop) => {
        if (typeof prop === 'string') {
          this.#attrs.delete(`data-${camelToDash(prop)}`);
        }
        return true;
      },
    });
    for (const [k, v] of Object.entries(attrs)) {
      if (k === 'class') {
        for (const cls of String(v).split(/\s+/)) this.classList.add(cls);
      } else if (k === 'text') {
        this.textContent = String(v);
      } else if (k === 'id') {
        this.id = String(v);
        this.#attrs.set('id', String(v));
      } else if (k === 'hidden') {
        this.hidden = Boolean(v);
      } else {
        this.setAttribute(k, String(v));
      }
    }
  }
  #attrs;
  get hidden() { return this.#attrs.has('hidden'); }
  set hidden(val) {
    if (val) this.#attrs.set('hidden', '');
    else this.#attrs.delete('hidden');
  }
  setAttribute(name, value) {
    if (name === 'id') this.id = String(value);
    this.#attrs.set(name, String(value));
  }
  getAttribute(name) {
    return this.#attrs.has(name) ? this.#attrs.get(name) : null;
  }
  hasAttribute(name) {
    return this.#attrs.has(name);
  }
  removeAttribute(name) {
    this.#attrs.delete(name);
  }
  append(...nodes) {
    for (const node of nodes) {
      if (node instanceof FakeElement) {
        node.remove();
        node.parentElement = this;
        this.children.push(node);
      }
    }
  }
  remove() {
    if (!this.parentElement) return;
    const idx = this.parentElement.children.indexOf(this);
    if (idx >= 0) this.parentElement.children.splice(idx, 1);
    this.parentElement = null;
  }
  focus() { this._focused = true; }
  select() {}
  getBoundingClientRect() { return this._rect; }
  matches(selector) {
    // Supports compound tag / .class / [attr] / [attr="val"] / :not([hidden]) selectors used by controllers.
    let rest = selector.trim();
    if (rest.includes(':not([hidden])')) {
      if (this.hidden) return false;
      rest = rest.replaceAll(':not([hidden])', '');
    }
    const attrPattern = /\[([a-zA-Z0-9_-]+)(?:=(?:"([^"]*)"|'([^']*)'|([^\]]+)))?\]/g;
    for (const m of rest.matchAll(attrPattern)) {
      const attr = m[1];
      const expected = m[2] ?? m[3] ?? m[4];
      if (!this.hasAttribute(attr)) return false;
      if (expected !== undefined && this.getAttribute(attr) !== expected) return false;
    }
    rest = rest.replace(attrPattern, '');
    const classMatches = [...rest.matchAll(/\.([a-zA-Z0-9_-]+)/g)].map(m => m[1]);
    for (const cls of classMatches) {
      if (!this.classList.contains(cls)) return false;
    }
    rest = rest.replace(/\.[a-zA-Z0-9_-]+/g, '').trim();
    if (rest && rest !== '*' && rest.toUpperCase() !== this.tagName) return false;
    return true;
  }
  closest(selector) {
    let cur = this;
    while (cur) {
      if (cur.matches(selector)) return cur;
      cur = cur.parentElement;
    }
    return null;
  }
  querySelectorAll(selector) {
    const groups = selector.split(',').map(s => s.trim()).filter(Boolean);
    const results = [];
    const matchChain = (el, chain) => {
      if (!el.matches(chain[chain.length - 1])) return false;
      let ancestor = el.parentElement;
      for (let i = chain.length - 2; i >= 0; i--) {
        while (ancestor && !ancestor.matches(chain[i])) ancestor = ancestor.parentElement;
        if (!ancestor) return false;
        ancestor = ancestor.parentElement;
      }
      return true;
    };
    const chains = groups.map(g => g.split(/\s+/).filter(Boolean));
    const walk = node => {
      for (const child of node.children) {
        if (chains.some(chain => matchChain(child, chain))) results.push(child);
        walk(child);
      }
    };
    walk(this);
    return results;
  }
  querySelector(selector) {
    return this.querySelectorAll(selector)[0] ?? null;
  }
  click() {
    const ev = new Event('click', {bubbles: true, cancelable: true});
    this.dispatchEvent(ev);
    return ev;
  }
}

function withDomGlobals(overrides, fn) {
  const keys = [
    'window', 'document', 'navigator', 'location', 'history',
    'matchMedia', 'IntersectionObserver', 'requestAnimationFrame', 'cancelAnimationFrame',
  ];
  const saved = new Map(keys.map(k => [k, Object.getOwnPropertyDescriptor(globalThis, k)]));

  const body = new FakeElement('body');
  const docEl = new FakeElement('html');
  docEl.lang = overrides.lang ?? 'en';
  const uiCatalog = new FakeElement('script', {id: 'animatix-ui', text: JSON.stringify({locale: 'en', messages: {}, runtime: '', fallback: ''})});
  const rootTree = overrides.root ?? new FakeElement('div');
  body.append(uiCatalog, rootTree);

  let lastObserver = null;
  class FakeIntersectionObserver {
    constructor(cb) { this.cb = cb; lastObserver = this; }
    observe(target) { this.target = target; }
    disconnect() {}
    trigger(isIntersecting) { this.cb([{isIntersecting, target: this.target}]); }
  }

  let rafSeq = 1;
  const rafQueue = new Map();
  const requestAnimationFrame = cb => { const id = rafSeq++; rafQueue.set(id, cb); return id; };
  const cancelAnimationFrame = id => { rafQueue.delete(id); };
  const flushRaf = () => {
    const pending = [...rafQueue.entries()];
    rafQueue.clear();
    for (const [, cb] of pending) cb(0);
  };

  const doc = {
    documentElement: docEl,
    body,
    hidden: false,
    createElement: tag => new FakeElement(tag),
    getElementById: id => body.querySelectorAll('*').find(el => el.id === id) ?? null,
    querySelector: sel => body.querySelector(sel),
    querySelectorAll: sel => body.querySelectorAll(sel),
    execCommand: overrides.execCommand ?? (() => false),
    addEventListener() {},
    removeEventListener() {},
  };

  const locUrl = new URL(overrides.url ?? 'https://amx.j4ger.dev/');
  const loc = {
    get href() { return locUrl.href; },
    get pathname() { return locUrl.pathname; },
    get search() { return locUrl.search; },
    get hash() { return locUrl.hash; },
  };
  const replacedUrls = [];
  const hist = {
    replaceState(_state, _title, nextUrl) {
      const resolved = new URL(nextUrl, locUrl.origin);
      locUrl.pathname = resolved.pathname;
      locUrl.search = resolved.search;
      locUrl.hash = resolved.hash;
      replacedUrls.push(`${locUrl.pathname}${locUrl.search}${locUrl.hash}`);
    },
  };
  const matchMedia = () => ({matches: Boolean(overrides.reducedMotion)});
  const activeTimers = new Set();
  const win = {
    scrollY: overrides.scrollY ?? 120,
    matchMedia,
    setTimeout(fn, ms, ...args) {
      const id = globalThis.setTimeout((...a) => {
        activeTimers.delete(id);
        fn(...a);
      }, ms, ...args);
      activeTimers.add(id);
      return id;
    },
    clearTimeout(id) {
      activeTimers.delete(id);
      globalThis.clearTimeout(id);
    },
    addEventListener() {},
    removeEventListener() {},
  };
  if (overrides.pointerEvents !== false) win.PointerEvent = Event;

  const env = {
    window: win,
    document: doc,
    navigator: overrides.navigator ?? {clipboard: undefined, platform: 'Linux x86_64', userAgent: '', maxTouchPoints: 0},
    location: loc,
    history: hist,
    matchMedia,
    IntersectionObserver: FakeIntersectionObserver,
    requestAnimationFrame,
    cancelAnimationFrame,
  };
  for (const [k, v] of Object.entries(env)) {
    Object.defineProperty(globalThis, k, {value: v, configurable: true, writable: true});
  }

  return Promise.resolve()
    .then(() => fn({doc, win, getObserver: () => lastObserver, flushRaf, replacedUrls}))
    .finally(() => {
      for (const id of activeTimers) globalThis.clearTimeout(id);
      activeTimers.clear();
      for (const [k, desc] of saved.entries()) {
        if (desc) Object.defineProperty(globalThis, k, desc);
        else delete globalThis[k];
      }
    });
}

test('CSS copy & preview state selectors match script DOM attribute contracts', () => {
  const catalogCss = readFileSync(new URL('../src/styles/catalog/stage-and-inspector.css', import.meta.url), 'utf8');
  const codeBlockCss = readFileSync(new URL('../src/styles/code-block.css', import.meta.url), 'utf8');
  const homeBaseCss = readFileSync(new URL('../src/styles/home/base.css', import.meta.url), 'utf8');
  const showcaseCss = readFileSync(new URL('../src/styles/showcase.css', import.meta.url), 'utf8');

  assert.doesNotMatch(catalogCss, /\[data-copied=['"]true['"]\]/, 'catalog must use presence [data-copied], not ="true"');
  assert.match(catalogCss, /\.catalog-btn\[data-copied\]/);
  assert.match(catalogCss, /\.catalog-btn\[data-copy-error\]/);
  assert.match(codeBlockCss, /\.docs-copy-btn\[data-copied\]/);
  assert.match(codeBlockCss, /\.docs-copy-btn\[data-copy-error\]/);
  assert.match(homeBaseCss, /\.swiss-mini-copy\[data-copied\]/);
  assert.match(homeBaseCss, /\.swiss-mini-copy\[data-copy-error\]/);
  assert.match(showcaseCss, /\.showcase-card\.is-previewing\s+\.showcase-thumb\s+img/);
});

test('editorial-spreads updates progress via scaleX across both playback ticks and scrubAtClientX', async () => {
  const root = new FakeElement('section', {'data-swiss-index': ''});
  const tablist = new FakeElement('div', {class: 'swiss-table-body', role: 'tablist'});
  const row1 = new FakeElement('button', {
    class: 'is-active',
    role: 'tab',
    'data-index-row': '',
    'data-source': '/scenes/one.amx',
    'data-title': 'One',
    'data-desc': 'First spread',
    'data-href': '/films/one/',
    'data-cta': 'Open One',
    'data-poster': '/posters/one.webp',
  });
  const row2 = new FakeElement('button', {
    role: 'tab',
    'data-index-row': '',
    'data-source': '/scenes/two.amx',
    'data-title': 'Two',
    'data-desc': 'Second spread',
    'data-href': '/films/two/',
    'data-cta': 'Open Two',
    'data-poster': '/posters/two.webp',
  });
  tablist.append(row1, row2);

  const mediaBox = new FakeElement('a', {'data-stage-link': ''});
  mediaBox._rect = {left: 100, top: 0, width: 400, height: 225};
  const poster = new FakeElement('img', {'data-stage-poster': ''});
  const mount = new FakeElement('div', {'data-stage-mount': '', 'data-module': '/runtime/amx-player.js'});
  const scrubFill = new FakeElement('div', {'data-scrub-fill': ''});
  const titleEl = new FakeElement('h3', {'data-stage-title': ''});
  mediaBox.append(poster, mount, scrubFill);
  root.append(tablist, mediaBox, titleEl);

  const seeks = [];
  let playing = false;
  const fakePreview = {
    player: new FakeElement('amx-player'),
    loadedSrc: null,
    time: 5,
    duration: 20,
    play() { playing = true; },
    pause() { playing = false; },
    seek(t) { seeks.push(t); this.time = t; },
    hide() {},
    fetchSource: async () => '',
    async load(_container, opts) {
      this.loadedSrc = opts.src;
      return true;
    },
  };

  await withDomGlobals({root, scrollY: 200}, async ({doc, getObserver, flushRaf}) => {
    const {initEditorialSpreads} = await import('../src/scripts/editorial-spreads.ts');
    initEditorialSpreads(doc, () => fakePreview);

    getObserver().trigger(true);
    await new Promise(r => setTimeout(r, 0));

    assert.equal(mount.classList.contains('is-ready'), true);
    assert.equal(playing, true);
    assert.equal(scrubFill.style.transform, 'scaleX(0)');

    // Playback RAF tick writes scaleX, never width.
    fakePreview.time = 5;
    flushRaf();
    assert.equal(scrubFill.style.transform, 'scaleX(0.2500)');
    assert.equal(scrubFill.style.width, undefined);

    // Mouse scrub at 65% across mediaBox (100 + 400 * 0.65 = 360) must update scaleX & seek!
    const moveEv = Object.assign(new Event('pointermove'), {pointerType: 'mouse', clientX: 360});
    mediaBox.dispatchEvent(moveEv);
    assert.equal(playing, false);
    assert.deepEqual(seeks, [13]);
    assert.equal(scrubFill.style.transform, 'scaleX(0.6500)');
    assert.equal(scrubFill.style.width, undefined);

    // Leaving scrub resumes playback cleanly.
    mediaBox.dispatchEvent(new Event('pointerleave'));
    assert.equal(playing, true);

    // Activating row 2 updates metadata and resets scrubFill to scaleX(0).
    row2.dispatchEvent(new Event('mouseenter'));
    assert.equal(titleEl.textContent, 'Two');
    assert.equal(row2.getAttribute('aria-selected'), 'true');
    assert.equal(scrubFill.style.transform, 'scaleX(0)');
  });
});

test('ui-controls and code-block set presence data-copied and data-copy-error attributes cleanly', async () => {
  const root = new FakeElement('div');
  const catalogBtn = new FakeElement('button', {
    class: 'catalog-btn',
    text: 'Copy',
    'data-copied-label': 'Copied!',
    'data-copy-error-label': 'Failed!',
  });
  const snippet = new FakeElement('div', {class: 'docs-snippet'});
  const code = new FakeElement('code', {text: 'box: Rect((20, 20))'});
  const status = new FakeElement('span', {'data-copy-status': ''});
  const docsBtn = new FakeElement('button', {
    class: 'docs-copy-btn',
    'data-docs-copy': '',
    text: 'Copy',
    'data-copied-label': 'Copied',
    'data-copy-error-label': 'Copy failed',
  });
  snippet.append(code, status, docsBtn);
  root.append(catalogBtn, snippet);

  let shouldFail = false;
  const fakeNav = {
    clipboard: {
      writeText: async () => {
        if (shouldFail) throw new Error('denied');
      },
    },
  };

  await withDomGlobals({root, navigator: fakeNav}, async ({doc}) => {
    const {bindCopyButton} = await import('../src/scripts/ui-controls.ts');
    const {initCodeBlocks} = await import('../src/scripts/code-block.ts');

    bindCopyButton(catalogBtn, () => 'circle: Circle(10)', {resetMs: 5000});
    initCodeBlocks(doc);

    catalogBtn.click();
    docsBtn.click();
    await new Promise(r => setTimeout(r, 0));

    assert.equal(catalogBtn.getAttribute('data-copied'), '');
    assert.equal(catalogBtn.hasAttribute('data-copy-error'), false);
    assert.equal(docsBtn.getAttribute('data-copied'), '');
    assert.equal(status.textContent, 'Copied');

    // Now force clipboard + execCommand failure and verify data-copy-error presence attribute.
    shouldFail = true;
    catalogBtn.click();
    docsBtn.click();
    await new Promise(r => setTimeout(r, 0));

    assert.equal(catalogBtn.getAttribute('data-copy-error'), '');
    assert.equal(catalogBtn.hasAttribute('data-copied'), false);
    assert.equal(catalogBtn.textContent, 'Failed!');
    assert.equal(docsBtn.getAttribute('data-copy-error'), '');
    assert.equal(docsBtn.hasAttribute('data-copied'), false);
    assert.equal(status.textContent, 'Copy failed');
  });
});

test('showcase-preview defers is-previewing until load resolves so posters never flash blank', async () => {
  const page = new FakeElement('main', {class: 'showcase-page', 'data-player-module': '/runtime/amx-player.js'});
  const card = new FakeElement('article', {
    class: 'showcase-card',
    'data-preview-source': '/content/scenes/demo.amx',
    'data-preview-title': 'Demo',
  });
  const thumb = new FakeElement('div', {class: 'showcase-thumb'});
  card.append(thumb);
  page.append(card);

  let resolveLoad;
  let notifyLoadStarted;
  const loadStarted = new Promise(r => { notifyLoadStarted = r; });
  const fakePreview = {
    player: new FakeElement('amx-player'),
    time: 0,
    duration: 10,
    hide() {},
    fetchSource: async () => 'box: Rect((10, 10))',
    load: () => new Promise(r => { resolveLoad = r; notifyLoadStarted(); }),
  };

  await withDomGlobals({root: page}, async ({doc}) => {
    const {initShowcasePreview} = await import('../src/scripts/showcase-preview.ts');
    initShowcasePreview(doc, () => fakePreview);

    card.dispatchEvent(Object.assign(new Event('pointerenter'), {pointerType: 'mouse'}));
    await loadStarted;

    // While Wasm player load is still pending, is-previewing MUST NOT be active yet!
    assert.equal(card.classList.contains('is-previewing'), false);

    resolveLoad(true);
    await new Promise(r => setTimeout(r, 0));
    assert.equal(card.classList.contains('is-previewing'), true);
    assert.equal(fakePreview.player.classList.contains('is-ready'), true);

    card.dispatchEvent(new Event('pointerleave'));
    assert.equal(card.classList.contains('is-previewing'), false);
  });
});

test('api-reference-browser hydrates URL params, filters items/property groups, and syncs history', async () => {
  const browser = new FakeElement('section', {'data-api-browser': ''});
  const tabActors = new FakeElement('button', {'data-api-tab': 'actors', class: 'is-active'});
  const tabProps = new FakeElement('button', {'data-api-tab': 'properties'});
  const chipsProps = new FakeElement('div', {'data-api-chips': 'properties'});
  const chipAll = new FakeElement('button', {'data-api-chip': 'all', class: 'is-active'});
  const chipMotion = new FakeElement('button', {'data-api-chip': 'motion'});
  chipsProps.append(chipAll, chipMotion);

  const search = new FakeElement('input', {'data-api-search': ''});
  const count = new FakeElement('span', {'data-api-match-count': '', 'data-match-template': '{visible} of {total}'});
  const empty = new FakeElement('div', {'data-api-empty': '', hidden: true});
  const clear = new FakeElement('button', {'data-api-clear': ''});

  const panelActors = new FakeElement('div', {'data-api-panel': 'actors'});
  const panelProps = new FakeElement('div', {'data-api-panel': 'properties', hidden: true});
  const groupMotion = new FakeElement('section', {'data-api-prop-group': ''});
  const rowRotate = new FakeElement('tr', {
    'data-api-item': 'properties',
    'data-api-category': 'motion',
    'data-api-search-text': 'rotate angle radians',
  });
  groupMotion.append(rowRotate);
  const groupPaint = new FakeElement('section', {'data-api-prop-group': ''});
  const rowOpacity = new FakeElement('tr', {
    'data-api-item': 'properties',
    'data-api-category': 'paint',
    'data-api-search-text': 'opacity alpha',
  });
  groupPaint.append(rowOpacity);
  panelProps.append(groupMotion, groupPaint);
  browser.append(tabActors, tabProps, chipsProps, search, count, empty, clear, panelActors, panelProps);

  await withDomGlobals(
    {root: browser, url: 'https://amx.j4ger.dev/docs/reference/?tab=properties&cat=motion'},
    async ({doc, replacedUrls}) => {
      const {initApiReferenceBrowser} = await import('../src/scripts/api-reference-browser.ts');
      initApiReferenceBrowser(doc);

      assert.equal(panelProps.hidden, false);
      assert.equal(rowRotate.hidden, false);
      assert.equal(rowOpacity.hidden, true);
      assert.equal(groupPaint.hidden, true);
      assert.equal(count.textContent, '1 of 2');

      clear.click();
      assert.equal(rowOpacity.hidden, false);
      assert.equal(groupPaint.hidden, false);
      assert.equal(count.textContent, '');
      assert.equal(replacedUrls.at(-1), '/docs/reference/?tab=properties');
    },
  );
});

test('install-panel selects detected OS and switches platform panels cleanly', async () => {
  const install = new FakeElement('div', {'data-install': ''});
  const tablist = new FakeElement('div', {role: 'tablist'});
  const tabCli = new FakeElement('button', {role: 'tab', 'aria-controls': 'panel-cli'});
  const tabAgent = new FakeElement('button', {role: 'tab', 'aria-controls': 'panel-agent'});
  tablist.append(tabCli, tabAgent);
  const panelCli = new FakeElement('div', {role: 'tabpanel', id: 'panel-cli'});
  const panelAgent = new FakeElement('div', {role: 'tabpanel', id: 'panel-agent', hidden: true});
  const btnUnix = new FakeElement('button', {'data-os-switch': 'unix'});
  const btnWin = new FakeElement('button', {'data-os-switch': 'windows'});
  const osUnix = new FakeElement('div', {'data-platform-panel': 'unix'});
  const osWin = new FakeElement('div', {'data-platform-panel': 'windows'});
  install.append(tablist, panelCli, panelAgent, btnUnix, btnWin, osUnix, osWin);

  const winNav = {platform: 'Win32', userAgent: '', maxTouchPoints: 0};
  await withDomGlobals({root: install, navigator: winNav}, async ({doc}) => {
    const {initInstallPanel} = await import('../src/scripts/install-panel.ts');
    initInstallPanel(doc, winNav);

    assert.equal(osWin.hidden, false);
    assert.equal(osUnix.hidden, true);
    assert.equal(btnWin.getAttribute('aria-pressed'), 'true');

    btnUnix.click();
    assert.equal(osUnix.hidden, false);
    assert.equal(osWin.hidden, true);

    tabAgent.click();
    assert.equal(panelAgent.hidden, false);
    assert.equal(panelCli.hidden, true);
  });
});

test('comparisons-preview passes contain fit for portrait cards and toggles is-previewing on load', async () => {
  const page = new FakeElement('main', {class: 'compare-page', 'data-player-module': '/runtime/amx-player.js'});
  const card = new FakeElement('article', {
    class: 'compare-card',
    'data-preview-source': '/content/scenes/portrait.amx',
    'data-preview-aspect': '9:16',
    'data-preview-title': 'Portrait',
  });
  const thumb = new FakeElement('div', {class: 'compare-thumb compare-thumb-portrait'});
  card.append(thumb);
  page.append(card);

  let loadOpts = null;
  let notifyLoaded;
  const loadedDone = new Promise(r => { notifyLoaded = r; });
  const fakePreview = {
    player: new FakeElement('amx-player'),
    hide() {},
    async load(_container, opts) {
      loadOpts = opts;
      queueMicrotask(notifyLoaded);
      return true;
    },
  };

  await withDomGlobals({root: page}, async ({doc}) => {
    const {initComparisonsPreview} = await import('../src/scripts/comparisons-preview.ts');
    initComparisonsPreview(doc, () => fakePreview);

    card.dispatchEvent(Object.assign(new Event('pointerenter'), {pointerType: 'mouse'}));
    await loadedDone;
    await new Promise(r => setTimeout(r, 0));

    assert.equal(loadOpts?.fit, 'contain');
    assert.equal(card.classList.contains('is-previewing'), true);
    card.dispatchEvent(new Event('pointerleave'));
    assert.equal(card.classList.contains('is-previewing'), false);
  });
});
