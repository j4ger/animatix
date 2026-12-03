import net from 'node:net';
import { Cdp } from './cdp-client.mjs';

export function freePort() {
  return new Promise((resolvePort, reject) => {
    const server = net.createServer();
    server.unref();
    server.once('error', reject);
    server.listen(0, '127.0.0.1', () => {
      const port = server.address().port;
      server.close(() => resolvePort(port));
    });
  });
}

export async function waitFor(label, milliseconds, probe, timeoutPrefix = 'timeout waiting') {
  const deadline = Date.now() + milliseconds;
  let last;
  while (Date.now() < deadline) {
    try {
      const value = await probe();
      if (value) return value;
    } catch (error) {
      last = error;
    }
    await new Promise(resolve => setTimeout(resolve, 150));
  }
  throw new Error(`${timeoutPrefix} for ${label}${last ? `: ${last.message}` : ''}`);
}

export async function connectCdp(port, { requestTimeoutMs = 15_000, timeoutPrefix = 'timeout waiting' } = {}) {
  const version = await waitFor('Chromium DevTools endpoint', 20_000, async () => {
    try { return await (await fetch(`http://127.0.0.1:${port}/json/version`)).json(); }
    catch { return null; }
  }, timeoutPrefix);
  const client = new Cdp(version.webSocketDebuggerUrl, {
    openTimeoutMs: 8_000,
    requestTimeoutMs,
    requestTimeoutMessage: method => `CDP ${method} timeout`,
  });
  await client.open();
  return client;
}

export function killGroup(child) {
  if (!child || child.exitCode !== null) return;
  try { process.kill(-child.pid, 'SIGKILL'); } catch {
    try { child.kill('SIGKILL'); } catch {}
  }
}

export function webGpuChromiumArgs(cdpPort, profile, { headless = false } = {}) {
  const args = [
    '--no-sandbox', '--disable-dev-shm-usage', '--disable-gpu-sandbox',
    '--enable-features=Vulkan,WebGPUService', '--ignore-gpu-blocklist',
    '--no-first-run', '--no-default-browser-check', '--disable-background-networking',
    '--disable-extensions', '--use-vulkan=native', '--force-device-scale-factor=1',
    `--remote-debugging-port=${cdpPort}`, `--user-data-dir=${profile}`,
  ];
  if (headless) args.unshift('--headless=new', '--use-gl=angle', '--use-angle=vulkan');
  return args;
}
