type AssetData = {byteLength: number; copyBytes: () => Uint8Array};
export type ProjectAsset = {url: string; kind: string; data?: AssetData};
export type SourceProject = {
  modules: readonly (readonly [string, string])[];
  assets: readonly ProjectAsset[];
  relocatedAssets: readonly Pick<ProjectAsset, 'kind' | 'url'>[];
};

const archiveRoot = new URL('https://animatix-export.invalid/project/');
const maxFiles = 256;
const maxBytes = 64 * 1024 * 1024;

export class ProjectDownloadError extends Error {
  readonly reason: 'path' | 'asset' | 'size';
  readonly file: string;
  constructor(reason: ProjectDownloadError['reason'], file = '') {
    super(file);
    this.reason = reason;
    this.file = file;
  }
}

function safePath(url: URL, base: URL) {
  const name = url.pathname;
  if (url.origin !== base.origin || url.username || url.password || /[?#]/.test(url.href)) {
    throw new ProjectDownloadError('path', url.origin + name);
  }
  try {
    const parts = name.slice(1).split('/').map(decodeURIComponent);
    if (name.length > 4096 || parts.some(part => !part || part === '.' || part === '..'
      || /[<>:"/\\|?*\x00-\x1f\x7f]|[. ]$/.test(part)
      || /^(con|prn|aux|nul|com[1-9¹²³]|lpt[1-9¹²³])(?:\.|$)/i.test(part))) {
      throw new Error('ambiguous path');
    }
    return parts.join('/');
  } catch {
    throw new ProjectDownloadError('path', name);
  }
}

function relocation(url: URL) {
  return new URL(archiveRoot.pathname + url.pathname.slice(1), archiveRoot).href;
}

export function relocatedProjectEntry(sourceUrl: string) {
  return relocation(new URL(sourceUrl));
}

function shellQuoteEntry(entry: string): string {
  if (/^[A-Za-z0-9_./-]+$/.test(entry)) return entry;
  return `'${entry.replace(/'/g, "'\\''")}'`;
}

function buildProjectReadme(entry: string): string {
  const shellEntry = shellQuoteEntry(entry);
  return `# Animatix Exported Project

Entry scene: \`${entry}\`

## 1. Install Animatix CLI

macOS / Linux:
\`\`\`sh
curl -LsSf https://amx.j4ger.dev/install.sh | sh
\`\`\`

Windows (PowerShell):
\`\`\`powershell
irm https://amx.j4ger.dev/install.ps1 | iex
\`\`\`

## 2. Check & Render Locally

\`\`\`sh
# Typecheck and validate the scene
animatix check ${shellEntry}

# Render a still frame or MP4 video (downloads managed FFmpeg if needed)
animatix render ${shellEntry} --at 0 -o poster.png
animatix doctor --install
animatix render ${shellEntry} -o output.mp4

# Export a self-contained HTML embed directory and preview over HTTP
animatix render ${shellEntry} -o dist/index.html
python3 -m http.server 8000 -d dist
\`\`\`

## 3. Continue with an AI Coding Agent (Optional)

\`\`\`sh
animatix skills install
animatix mcp --write --client claude   # or: cursor | vscode | windsurf | gemini | codex
\`\`\`
`;
}

export async function projectFiles(source: string, sourceUrl: string, project: SourceProject, signal: AbortSignal) {
  const base = new URL(sourceUrl);
  const files: Record<string, Uint8Array<ArrayBuffer>> = Object.create(null);
  const paths = new Set<string>();
  const encoded = new TextEncoder();
  let total = 0;
  const reserve = (path: string, size: number) => {
    const key = path.normalize('NFC').toLowerCase();
    if (key === '__proto__' || paths.has(key) || [...paths.keys()].some(other => other.startsWith(key + '/') || key.startsWith(other + '/'))) {
      throw new ProjectDownloadError('path', path);
    }
    if (paths.size >= maxFiles || total + size > maxBytes) throw new ProjectDownloadError('size');
    paths.add(key);
    total += size;
  };
  const write = (path: string, bytes: Uint8Array) => {
    // Most inputs already own their ArrayBuffer. Avoid making an extra copy.
    files[path] = bytes.buffer instanceof ArrayBuffer ? bytes as Uint8Array<ArrayBuffer> : new Uint8Array(bytes);
  };
  const add = (path: string, bytes: Uint8Array) => {
    reserve(path, bytes.byteLength);
    write(path, bytes);
  };
  const entry = safePath(base, base);
  add('animatix-project.json', encoded.encode(JSON.stringify({version: 1, entry}, null, 2) + '\n'));
  add(entry, encoded.encode(source));
  const identities = new Set([base.href]);
  for (const [specifier, text] of project.modules) {
    const url = new URL(specifier, base);
    if (specifier.includes('%') || specifier.includes('\\') || new URL(specifier, relocation(base)).href !== relocation(url)) {
      throw new ProjectDownloadError('path', url.origin + url.pathname);
    }
    const path = safePath(url, base);
    if (!identities.has(url.href)) add(path, encoded.encode(text));
    identities.add(url.href);
  }

  const relocated = new Set(project.relocatedAssets.map(({url, kind}) => JSON.stringify([kind, url])));
  const matched = new Set<string>();
  const pending = new Map<string, {url: URL; path: string; data?: AssetData}>();
  for (const asset of project.assets) {
    const url = new URL(asset.url, base);
    // A data URL is already carried inside one of the source files.
    if (url.protocol === 'data:') {
      const identity = JSON.stringify([asset.kind, url.href]);
      if (!relocated.has(identity)) throw new ProjectDownloadError('path', 'data:');
      matched.add(identity);
      continue;
    }
    const path = safePath(url, base);
    const identity = JSON.stringify([asset.kind, relocation(url)]);
    if (!relocated.has(identity)) {
      throw new ProjectDownloadError('path', path);
    }
    matched.add(identity);
    if (identities.has(url.href)) continue;
    const existing = pending.get(url.href);
    if (!existing || (!existing.data && asset.data)) pending.set(url.href, {url, path, data: asset.data});
  }
  if (matched.size !== relocated.size) throw new ProjectDownloadError('path', entry);
  // Reject bad paths and excessive known size before copying asset payloads.
  for (const {path, data} of pending.values()) reserve(path, data?.byteLength ?? 0);
  for (const {url, path, data} of pending.values()) {
    signal.throwIfAborted();
    if (data) continue;
    const bytes = await downloadAsset(url, path, maxBytes - total, signal);
    total += bytes.byteLength;
    write(path, bytes);
  }
  for (const {path, data} of pending.values()) {
    signal.throwIfAborted();
    if (data) write(path, data.copyBytes());
  }
  if (!paths.has('readme.md')) {
    const readmeBytes = encoded.encode(buildProjectReadme(entry));
    if (paths.size < maxFiles && total + readmeBytes.byteLength <= maxBytes) {
      add('README.md', readmeBytes);
    }
  }
  return files;
}

async function downloadAsset(url: URL, path: string, remaining: number, signal: AbortSignal) {
  try {
    // In particular, video previews retain metadata rather than the movie bytes.
    const response = await fetch(url, {signal: AbortSignal.any([signal, AbortSignal.timeout(30_000)]), mode: 'same-origin', redirect: 'error'});
    if (!response.ok || !response.body) throw new ProjectDownloadError('asset', path);
    const reader = response.body.getReader();
    const chunks: Uint8Array[] = [];
    let length = 0;
    try {
      for (;;) {
        const part = await reader.read();
        if (part.done) break;
        length += part.value.byteLength;
        if (length > remaining) throw new ProjectDownloadError('size');
        chunks.push(part.value);
      }
    } finally {
      void reader.cancel().catch(() => {});
    }
    const result = new Uint8Array(length);
    let offset = 0;
    for (const chunk of chunks) { result.set(chunk, offset); offset += chunk.byteLength; }
    return result;
  } catch (error) {
    signal.throwIfAborted();
    if (error instanceof ProjectDownloadError) throw error;
    throw new ProjectDownloadError('asset', path);
  }
}
