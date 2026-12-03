import assert from 'node:assert/strict';
import test from 'node:test';
import { Cdp } from './cdp-client.mjs';

function mockClient(t, options) {
  const original = globalThis.WebSocket;
  t.after(() => { globalThis.WebSocket = original; });
  globalThis.WebSocket = class extends EventTarget {
    sent = [];
    send(message) { this.sent.push(JSON.parse(message)); }
    close() { this.dispatchEvent(new Event('close')); }
  };
  return new Cdp('ws://local', options);
}

test('evaluate forwards explicit suite budget without changing quick-call default', async t => {
  const client = mockClient(t);
  const calls = [];
  client.send = async (...args) => { calls.push(args); return { result: { value: 42 } }; };
  assert.equal(await client.evaluate('longAsyncSuite()', 1_200_000), 42);
  assert.equal(calls[0][2], 1_200_000);
  assert.equal(calls[0][1].awaitPromise, true);
  await client.evaluate('document.readyState');
  assert.equal(calls[1][2], 30_000);
});

test('evaluation still reports browser exceptions', async () => {
  const client = Object.create(Cdp.prototype);
  client.send = async () => ({ exceptionDetails: { text: 'browser assertion failed' } });
  await assert.rejects(client.evaluate('bad()'), /browser assertion failed/);
});

test('CDP transport enforces the supplied timeout and removes its pending entry', async t => {
  const client = mockClient(t);
  await assert.rejects(client.send('Runtime.evaluate', {}, 5), /timed out after 5ms/);
  assert.equal(client.pending.size, 0);
});

test('session requests are routed individually and outstanding requests reject on disconnect', async t => {
  const client = mockClient(t);
  const opened = client.open();
  client.socket.dispatchEvent(new Event('open'));
  await opened;
  const first = client.send('Runtime.enable', {}, undefined, 'a');
  const second = client.send('Page.enable', {}, undefined, 'b');
  const [a, b] = client.socket.sent;
  assert.deepEqual([a.sessionId, b.sessionId], ['a', 'b']);
  client.socket.dispatchEvent(new MessageEvent('message', { data: JSON.stringify({ id: b.id, result: {} }) }));
  assert.deepEqual(await second, {});
  client.socket.close();
  await assert.rejects(first, /CDP connection closed/);
  assert.equal(client.pending.size, 0);
});

test('opening an unresponsive socket times out and closes it', async t => {
  const client = mockClient(t, { openTimeoutMs: 5 });
  const closed = new Promise(resolve => client.socket.addEventListener('close', resolve, { once: true }));
  await assert.rejects(client.open(), /CDP socket open timeout/);
  await closed;
});
