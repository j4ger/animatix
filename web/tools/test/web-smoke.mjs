#!/usr/bin/env node
// Distinct SDK fixtures and real assembled-site journeys. No legacy page crawl.
import {spawn, execFile, execFileSync} from 'node:child_process';
import {existsSync,mkdtempSync,rmSync,mkdirSync,writeFileSync,appendFileSync,readFileSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {dirname,join,resolve} from 'node:path';
import {fileURLToPath} from 'node:url';
import {promisify} from 'node:util';
import net from 'node:net';
import {Cdp,until,sleep,instrumentation,navigationCommitted} from './web-smoke-browser.mjs';
import {contracts,siteBase,withBase} from './web-smoke-contracts.mjs';
import {journey} from './web-smoke-journeys.mjs';
import {chromiumLaunch} from './web-smoke-launch.mjs';
import {visualPreflight} from './web-smoke-preflight.mjs';
const ROOT=dirname(dirname(dirname(dirname(fileURLToPath(import.meta.url)))));
const SUITE=process.env.SMOKE_SUITE || 'sdk';
const WEB_ROOT=resolve(ROOT,process.env.ANIMATIX_WEB_ROOT || (SUITE==='site'?'_site':'web'));
const OUTPUT=resolve(ROOT,process.env.SMOKE_OUTPUT_DIR || `target/web-smoke/${SUITE}-${process.env.SMOKE_ATTEMPT || 1}`);
const PREFIX=siteBase(process.env.SITE_BASE);
const PAGES=contracts(SUITE,process.env.SMOKE_DEPTH || 'critical').map(contract=>withBase(contract,PREFIX));
const rawConcurrency = process.env.SMOKE_CONCURRENCY !== undefined && process.env.SMOKE_CONCURRENCY !== ''
  ? Number(process.env.SMOKE_CONCURRENCY)
  : (SUITE === 'site' ? 2 : 1);
if (!Number.isInteger(rawConcurrency) || rawConcurrency < 1) {
  throw Error(`Invalid SMOKE_CONCURRENCY: ${process.env.SMOKE_CONCURRENCY}`);
}
const CONCURRENCY = Math.min(rawConcurrency, Math.max(1, PAGES.length));
const PAGE_BUDGET=180000;
const run=promisify(execFile);
function freePort() {
  return new Promise((resolve,reject)=>{
    const s=net.createServer();s.on('error',reject);s.listen(0,'127.0.0.1',()=>{const port=s.address().port;s.close(()=>resolve(port));});
  });
}
function kill(child) {
  if(!child || child.exitCode!==null)return;
  try{process.kill(-child.pid,'SIGKILL');}catch{child.kill('SIGKILL');}
}
async function openTab(debugPort, newWindow = false) {
  let wsUrl;
  if (newWindow) {
    const version = await (await fetch(`http://127.0.0.1:${debugPort}/json/version`, {signal: AbortSignal.timeout(5000)})).json();
    const browser = new Cdp(version.webSocketDebuggerUrl);
    await browser.open();
    let targetId;
    try {
      ({ targetId } = await browser.send('Target.createTarget', { url: 'about:blank', newWindow: true }));
    } finally {
      browser.close();
    }
    wsUrl = `ws://127.0.0.1:${debugPort}/devtools/page/${targetId}`;
  } else {
    const response=await fetch(`http://127.0.0.1:${debugPort}/json/new?about:blank`,{method:'PUT',signal:AbortSignal.timeout(5000)});
    if(!response.ok)throw Error(`CDP target failed: ${response.status}`);
    wsUrl = (await response.json()).webSocketDebuggerUrl;
  }
  const state={cdp:new Cdp(wsUrl),pageErrors:[],consoleLog:'',networkLog:'',ran:0};
  state.cdp.onEvent=event=>{
    if(event.method==='Runtime.consoleAPICalled'){
      const text=event.params.args.map(arg=>arg.value??arg.description??'').join(' ');
      state.consoleLog+=`[${event.params.type}] ${text}\n`;
      if(event.params.type==='error'||/amx-player: render failed/.test(text))state.pageErrors.push(text);
    }
    if(event.method==='Runtime.exceptionThrown')state.pageErrors.push(event.params.exceptionDetails.exception?.description||event.params.exceptionDetails.text);
    if(event.method==='Network.responseReceived'){
      const r=event.params.response;state.networkLog+=JSON.stringify({url:r.url,status:r.status,mime:r.mimeType})+'\n';
      // Chromium probes this optional conventional URL even without an authored link.
      if(r.status>=400 && new URL(r.url).pathname!=='/favicon.ico')state.pageErrors.push(`HTTP ${r.status}: ${r.url}`);
    }
    if(event.method==='Network.loadingFailed'&&!event.params.canceled)state.pageErrors.push(`Network failed: ${event.params.errorText}`);
  };
  try {
    await state.cdp.open();
    for(const domain of ['Page','Runtime','Network'])await state.cdp.send(`${domain}.enable`);
    await state.cdp.send('Emulation.setDeviceMetricsOverride',{width:1440,height:1000,deviceScaleFactor:1,mobile:false});
    await state.cdp.send('Page.addScriptToEvaluateOnNewDocument',{source:instrumentation});
    return state;
  } catch (error) {
    state.cdp.close();
    throw error;
  }
}
async function main(){
  mkdirSync(OUTPUT,{recursive:true});
  if(!existsSync(join(WEB_ROOT,'runtime/runtime-manifest.json')))throw Error(`SDK missing in ${WEB_ROOT}; build/restore the SDK and assemble site first`);
  if(SUITE==='site' && WEB_ROOT===join(ROOT,'web'))throw Error('site suite refuses the legacy web/ source tree');
  const metadata={suite:SUITE,depth:process.env.SMOKE_DEPTH || 'critical',attempt:Number(process.env.SMOKE_ATTEMPT||1),concurrency:CONCURRENCY,sha:execFileSync('git',['rev-parse','HEAD'],{cwd:ROOT,encoding:'utf8'}).trim(),viewport:{width:1440,height:1000},backend:'SwiftShader (requested; adapter reported below)'};
  writeFileSync(join(OUTPUT,'runtime-manifest.json'),readFileSync(join(WEB_ROOT,'runtime/runtime-manifest.json')));
  const record=event=>appendFileSync(join(OUTPUT,'timings.jsonl'),JSON.stringify({...metadata,recordedAt:new Date().toISOString(),...event})+'\n');
  const port=await freePort(), debugPort=await freePort(),base=`http://127.0.0.1:${port}`;
  const profile=mkdtempSync(join(tmpdir(),'amx-smoke-'));
  let tabs=[],failedCdp=null,failedPage=null,server,chrome,current='startup',browserLog='';
  const activePages=new Set();
  const journeys=PAGES.length+(SUITE==='sdk'?1:0);
  const watchdog=setTimeout(()=>{
    const active=[...activePages].join(', ') || current;
    record({kind:'failure',category:'watchdog',page:active});
    try{writeFileSync(join(OUTPUT,'console.log'),tabs.map(t=>t.consoleLog).join(''));}catch{}
    try{writeFileSync(join(OUTPUT,'network.jsonl'),tabs.map(t=>t.networkLog).join(''));}catch{}
    for(const tab of tabs)tab.cdp?.close();
    kill(chrome);kill(server);
    try{rmSync(profile,{recursive:true,force:true});}catch{}
    process.exit(1);
  },journeys*PAGE_BUDGET+60000);
  try{
    server=spawn(process.env.PYTHON||'python3',[join(ROOT,'web/tools/dev/serve-web.py'),String(port)],{cwd:ROOT,env:{...process.env,SERVE_ROOT:WEB_ROOT,SERVE_BASE:PREFIX},detached:true,stdio:['ignore','pipe','pipe']});
    for(const stream of [server.stdout,server.stderr])stream.on('data',data=>appendFileSync(join(OUTPUT,'server.log'),data));
    const launch=chromiumLaunch(process.env.CHROME||'chromium',profile,debugPort);
    chrome=spawn(launch.command,launch.args,{detached:true,stdio:['ignore','pipe','pipe']});
    let spawnError;
    for(const child of [server,chrome])child.on('error',error=>{spawnError=error;});
    for(const stream of [chrome.stdout,chrome.stderr])stream.on('data',data=>{browserLog+=data;appendFileSync(join(OUTPUT,'chromium.log'),data);});
    await until('server',async()=>{if(spawnError)throw spawnError;try{return (await fetch(base+PREFIX+'/',{signal:AbortSignal.timeout(2000)})).ok;}catch{return false;}},20000);
    await until('CDP',async()=>{if(spawnError)throw spawnError;try{return (await fetch(`http://127.0.0.1:${debugPort}/json/version`,{signal:AbortSignal.timeout(2000)})).ok;}catch{return false;}},30000);
    const primary=await openTab(debugPort);
    tabs.push(primary);
    const cdp=primary.cdp;
    metadata.browser=await cdp.send('Browser.getVersion');
    // No page/SDK has run yet. Only an adapter failure here is retryable (75).
    await cdp.send('Page.navigate',{url:base+PREFIX+'/runtime/runtime-manifest.json'});
    await navigationCommitted(cdp,base+PREFIX+'/runtime/runtime-manifest.json');
    await until('preflight document',()=>cdp.evaluate(`location.origin===${JSON.stringify(base)}&&document.readyState==='complete'`));
    const adapter=await cdp.evaluate(`(async()=>{if(!navigator.gpu)return null;const a=await navigator.gpu.requestAdapter();return a?{vendor:a.info?.vendor,architecture:a.info?.architecture,device:a.info?.device,description:a.info?.description}:null;})()`);
    if(!adapter){const error=Error('WebGPU adapter unavailable before suite');error.exitCode=75;throw error;}
    metadata.adapter=adapter;
    const systemResponse=await(await fetch(`http://127.0.0.1:${debugPort}/json/version`)).json();
    const system=new Cdp(systemResponse.webSocketDebuggerUrl);await system.open();
    try {metadata.gpu=(await system.send('SystemInfo.getInfo')).gpu;} finally {system.close();}
    metadata.compositorPixels=await visualPreflight(cdp,bytes=>writeFileSync(join(OUTPUT,'preflight.png'),bytes));
    record({kind:'preflight'});

    for(let w=1;w<CONCURRENCY;w++)tabs.push(await openTab(debugPort, true));

    let nextIndex=0,firstError=null;
    const runWorker=async tab=>{
      const tabCdp=tab.cdp;
      while(!firstError){
        const n=nextIndex++;
        if(n>=PAGES.length)break;
        const contract=PAGES[n], started=Date.now(), logStart=browserLog.length;
        activePages.add(contract.path);
        tab.pageErrors=[];
        const checkErrors=async()=>{
          const errors=await tabCdp.evaluate(`window.__smoke?.errors||[]`);
          const status=await tabCdp.evaluate(`document.querySelector('.scene-status')?.textContent||''`);
          if(errors.length||tab.pageErrors.length||/Could not load|Live playback unavailable/.test(status))throw Error([...errors,...tab.pageErrors,status].filter(Boolean).join('\n'));
          if(/Error while parsing WGSL|GPU validation error/.test(browserLog.slice(logStart))) {
            const scope = CONCURRENCY > 1 ? ' (process-wide Chromium log; active tabs: ' + [...activePages].join(', ') + ')' : '';
            throw Error(`GPU validation failed${scope} (see chromium.log)`);
          }
        };
        const capture=async(index,name)=>{
          const clip=await tabCdp.evaluate(`(()=>{const c=document.querySelectorAll('amx-player')[${index}]?.shadowRoot?.querySelector('canvas');if(!c)throw Error('Missing player canvas');const r=c.getBoundingClientRect();if(r.width<32||r.height<32||r.x<0||r.y<0||r.bottom>innerHeight||r.right>innerWidth)throw Error('Canvas not fully visible');return {x:r.x+scrollX,y:r.y+scrollY,width:r.width,height:r.height,scale:1};})()`);
          const {data}=await tabCdp.send('Page.captureScreenshot',{format:'png',clip,captureBeyondViewport:false});
          const buffer=Buffer.from(data,'base64');writeFileSync(join(OUTPUT,`${n}-${name}.png`),buffer);return buffer;
        };
        // Configure the backend before the page initializes its preview.
        const forceGraphicsFailure = Boolean(contract.forceGraphicsFailure);
        const fault = contract.backend === 'webgl2' || forceGraphicsFailure
          ? await tabCdp.send('Page.addScriptToEvaluateOnNewDocument', {source: `
            Object.defineProperty(navigator, 'gpu', {value: undefined});
            ${forceGraphicsFailure ? `{
              const getContext = HTMLCanvasElement.prototype.getContext;
              HTMLCanvasElement.prototype.getContext = function(kind, ...args) {
                return kind === 'webgl2' ? null : getContext.call(this, kind, ...args);
              };
            }` : ''}
          `}) : undefined;
        let timer;
        try{
          await Promise.race([(async()=>{
            await tabCdp.send('Page.navigate',{url:base+contract.path});
            await navigationCommitted(tabCdp,base+contract.path);
            await journey(tabCdp,contract,capture,event=>record({page:contract.path,...event}),checkErrors);
          })(),new Promise((_,reject)=>{timer=setTimeout(()=>reject(Error(`Host page deadline (${PAGE_BUDGET}ms)`)),PAGE_BUDGET);})]);
        }catch(error){
          const wrapped = error instanceof Error && !error.message.includes(contract.path)
            ? Object.assign(new Error(`${contract.path}: ${error.message}`, {cause: error}), {exitCode: error.exitCode})
            : error;
          if(!firstError){firstError=wrapped;failedCdp=tabCdp;failedPage=contract.path;}
          throw wrapped;
        }finally{
          activePages.delete(contract.path);
          clearTimeout(timer);
          if (fault) try { await tabCdp.send('Page.removeScriptToEvaluateOnNewDocument', {identifier: fault.identifier}); } catch {}
        }
        const cacheTag=tab.ran===0?'browser-first-journey':'browser-reused';
        tab.ran+=1;
        record({kind:'page-complete',page:contract.path,durationMs:Date.now()-started,cache:cacheTag});
        console.log(`web-smoke ${SUITE}: ${contract.path} ok (${Date.now()-started}ms)`);
      }
    };

    const settled=await Promise.allSettled(tabs.map(runWorker));
    const rejected=settled.find(r=>r.status==='rejected');
    if(firstError)throw firstError;
    if(rejected)throw rejected.reason;

    if(SUITE==='sdk'){
      current='WebGL2 fallback';
      const log=join(OUTPUT,'webgl2.log');
      const started=Date.now();
      try{
        const {stdout,stderr}=await run(process.execPath,[join(ROOT,'web/tools/test/vello-gpu-webgl-smoke.mjs')],{
          cwd:ROOT,timeout:PAGE_BUDGET,env:{...process.env,ANIMATIX_WEB_ROOT:WEB_ROOT,
            WEBGL_CANDIDATE_URL:base+PREFIX+'/',WEBGL_CANDIDATE_MODE:'auto',WEBGL_CANDIDATE_GPU:'0'},
        });
        writeFileSync(log,stdout+stderr);
        console.log(stdout.trim());
      }catch(error){
        writeFileSync(log,(error.stdout||'')+(error.stderr||''));
        throw Error('WebGL2 fallback failed (see webgl2.log)',{cause:error});
      }
      record({kind:'page-complete',page:current,durationMs:Date.now()-started});
    }
  }catch(error){
    record({kind:'failure',page:failedPage || [...activePages].join(', ') || current,message:error.message,retryable:error.exitCode===75});
    const shotCdp=failedCdp || tabs[0]?.cdp;
    if(shotCdp)try{const shot=await shotCdp.send('Page.captureScreenshot',{format:'png'},3000);writeFileSync(join(OUTPUT,'failure.png'),Buffer.from(shot.data,'base64'));}catch{/* transport may have failed */}
    throw error;
  }finally{
    clearTimeout(watchdog);
    writeFileSync(join(OUTPUT,'console.log'),tabs.map(t=>t.consoleLog).join(''));
    writeFileSync(join(OUTPUT,'network.jsonl'),tabs.map(t=>t.networkLog).join(''));
    for(const tab of tabs)tab.cdp?.close();
    kill(chrome);kill(server);await sleep(100);rmSync(profile,{recursive:true,force:true});
  }
}
main().catch(error=>{console.error(`web-smoke: FAILED: ${error.message}`);process.exitCode=error.exitCode||1;});
