#!/usr/bin/env node
// Assemble and pack the public npm package for <amx-player> + web/runtime.
//
// Usage:
//   node web/tools/build/pack-npm.mjs \
//     [--runtime web/runtime] \
//     [--stage target/npm-player-package] \
//     [--out-dir dist] \
//     [--version 0.1.0] \
//     [--name @animatix/player] \
//     [--skip-verify]

import { execFileSync } from "node:child_process";
import fs from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";

const __dirname = path.dirname(fileURLToPath(import.meta.url));
const REPO_ROOT = path.resolve(__dirname, "../../..");

export function readWorkspaceVersion(repoRoot = REPO_ROOT) {
  const cargoToml = fs.readFileSync(path.join(repoRoot, "Cargo.toml"), "utf8");
  const section = cargoToml.match(/^\[workspace\.package\]([\s\S]*?)(?:^\[|\Z)/m);
  const versionMatch = section?.[1]?.match(/^version\s*=\s*"([^"]+)"/m);
  if (!versionMatch) {
    throw new Error("Could not find [workspace.package] version in Cargo.toml");
  }
  return versionMatch[1];
}

export function buildPackageJson({ name, version }) {
  return {
    name,
    version,
    description: "Animatix WebAssembly player (<amx-player>) and browser runtime for .amx animations",
    license: "MIT",
    type: "module",
    main: "./amx-player.js",
    module: "./amx-player.js",
    exports: {
      ".": "./amx-player.js",
      "./amx-player.js": "./amx-player.js",
      "./runtime-manifest.json": "./runtime-manifest.json",
      "./*": "./*",
    },
    sideEffects: true,
    homepage: "https://amx.j4ger.dev",
    repository: {
      type: "git",
      url: "git+https://github.com/j4ger/animatix.git",
    },
    bugs: {
      url: "https://github.com/j4ger/animatix/issues",
    },
    keywords: [
      "animatix",
      "animation",
      "wasm",
      "webgpu",
      "webgl",
      "web-component",
      "amx-player",
    ],
    publishConfig: {
      access: "public",
    },
  };
}

export function buildPackageReadme({ name, version }) {
  const cdnUrl = `https://cdn.jsdelivr.net/npm/${name}@${version}/amx-player.js`;
  const unpkgUrl = `https://unpkg.com/${name}@${version}/amx-player.js`;
  return `# ${name}

Animatix WebAssembly player (\`<amx-player>\`) and browser runtime for \`.amx\` scenes.

## CDN Usage (Zero Build)

Load directly from jsDelivr (or unpkg) — \`runtime-manifest.json\`, Wasm binaries, and bundled fonts resolve automatically relative to \`amx-player.js\`:

\`\`\`html
<script type="module" src="${cdnUrl}"></script>

<amx-player src="./scene.amx" autoplay loop controls></amx-player>
\`\`\`

Alternative CDN:

\`\`\`html
<script type="module" src="${unpkgUrl}"></script>
\`\`\`

## npm Usage

\`\`\`bash
npm install ${name}
\`\`\`

\`\`\`js
import "${name}";
\`\`\`

## Links

- Website & playground: https://amx.j4ger.dev
- Source & docs: https://github.com/j4ger/animatix
`;
}

function copyDereferenced(src, dest) {
  const stat = fs.statSync(src);
  if (stat.isDirectory()) {
    fs.mkdirSync(dest, { recursive: true });
    for (const entry of fs.readdirSync(src)) {
      copyDereferenced(path.join(src, entry), path.join(dest, entry));
    }
    return;
  }
  fs.mkdirSync(path.dirname(dest), { recursive: true });
  fs.copyFileSync(src, dest);
}

