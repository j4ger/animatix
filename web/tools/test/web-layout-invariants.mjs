#!/usr/bin/env node
// Hermetic multi-viewport, fractional-DPI, and aspect-ratio layout invariant runner via zero-dep CDP.
import {spawn, execFileSync} from 'node:child_process';
import {existsSync, mkdtempSync, readFileSync, rmSync, statSync} from 'node:fs';
import net from 'node:net';
import {tmpdir} from 'node:os';
import {dirname, extname, join, normalize, resolve} from 'node:path';
import {fileURLToPath} from 'node:url';
import {Cdp, navigationCommitted, until} from './web-smoke-browser.mjs';
import {siteBase} from './web-smoke-contracts.mjs';

const ROOT = dirname(dirname(dirname(dirname(fileURLToPath(import.meta.url)))));
const SITE_ROOT = resolve(ROOT, process.env.ANIMATIX_LAYOUT_ROOT || 'web/app/dist');
const ORIGIN = 'https://amx.j4ger.dev';
const PREFIX = siteBase(process.env.SITE_BASE);

const MIME_TYPES = {
  '.html': 'text/html; charset=utf-8',
  '.css': 'text/css; charset=utf-8',
  '.js': 'text/javascript; charset=utf-8',
  '.mjs': 'text/javascript; charset=utf-8',
  '.json': 'application/json; charset=utf-8',
  '.svg': 'image/svg+xml',
  '.webp': 'image/webp',
  '.png': 'image/png',
  '.woff2': 'font/woff2',
  '.wasm': 'application/wasm',
  '.amx': 'text/plain; charset=utf-8',
};

const VIEWPORTS = [
  {name: 'mobile-narrow-320x568@2x', width: 320, height: 568, dpr: 2, mobile: true, coarse: true},
  {name: 'mobile-portrait-390x844@3x', width: 390, height: 844, dpr: 3, mobile: true, coarse: true},
  {name: 'mobile-landscape-844x390@2x', width: 844, height: 390, dpr: 2, mobile: true, coarse: true},
  {name: 'tablet-768x1024@2x', width: 768, height: 1024, dpr: 2, mobile: true, coarse: true},
  {name: 'laptop-1280x720@1.5x', width: 1280, height: 720, dpr: 1.5, mobile: false, coarse: false},
  {name: 'desktop-1440x900@1.25x', width: 1440, height: 900, dpr: 1.25, mobile: false, coarse: false},
  {name: 'ultrawide-2560x1440@2x', width: 2560, height: 1440, dpr: 2, mobile: false, coarse: false},
];

const ROUTES = [
  '/',
  '/zh/',
  '/playground/',
  '/zh/playground/',
  '/docs/',
  '/docs/quickstart/',
  '/docs/mcp/',
  '/docs/web-sdk/',
  '/docs/reference/',
  '/zh/docs/reference/',
  '/docs/catalog/',
  '/showcase/',
  '/zh/showcase/',
  '/comparisons/',
  '/comparisons/remotion-karaoke-captions/',
  '/journey/',
  '/zh/journey/',
  '/learn/make-something-move/',
];

function findChromium() {
  for (const envBin of [process.env.CHROMIUM_BIN, process.env.CHROME]) {
    if (envBin && existsSync(envBin)) return envBin;
  }
  for (const bin of ['chromium', 'chromium-browser', 'google-chrome', 'google-chrome-stable']) {
    try {
      const found = execFileSync('which', [bin], {encoding: 'utf8'}).trim();
      if (found) return found;
    } catch {
      // keep probing
    }
  }
  throw new Error('No Chromium binary found on PATH (set CHROMIUM_BIN)');
}

function freePort() {
  return new Promise((resolvePort, reject) => {
    const srv = net.createServer();
    srv.on('error', reject);
    srv.listen(0, '127.0.0.1', () => {
      const {port} = srv.address();
      srv.close(() => resolvePort(port));
    });
  });
}

function resolveLocalAsset(urlString) {
  let parsed;
  try {
    parsed = new URL(urlString);
  } catch {
    return null;
  }
  if (parsed.origin !== ORIGIN) return null;
  let urlPath = decodeURIComponent(parsed.pathname || '/');
  if (PREFIX && (urlPath === PREFIX || urlPath.startsWith(`${PREFIX}/`))) {
    urlPath = urlPath.slice(PREFIX.length) || '/';
  }
  const cleanRel = normalize(urlPath).replace(/^(\.\.(\/|\\|$))+/, '').replace(/^[/\\]+/, '');
  let candidate = join(SITE_ROOT, cleanRel);
  if (existsSync(candidate) && statSync(candidate).isDirectory()) {
    candidate = join(candidate, 'index.html');
  } else if (!existsSync(candidate) && existsSync(`${candidate}.html`)) {
    candidate = `${candidate}.html`;
  }
  if (!candidate.startsWith(SITE_ROOT) || !existsSync(candidate) || !statSync(candidate).isFile()) {
    return null;
  }
  return {
    mime: MIME_TYPES[extname(candidate).toLowerCase()] || 'application/octet-stream',
    body: readFileSync(candidate).toString('base64'),
  };
}

