import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import test from "node:test";

import { buildPackageJson, buildPackageReadme, packNpmPackage } from "../build/pack-npm.mjs";

test("buildPackageJson sets ESM exports, sideEffects, and public publishConfig", () => {
  const pkg = buildPackageJson({ name: "@animatix/player", version: "0.2.0" });
  assert.equal(pkg.name, "@animatix/player");
  assert.equal(pkg.version, "0.2.0");
  assert.equal(pkg.type, "module");
  assert.equal(pkg.main, "./amx-player.js");
  assert.equal(pkg.exports["."], "./amx-player.js");
  assert.equal(pkg.exports["./runtime-manifest.json"], "./runtime-manifest.json");
  assert.equal(pkg.sideEffects, true);
  assert.equal(pkg.publishConfig.access, "public");
});

test("buildPackageReadme references jsDelivr and unpkg URLs for the exact version", () => {
  const readme = buildPackageReadme({ name: "@animatix/player", version: "0.3.1" });
  assert.match(readme, /https:\/\/cdn\.jsdelivr\.net\/npm\/@animatix\/player@0\.3\.1\/amx-player\.js/);
  assert.match(readme, /https:\/\/unpkg\.com\/@animatix\/player@0\.3\.1\/amx-player\.js/);
});

test("packNpmPackage dereferences runtime assets and produces a valid npm tarball", () => {
  const tmp = fs.mkdtempSync(path.join(os.tmpdir(), "animatix-pack-npm-"));
  try {
    const runtimeSrc = path.join(tmp, "runtime-real");
    const runtimeLink = path.join(tmp, "runtime-link");
    const stageDir = path.join(tmp, "stage");
    const outDir = path.join(tmp, "dist");

    fs.mkdirSync(path.join(runtimeSrc, "fonts"), { recursive: true });
    fs.writeFileSync(path.join(runtimeSrc, "amx-player.js"), "export const ok = true;\n");
    fs.writeFileSync(path.join(runtimeSrc, "runtime-manifest.json"), '{"schema":1}\n');
    fs.writeFileSync(path.join(runtimeSrc, "fonts", "sample.ttf"), "font-bytes");
    fs.symlinkSync(runtimeSrc, runtimeLink);

    const result = packNpmPackage({
      runtimeDir: runtimeLink,
      stageDir,
      outDir,
      version: "0.1.0",
      name: "@animatix/player",
      skipVerify: true,
    });

    assert.equal(result.tarballName, "animatix-player-0.1.0.tgz");
    assert.ok(fs.existsSync(result.tarballPath));
    assert.ok(fs.statSync(result.tarballPath).size > 0);

    const entries = execFileSync("tar", ["-tzf", result.tarballPath], { encoding: "utf8" })
      .trim()
      .split(/\r?\n/);
    assert.ok(entries.includes("package/package.json"));
    assert.ok(entries.includes("package/README.md"));
    assert.ok(entries.includes("package/LICENSE"));
    assert.ok(entries.includes("package/amx-player.js"));
    assert.ok(entries.includes("package/runtime-manifest.json"));
    assert.ok(entries.includes("package/fonts/sample.ttf"));
  } finally {
    fs.rmSync(tmp, { recursive: true, force: true });
  }
});
