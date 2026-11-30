import {zipSync} from 'fflate';

self.addEventListener('message', (event: MessageEvent<Record<string, Uint8Array<ArrayBuffer>>>) => {
  try {
    const zip = zipSync(event.data, {level: 0});
    const bytes = zip.buffer instanceof ArrayBuffer
      ? new Uint8Array(zip.buffer, zip.byteOffset, zip.byteLength) : new Uint8Array(zip);
    self.postMessage(new Blob([bytes], {type: 'application/zip'}));
  } catch {
    self.postMessage(null);
  }
});