const INVARIANT_PROBE = `(() => {
  const issues = [];
  const vw = window.innerWidth;
  const vh = window.innerHeight;
  const clientW = document.documentElement.clientWidth;
  const docScrollW = document.documentElement.scrollWidth;
  if (docScrollW > clientW + 1 || docScrollW > vw + 1) {
    issues.push(\`horizontal-overflow: scrollWidth=\${docScrollW} > clientWidth=\${clientW} (innerWidth=\${vw})\`);
  }

  // 1. Full-bleed header/footer & shell inner alignment
  const header = document.querySelector('.site-header');
  const footer = document.querySelector('.project-footer');
  const headerInner = document.querySelector('.site-header-inner');
  const footerInner = document.querySelector('.footer-inner');
  const mainEl = document.querySelector('main#main, main#story');

  if (header) {
    const hr = header.getBoundingClientRect();
    if (Math.abs(hr.width - clientW) > 2) {
      issues.push(\`header-not-full-bleed: width=\${hr.width.toFixed(1)} vs clientWidth=\${clientW}\`);
    }
  }
  if (footer) {
    const fr = footer.getBoundingClientRect();
    if (Math.abs(fr.width - clientW) > 2) {
      issues.push(\`footer-not-full-bleed: width=\${fr.width.toFixed(1)} vs clientWidth=\${clientW}\`);
    }
  }
  if (headerInner && mainEl && footerInner) {
    const hi = headerInner.getBoundingClientRect();
    const mr = mainEl.getBoundingClientRect();
    const fi = footerInner.getBoundingClientRect();
    if (Math.abs(hi.left - mr.left) > 2 || Math.abs(hi.right - mr.right) > 2) {
      issues.push(\`header-main-edge-mismatch: header=[\${hi.left.toFixed(1)},\${hi.right.toFixed(1)}] main=[\${mr.left.toFixed(1)},\${mr.right.toFixed(1)}]\`);
    }
    if (Math.abs(fi.left - mr.left) > 2 || Math.abs(fi.right - mr.right) > 2) {
      issues.push(\`footer-main-edge-mismatch: footer=[\${fi.left.toFixed(1)},\${fi.right.toFixed(1)}] main=[\${mr.left.toFixed(1)},\${mr.right.toFixed(1)}]\`);
    }
  }

  // 2. Hero grid integrity (no orphaned cell or collapsed region)
  const heroGrid = document.querySelector('.swiss-hero-grid');
  if (heroGrid) {
    const top = heroGrid.querySelector('.swiss-hero-top')?.getBoundingClientRect();
    const right = heroGrid.querySelector('.swiss-hero-right')?.getBoundingClientRect();
    const foot = heroGrid.querySelector('.swiss-hero-foot')?.getBoundingClientRect();
    if (!top || !right || !foot || top.height < 40 || right.height < 100 || foot.height < 28) {
      issues.push('hero-region-collapsed');
    } else if ((vh <= 500 && vw >= 720) || vw > 1080) {
      if (Math.abs(top.left - foot.left) > 2 || Math.abs(top.width - foot.width) > 2) {
        issues.push(\`hero-2col-left-misaligned: top.w=\${top.width.toFixed(1)} foot.w=\${foot.width.toFixed(1)}\`);
      }
      if (right.left < top.right - 2) {
        issues.push(\`hero-2col-overlap: right.left=\${right.left.toFixed(1)} < top.right=\${top.right.toFixed(1)}\`);
      }
    }
  }

  // 3. Docs tables: zero forced horizontal overflow on tablet/desktop (>= 768px)
  if (vw >= 768) {
    for (const wrap of document.querySelectorAll('.docs-table-wrap')) {
      if (wrap.scrollWidth > wrap.clientWidth + 2) {
        issues.push(\`docs-table-overflow: scrollWidth=\${wrap.scrollWidth} > clientWidth=\${wrap.clientWidth}\`);
      }
    }
  }

  // 4. API Reference tabs: zero vertical overlap
  const apiTabs = [...document.querySelectorAll('.api-ref-tab')].filter(el => el.offsetParent !== null);
  for (let i = 0; i < apiTabs.length; i++) {
    for (let j = i + 1; j < apiTabs.length; j++) {
      const a = apiTabs[i].getBoundingClientRect();
      const b = apiTabs[j].getBoundingClientRect();
      const xOverlap = Math.min(a.right, b.right) - Math.max(a.left, b.left);
      const yOverlap = Math.min(a.bottom, b.bottom) - Math.max(a.top, b.top);
      if (xOverlap > 2 && yOverlap > 2) {
        issues.push(\`api-ref-tab-overlap: tab[\${i}] and tab[\${j}] overlap by \${xOverlap.toFixed(1)}x\${yOverlap.toFixed(1)}\`);
      }
    }
  }

  // 5. Playground workspace geometry, SourceEditor integer line-height & soft-wrap unclipped parity
  const workspace = document.querySelector('.sample[data-workspace]');
  if (workspace) {
    const shell = workspace.querySelector('.scene-shell')?.getBoundingClientRect();
    const minStageH = vh <= 500
      ? 150
      : Math.min(220, Math.floor((clientW - 40) * 9 / 16) - 4);
    if (!shell || shell.height < minStageH) {
      issues.push(\`playground-stage-crushed: height=\${shell ? shell.height.toFixed(1) : 0} < \${minStageH}\`);
    }
    const ta = workspace.querySelector('.source-editor textarea');
    const guide = workspace.querySelector('.source-editor .source-guide');
    if (ta && guide) {
      const taStyle = getComputedStyle(ta);
      const guideStyle = getComputedStyle(guide);
      const taLh = parseFloat(taStyle.lineHeight);
      const guideLh = parseFloat(guideStyle.lineHeight);
      if (Math.abs(taLh - guideLh) > 0.05) {
        issues.push(\`source-editor-lineheight-mismatch: ta=\${taLh} guide=\${guideLh}\`);
      }
      if (Math.abs(taLh - Math.round(taLh)) > 0.05) {
        issues.push(\`source-editor-fractional-lineheight: \${taLh}\`);
      }
      const taFs = parseFloat(taStyle.fontSize);
      const guideFs = parseFloat(guideStyle.fontSize);
      if (Math.abs(taFs - guideFs) > 0.05) {
        issues.push(\`source-editor-fontsize-mismatch: ta=\${taFs} guide=\${guideFs}\`);
      }
      const guideLine = guide.querySelector('.source-guide-line');
      if (guideLine) {
        const glStyle = getComputedStyle(guideLine);
        if (glStyle.overflowY === 'hidden' || glStyle.maxHeight !== 'none') {
          issues.push(\`source-guide-line-clipped: overflowY=\${glStyle.overflowY} maxHeight=\${glStyle.maxHeight}\`);
        }
      }
    }
  }

  // 6. Output bay header controls stay within header bounds
  for (const head of document.querySelectorAll('.swiss-output-head')) {
    const hr = head.getBoundingClientRect();
    const copy = head.querySelector('.swiss-mini-copy')?.getBoundingClientRect();
    if (copy && (copy.right > hr.right + 1.5 || copy.left < hr.left - 1.5)) {
      issues.push(\`output-bay-copy-clipped: copy.right=\${copy.right.toFixed(1)} head.right=\${hr.right.toFixed(1)}\`);
    }
  }

  // 7. Touch target floor on coarse pointers (44px token, >= 43px with subpixel rounding)
  if (matchMedia('(pointer: coarse)').matches) {
    const selectors = [
      '.site-nav a',
      '.site-preferences summary',
      '.footer-links a',
      '.api-ref-tab',
      '.api-ref-chip',
      '.catalog-tab',
      '.swiss-mini-copy',
      '.docs-copy-btn',
    ];
    for (const sel of selectors) {
      for (const el of document.querySelectorAll(sel)) {
        if (el.offsetParent === null) continue;
        const r = el.getBoundingClientRect();
        if (r.height > 0 && r.height < 43) {
          issues.push(\`coarse-touch-target-too-small: \${sel} height=\${r.height.toFixed(1)} < 44\`);
          break;
        }
      }
    }
  }

  // 8. CJK label discipline on :lang(zh) pages: zero uppercase or IBM Plex Mono leak onto Chinese UI labels
  if (document.documentElement.lang.startsWith('zh')) {
    const zhLabelSelectors = [
      '.eyebrow',
      '.swiss-mini-copy',
      '.docs-copy-btn',
      '.footer-links a',
      '.api-ref-stats-line',
      '.api-ref-tab > span:first-child',
      '.showcase-tag',
      '.docs-jump-nav a',
    ];
    for (const sel of zhLabelSelectors) {
      for (const el of document.querySelectorAll(sel)) {
        const text = (el.textContent || '').trim();
        if (!/[\u4e00-\u9fff]/.test(text)) continue;
        const cs = getComputedStyle(el);
        if (cs.textTransform === 'uppercase') {
          issues.push(\`zh-uppercase-leak: \${sel} ("\${text.slice(0, 12)}")\`);
          break;
        }
        if (/IBM Plex Mono/i.test(cs.fontFamily)) {
          issues.push(\`zh-mono-font-leak: \${sel} ("\${text.slice(0, 12)}") -> \${cs.fontFamily}\`);
          break;
        }
      }
    }
  }

  return issues;
})()`;