export function packNpmPackage({
  repoRoot = REPO_ROOT,
  runtimeDir = path.join(REPO_ROOT, "web/runtime"),
  stageDir = path.join(REPO_ROOT, "target/npm-player-package"),
  outDir = path.join(REPO_ROOT, "dist"),
  version = readWorkspaceVersion(repoRoot),
  name = process.env.ANIMATIX_NPM_PACKAGE_NAME || "@animatix/player",
  skipVerify = false,
} = {}) {
  if (!fs.existsSync(runtimeDir)) {
    throw new Error(`Runtime directory not found: ${runtimeDir}`);
  }
  const requiredEntries = ["amx-player.js", "runtime-manifest.json"];
  for (const req of requiredEntries) {
    if (!fs.existsSync(path.join(runtimeDir, req))) {
      throw new Error(`Missing required runtime file: ${path.join(runtimeDir, req)}`);
    }
  }

  if (!skipVerify) {
    const commit = execFileSync("git", ["rev-parse", "HEAD"], { cwd: repoRoot, encoding: "utf8" }).trim();
    execFileSync(
      process.execPath,
      [
        path.join(repoRoot, "web/tools/sdk.mjs"),
        "verify",
        runtimeDir,
        "--release",
        "--current",
        "--commit",
        commit,
        "--version",
        version,
      ],
      { cwd: repoRoot, stdio: "inherit" },
    );
  }

  fs.rmSync(stageDir, { recursive: true, force: true });
  fs.mkdirSync(stageDir, { recursive: true });
  copyDereferenced(runtimeDir, stageDir);

  if (!skipVerify) {
    execFileSync(
      process.execPath,
      [path.join(repoRoot, "web/tools/sdk.mjs"), "verify", stageDir, "--release"],
      { cwd: repoRoot, stdio: "inherit" },
    );
  }

  const licenseSrc = path.join(repoRoot, "LICENSE");
  if (fs.existsSync(licenseSrc)) {
    fs.copyFileSync(licenseSrc, path.join(stageDir, "LICENSE"));
  }

  fs.writeFileSync(
    path.join(stageDir, "package.json"),
    `${JSON.stringify(buildPackageJson({ name, version }), null, 2)}\n`,
    "utf8",
  );
  fs.writeFileSync(
    path.join(stageDir, "README.md"),
    buildPackageReadme({ name, version }),
    "utf8",
  );

  fs.mkdirSync(outDir, { recursive: true });
  const stdout = execFileSync(
    "npm",
    ["pack", "--pack-destination", outDir, "--silent"],
    { cwd: stageDir, encoding: "utf8" },
  ).trim();

  const tarballName = stdout.split(/\r?\n/).filter(Boolean).at(-1);
  if (!tarballName || !tarballName.endsWith(".tgz")) {
    throw new Error(`Unexpected npm pack output: ${stdout}`);
  }
  const tarballPath = path.join(outDir, tarballName);
  if (!fs.existsSync(tarballPath) || fs.statSync(tarballPath).size === 0) {
    throw new Error(`Packed npm tarball missing or empty: ${tarballPath}`);
  }
  return { name, version, stageDir, tarballName, tarballPath };
}

function parseArgs(argv) {
  const opts = {};
  for (let i = 0; i < argv.length; i += 1) {
    const arg = argv[i];
    if (arg === "--runtime") opts.runtimeDir = path.resolve(argv[++i]);
    else if (arg === "--stage") opts.stageDir = path.resolve(argv[++i]);
    else if (arg === "--out-dir") opts.outDir = path.resolve(argv[++i]);
    else if (arg === "--version") opts.version = argv[++i];
    else if (arg === "--name") opts.name = argv[++i];
    else if (arg === "--skip-verify") opts.skipVerify = true;
    else throw new Error(`Unknown argument: ${arg}`);
  }
  return opts;
}

if (process.argv[1] && path.resolve(process.argv[1]) === fileURLToPath(import.meta.url)) {
  const result = packNpmPackage(parseArgs(process.argv.slice(2)));
  console.log(`wrote ${path.relative(REPO_ROOT, result.tarballPath)} (${result.name}@${result.version})`);
}
