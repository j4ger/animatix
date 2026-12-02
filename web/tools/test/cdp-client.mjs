// Minimal CDP client with explicit per-request budgets.
export class Cdp {
  constructor(url, {
    openTimeoutMs = 0,
    requestTimeoutMs = 30_000,
    requestTimeoutMessage = (method, timeoutMs) => `CDP ${method} timed out after ${timeoutMs}ms`,
  } = {}) {
    this.socket = new WebSocket(url);
    this.next = 0;
    this.pending = new Map();
    this.openTimeoutMs = openTimeoutMs;
    this.requestTimeoutMs = requestTimeoutMs;
    this.requestTimeoutMessage = requestTimeoutMessage;
  }

  async open() {
    const opened = new Promise((resolve, reject) => {
      this.socket.addEventListener('open', resolve, { once: true });
      this.socket.addEventListener('error', () => reject(new Error('CDP socket error')), { once: true });
      this.socket.addEventListener('close', () => reject(new Error('CDP socket closed before open')), { once: true });
    });
    if (this.openTimeoutMs > 0) {
      let timer;
      try {
        await Promise.race([
          opened,
          new Promise((_, reject) => {
            timer = setTimeout(() => reject(new Error('CDP socket open timeout')), this.openTimeoutMs);
          }),
        ]);
      } catch (error) {
        try { this.socket.close(); } catch {}
        throw error;
      } finally {
        clearTimeout(timer);
      }
    } else {
      await opened;
    }
    this.socket.addEventListener('message', ({ data }) => {
      const message = JSON.parse(data);
      if (message.method) this.onEvent?.(message);
      const pending = this.pending.get(message.id);
      if (!pending) return;
      this.pending.delete(message.id);
      message.error ? pending.reject(new Error(JSON.stringify(message.error))) : pending.resolve(message.result);
    });
    this.socket.addEventListener('close', () => this.rejectPending(new Error('CDP connection closed')), { once: true });
  }

  send(method, params = {}, timeoutMs = this.requestTimeoutMs, sessionId) {
    return new Promise((resolve, reject) => {
      const id = ++this.next;
      const timer = setTimeout(() => {
        this.pending.delete(id);
        reject(new Error(this.requestTimeoutMessage(method, timeoutMs)));
      }, timeoutMs);
      this.pending.set(id, {
        resolve: value => { clearTimeout(timer); resolve(value); },
        reject: error => { clearTimeout(timer); reject(error); },
      });
      this.socket.send(JSON.stringify({ id, method, params, ...(sessionId ? { sessionId } : {}) }));
    });
  }

  async evaluate(expression, timeoutMs = this.requestTimeoutMs) {
    const result = await this.send('Runtime.evaluate', { expression, awaitPromise: true, returnByValue: true }, timeoutMs);
    if (result.exceptionDetails) throw new Error(result.exceptionDetails.exception?.description || result.exceptionDetails.text);
    return result.result.value;
  }

  close() {
    try { this.socket.close(); } catch {}
    this.rejectPending(new Error('CDP connection closed'));
  }

  rejectPending(error) {
    for (const pending of this.pending.values()) pending.reject(error);
    this.pending.clear();
  }
}