async function main() {
  if (!existsSync(join(SITE_ROOT, 'index.html'))) {
    throw new Error(`Built site not found at ${SITE_ROOT}; run 'npm --prefix web/app run build' first.`);
  }
  const chrome = findChromium();
  const debugPort = await freePort();
  const profileDir = mkdtempSync(join(tmpdir(), 'amx-layout-cdp-'));

  const browser = spawn(
    chrome,
    [
      '--headless=new',
      '--no-sandbox',
      '--no-proxy-server',
      '--disable-dev-shm-usage',
      '--disable-gpu',
      '--no-first-run',
      '--no-default-browser-check',
      '--disable-extensions',
      '--disable-background-networking',
      `--remote-debugging-port=${debugPort}`,
      `--user-data-dir=${profileDir}`,
      'about:blank',
    ],
    {stdio: 'ignore'},
  );

  let cdp;
  try {
    await until('CDP HTTP endpoint ready', async () => {
      try {
        const res = await fetch(`http://127.0.0.1:${debugPort}/json/version`, {signal: AbortSignal.timeout(1500)});
        return res.ok;
      } catch {
        return false;
      }
    }, 15000);

    const targetRes = await fetch(`http://127.0.0.1:${debugPort}/json/new?about:blank`, {
      method: 'PUT',
      signal: AbortSignal.timeout(5000),
    });
    if (!targetRes.ok) throw new Error(`Failed to open CDP tab: ${targetRes.status}`);
    const {webSocketDebuggerUrl} = await targetRes.json();

    cdp = new Cdp(webSocketDebuggerUrl);
    const assetCache = new Map();
    cdp.onEvent = event => {
      if (event.method !== 'Fetch.requestPaused') return;
      const {requestId, request} = event.params;
      let hit = assetCache.get(request.url);
      if (hit === undefined) {
        hit = resolveLocalAsset(request.url);
        assetCache.set(request.url, hit);
      }
      if (hit) {
        cdp.send('Fetch.fulfillRequest', {
          requestId,
          responseCode: 200,
          responseHeaders: [
            {name: 'content-type', value: hit.mime},
            {name: 'cache-control', value: 'no-store'},
          ],
          body: hit.body,
        }).catch(() => {});
      } else {
        cdp.send('Fetch.fulfillRequest', {
          requestId,
          responseCode: 404,
          responseHeaders: [{name: 'content-type', value: 'text/plain'}],
          body: '',
        }).catch(() => {});
      }
    };

    await cdp.open();
    await cdp.send('Page.enable');
    await cdp.send('Runtime.enable');
    await cdp.send('Fetch.enable', {patterns: [{urlPattern: '*'}]});

    const failures = [];
    let checks = 0;

    for (const vp of VIEWPORTS) {
      await cdp.send('Emulation.setDeviceMetricsOverride', {
        width: vp.width,
        height: vp.height,
        deviceScaleFactor: vp.dpr,
        mobile: vp.mobile,
      });
      await cdp.send('Emulation.setTouchEmulationEnabled', {
        enabled: vp.coarse,
        ...(vp.coarse ? {maxTouchPoints: 5} : {}),
      });

      for (const route of ROUTES) {
        const targetUrl = `${ORIGIN}${PREFIX}${route}`;
        await cdp.send('Page.navigate', {url: targetUrl});
        await navigationCommitted(cdp, targetUrl);
        await until('document.readyState complete', async () => {
          const state = await cdp.evaluate('document.readyState');
          return state === 'complete';
        }, 15000);
        await cdp.evaluate('new Promise(r => (document.fonts ? document.fonts.ready : Promise.resolve()).then(() => requestAnimationFrame(() => r(true))))');

        const routeIssues = await cdp.evaluate(INVARIANT_PROBE);
        checks += 1;
        if (Array.isArray(routeIssues) && routeIssues.length > 0) {
          for (const issue of routeIssues) {
            failures.push(`[${vp.name}] ${route} -> ${issue}`);
          }
        }
      }
    }

    if (failures.length > 0) {
      console.error(`layout-invariants FAILED (${failures.length} issue(s) across ${checks} route×viewport checks):`);
      for (const f of failures) console.error(`  - ${f}`);
      process.exitCode = 1;
    } else {
      console.log(`layout-invariants: ok (${checks} route×viewport checks across ${VIEWPORTS.length} DPI/aspect profiles, 0 violations)`);
    }
  } finally {
    cdp?.close();
    if (browser.exitCode === null) {
      await new Promise(resolveExit => {
        browser.once('exit', resolveExit);
        browser.kill('SIGKILL');
      });
    }
    rmSync(profileDir, {recursive: true, force: true});
  }
}

main().catch(err => {
  console.error(err);
  process.exit(1);
});
