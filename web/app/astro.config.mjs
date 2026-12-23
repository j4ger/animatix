import fs from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { defineConfig } from 'astro/config';

const DEV_WEB_PREFIXES = ['/content/', '/assets/', '/runtime/', '/dev/', '/embed/'];
const DEV_MIME_TYPES = {
  '.wasm': 'application/wasm',
  '.js': 'text/javascript; charset=utf-8',
  '.mjs': 'text/javascript; charset=utf-8',
  '.css': 'text/css; charset=utf-8',
  '.json': 'application/json',
  '.map': 'application/json',
  '.svg': 'image/svg+xml',
  '.webp': 'image/webp',
  '.png': 'image/png',
  '.jpg': 'image/jpeg',
  '.jpeg': 'image/jpeg',
  '.ico': 'image/x-icon',
  '.mp4': 'video/mp4',
  '.webm': 'video/webm',
  '.amx': 'text/plain; charset=utf-8',
  '.ftl': 'text/plain; charset=utf-8',
  '.txt': 'text/plain; charset=utf-8',
  '.xml': 'application/xml',
  '.ttf': 'font/ttf',
  '.otf': 'font/otf',
  '.woff2': 'font/woff2',
  '.gz': 'application/gzip',
};

const rawBase = (process.env.SITE_BASE || '/').trim();
const basePrefix = rawBase === '/' ? '' : '/' + rawBase.replace(/^\/+|\/+$/g, '');
const withBase = (target) => `${basePrefix}/${target.replace(/^\/+/, '')}`;

function isAllowedDevWebPath(relPath) {
  return relPath === '/logo.svg' || DEV_WEB_PREFIXES.some((prefix) => relPath.startsWith(prefix));
}

function serveRepoWebAssets() {
  const webRoot = fileURLToPath(new URL('..', import.meta.url)).replace(/[\\/]+$/, '');

  return {
    name: 'animatix-serve-repo-web-assets',
    configureServer(server) {
      server.middlewares.use((req, res, next) => {
        if (req.method !== 'GET' && req.method !== 'HEAD') return next();
        const rawUrl = (req.url || '/').split('?')[0];
        let relPath = rawUrl;
        if (basePrefix) {
          if (relPath !== basePrefix && !relPath.startsWith(basePrefix + '/')) return next();
          relPath = relPath.slice(basePrefix.length) || '/';
        }
        if (!isAllowedDevWebPath(relPath)) return next();

        let decodedPath;
        try {
          decodedPath = decodeURIComponent(relPath);
        } catch {
          return next();
        }
        if (decodedPath.includes('\0')) return next();

        const candidate = path.resolve(webRoot, '.' + decodedPath);
        if (candidate !== webRoot && !candidate.startsWith(webRoot + path.sep)) return next();

        const normalizedRel = '/' + path.relative(webRoot, candidate).split(path.sep).join('/');
        if (!isAllowedDevWebPath(normalizedRel)) return next();

        let filePath = candidate;
        if (normalizedRel === '/embed/amx-player.js') {
          const srcCandidate = path.join(webRoot, 'embed', 'src', 'amx-player.js');
          if (fs.existsSync(srcCandidate) && fs.statSync(srcCandidate).isFile()) {
            if (!fs.existsSync(filePath) || fs.statSync(srcCandidate).mtimeMs > fs.statSync(filePath).mtimeMs) {
              filePath = srcCandidate;
            }
          }
        }

        if (!fs.existsSync(filePath)) return next();
        const stat = fs.statSync(filePath);
        if (!stat.isFile()) return next();

        const ext = path.extname(filePath).toLowerCase();
        res.statusCode = 200;
        res.setHeader('Content-Type', DEV_MIME_TYPES[ext] || 'application/octet-stream');
        res.setHeader('Content-Length', String(stat.size));
        res.setHeader('Cache-Control', 'no-cache, no-store, must-revalidate');
        if (req.method === 'HEAD') {
          res.end();
          return;
        }
        fs.createReadStream(filePath).pipe(res);
      });
    },
  };
}

export default defineConfig({
  site: process.env.SITE_URL || 'https://amx.j4ger.dev',
  output: 'static',
  base: process.env.SITE_BASE || '/',
  trailingSlash: 'always',
  build: {format: 'directory'},
  redirects: {
    '/examples/': {status: 301, destination: withBase('#examples')},
    '/examples/insertion-sort/': {status: 301, destination: withBase('playground/?scene=insertion-sort')},
    '/examples/matrix-shear/': {status: 301, destination: withBase('showcase/move-the-basis/')},
    '/showcase/one-rule-many-forms/': {status: 301, destination: withBase('showcase/ripple-and-cascade/')},
    '/zh/showcase/one-rule-many-forms/': {status: 301, destination: withBase('zh/showcase/ripple-and-cascade/')},
  },
  vite: {
    build: {sourcemap: false},
    plugins: [serveRepoWebAssets()],
  },
  i18n: {defaultLocale: 'en', locales: ['en', 'zh']},
});
