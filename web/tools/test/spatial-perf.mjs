// Manual same-browser comparison of two wasm-bindgen web packages (amx.js/amx_bg.wasm).
import assert from 'node:assert/strict';
import { spawn } from 'node:child_process';
import { createHash } from 'node:crypto';
import { createServer } from 'node:http';
import { readFile, mkdtemp, rm } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import { join, resolve } from 'node:path';
import { once } from 'node:events';
import { Cdp } from './cdp-client.mjs';
import { until } from './web-smoke-browser.mjs';

const dirs = process.argv.slice(2);
assert(dirs.length === 1 || dirs.length === 2, 'Usage: node spatial-perf.mjs BASE_PACKAGE [CANDIDATE_PACKAGE]');
const builds = await Promise.all(dirs.map(async dir => {
  const wasm = await readFile(join(dir, 'amx_bg.wasm'));
  return { dir: resolve(dir), wasm, js: await readFile(join(dir, 'amx.js')),
    sha256: createHash('sha256').update(wasm).digest('hex') };
}));
const lamp = await readFile(new URL('../../content/scenes/space3d.amx', import.meta.url), 'utf8');
const helix = await readFile(new URL('../../content/scenes/spatial-plot.amx', import.meta.url), 'utf8');
const saddle = await readFile(new URL('../../content/scenes/spatial-surface.amx', import.meta.url), 'utf8');
const mixed = lamp.replace('      lens: Sphere', '      internal: Line, from:(0,0,0), to:(1,0,0), stroke_width:1\n      lens: Sphere');
assert.notEqual(mixed, lamp);
const font = await readFile(new URL('../../../crates/animatix-text/assets/fonts/OpenSans-Regular.ttf', import.meta.url));
const control = `config { canvas_size:(640,360), duration:6 }
#0s
  bg:Rect, at:(320,180), size:(640,360), fill_gradient:linear(120,{hex_color("152733"),hex_color("2c4552")})
  mark:Ellipse, at:(100,220), size:(65,65)
#0.1s
  mark.at = (500,120) [5s]
`;
const orbit = [.72,.87,1.11,1.34,1.67,1.88,2.32,2.62,2.81,3.05,3.26,3.51,3.74,4.12,4.45,4.74,5.11,5.38];
const cases = [
  ['lamp/hold', lamp, orbit.map((_, i) => .01 + i/32)],
  ['lamp/orbit', lamp, orbit],
  ['lamp/scrub', lamp, orbit.filter((_, i) => i%2).reverse().concat(orbit.filter((_, i) => i%2 === 0))],
  ['lamp/line', mixed, orbit],
  ['helix/orbit', helix, orbit],
  ['saddle/orbit', saddle, orbit],
  ['2d/hold', control, orbit.map((_,i) => 5.2+i/32)],
  ['2d/moving', control, orbit],
];

async function sample(source, times, stationary) {
  const canvas = document.querySelector('canvas');
  const {engine, player, font} = window.run;
  const doc = engine.prepare_source(source, {}, {}, location.href);
  try {
    const result = doc.build(player, [], [], [font], 'production');
    if (!result.ok) throw Error(JSON.stringify(result));
  } finally { doc.free(); }
  player.set_render_scale(1);
  player.set_spatial_quality(1);
  const width = player.raster_width(), height = player.raster_height();
  canvas.width = width; canvas.height = height;
  const gl = canvas.getContext('webgl2');
  const bytes = new Uint8Array(4);
  const next = () => new Promise(requestAnimationFrame);
  const draw = i => {
    if (!player.render_frame(times[i % times.length])) throw Error('surface unavailable');
  };
  const submit = [], intervals = [], complete = [];
  for (let i = 0; i < 6; i++) { await next(); draw(i); }
  const before = player.debug_dedup_stats();
  let previous;
  for (let i = 0; i < 36; i++) {
    const now = await next();
    if (previous !== undefined) intervals.push(now - previous);
    previous = now;
    const start = performance.now();
    draw(i);
    submit.push(performance.now() - start);
  }
  const after = player.debug_dedup_stats();
  for (let i = 0; i < 36; i++) {
    await next();
    const prior = player.debug_dedup_stats().drawn;
    const start = performance.now();
    draw(i);
    if (player.debug_dedup_stats().drawn === prior) continue;
    gl.readPixels(width >> 1,height >> 1,1,1,gl.RGBA,gl.UNSIGNED_BYTE,bytes);
    complete.push(performance.now() - start);
  }
  if (gl.getError() !== gl.NO_ERROR || (complete.length && bytes[3] !== 255)) throw Error('invalid pixel readback');
  const stats = xs => {
    const ordered = xs.slice().sort((a,b) => a-b);
    return {p50: ordered[Math.ceil(xs.length*.5)-1], p95: ordered[Math.ceil(xs.length*.95)-1], samples: xs};
  };
  // Validate random access independently of the measured presentation loop.
  const witness = async t => {
    const image = await new Promise(resolve => player.debug_readback_rgba(t, resolve));
    if (typeof image === 'string' || image.width !== width || image.height !== height) throw Error('invalid witness');
    const bytes = new Uint8Array(image.bytes);
    const center = 4*((height >> 1)*width+(width >> 1));
    if (bytes.slice(0,3).every((c,i) => c === bytes[center+i])) throw Error('empty witness');
    const digest = new Uint8Array(await crypto.subtle.digest('SHA-256', bytes));
    return Array.from(digest, byte => byte.toString(16).padStart(2,'0')).join('');
  };
  const start = await witness(times[0]);
  const different = await witness(times[Math.floor(times.length/2)]);
  if ((different === start) !== stationary) throw Error('unexpected witness motion');
  if (await witness(times[0]) !== start) throw Error('reverse seek changed frame');
  return {raster:[width,height], drawn:Number(after.drawn-before.drawn), reused:Number(after.deduped-before.deduped),
    witness_hashes:[start,different],submit_ms: stats(submit), raf_interval_ms: stats(intervals),
    raf_over_30fps_budget_fraction: intervals.filter(ms => ms > 1000/30).length / intervals.length,
    completion_with_readback_ms: complete.length ? stats(complete) : null};
}

const profile = await mkdtemp(join(tmpdir(), 'animatix-spatial-perf-'));
const routes = new Map([['/font.ttf', ['font/ttf', font]]]);
for (const [i,build] of builds.entries()) {
  routes.set('/'+i+'/', ['text/html', '<!doctype html><canvas width="640" height="360"></canvas>']);
  routes.set('/'+i+'/amx.js', ['text/javascript', build.js]);
  routes.set('/'+i+'/amx_bg.wasm', ['application/wasm', build.wasm]);
}
const server = createServer((req,res) => {
  const route = routes.get(req.url);
  if (!route) { res.writeHead(404).end(); return; }
  res.writeHead(200, {'Content-Type':route[0]}).end(route[1]);
});
server.listen(0, '127.0.0.1');
await once(server, 'listening');
const origin = 'http://127.0.0.1:'+server.address().port;
const hardware = process.env.SPATIAL_HARDWARE === '1';
const chrome = spawn(process.env.CHROME || 'chromium', [
  '--headless','--no-sandbox','--disable-dev-shm-usage','--disable-background-networking',
  '--disable-renderer-backgrounding','--disable-background-timer-throttling',
  ...(hardware ? [] : ['--use-angle=swiftshader','--enable-unsafe-swiftshader']),
  '--remote-debugging-port=0','--user-data-dir='+profile,'about:blank',
],{stdio:'ignore'});
let spawnError;
chrome.on('error', e => { spawnError=e; });
try {
  let endpoint;
  await until('Chromium ready', async () => {
    if (spawnError) throw spawnError;
    if (chrome.exitCode !== null) throw Error('Chromium exited');
    try { endpoint = 'http://127.0.0.1:'+(await readFile(join(profile,'DevToolsActivePort'),'utf8')).split('\n')[0];
      return (await fetch(endpoint+'/json/version')).ok; } catch { return false; }
  }, 20000);
  const results = [];
  for (const i of builds.length===2 ? [0,1,1,0] : [0]) {
    const target = await (await fetch(endpoint+'/json/new?'+encodeURIComponent(origin+'/'+i+'/'),{method:'PUT'})).json();
    const c = new Cdp(target.webSocketDebuggerUrl);
    try {
      await c.open();
      const metadata = await c.evaluate(`(async()=>{
        const engine=await import('./amx.js');await engine.default();
        const canvas=document.querySelector('canvas'); const player=await engine.create_player_for_backend(canvas,'webgl2');
        const gl=canvas.getContext('webgl2'); const ext=gl.getExtension('WEBGL_debug_renderer_info');
        window.run={engine,player,font:new Uint8Array(await(await fetch('/font.ttf')).arrayBuffer())};
        return {backend:player.backend(),browser:navigator.userAgent,renderer:ext?gl.getParameter(ext.UNMASKED_RENDERER_WEBGL):gl.getParameter(gl.RENDERER)};
      })()`);
      assert.equal(metadata.backend,'webgl2');
      const rows={};
      for (const [name,src,times] of cases) {
        rows[name]=await c.evaluate('('+sample+')('+JSON.stringify(src)+','+JSON.stringify(times)+','+name.endsWith('/hold')+')',120000);
      }
      results.push({build:i,...metadata,rows});
    } finally {
      c.socket.close(); await fetch(endpoint+'/json/close/'+target.id);
    }
  }
  console.log(JSON.stringify({schema:2,quality:1,
    builds:builds.map(({dir,sha256})=>({dir,sha256})),results},null,2));
} finally {
  if (chrome.exitCode === null && chrome.pid) {
    const stopped=once(chrome,'exit'); chrome.kill(); await stopped;
  }
  server.close(); await rm(profile,{recursive:true,force:true,maxRetries:3});
}
