// Catch unmatched bare core.js export names that esbuild would leave as free
// globals (e.g. qualityStep once failed only at runtime). Accept a module's
// `const { … } = core;` binding or `core.<name>` access.
//
// For mutable exports use `core.<name>` at the use site: destructuring
// snapshots the value. This check does not distinguish mutable bindings.
import fs from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";

const here = path.dirname(fileURLToPath(import.meta.url));
const srcRoot = path.join(here, "..", "embed", "src");

function stripCommentsAndStrings(source) {
  // A regex scan, not a parser: strip comments and quoted bodies, including
  // whole templates. References only in template substitutions are unchecked.
  return source
    .replace(/\/\*[\s\S]*?\*\//g, " ")
    .replace(/\/\/[^\n]*/g, " ")
    .replace(/`(?:\\.|[^`\\])*`/g, "``")
    .replace(/"(?:\\.|[^"\\])*"/g, '""')
    .replace(/'(?:\\.|[^'\\])*'/g, "''");
}

function coreExports(coreSource) {
  const match = coreSource.match(/export\s*\{([\s\S]*?)\};/);
  if (!match) throw new Error("core.js: could not find the `export { … };` list");
  return match[1]
    .split(",")
    .map((name) => name.trim())
    .filter(Boolean);
}

const files = [];
(function walk(dir) {
  for (const entry of fs.readdirSync(dir, { withFileTypes: true })) {
    const full = path.join(dir, entry.name);
    if (entry.isDirectory()) walk(full);
    else if (entry.name.endsWith(".js") && full !== path.join(srcRoot, "player", "core.js")) files.push(full);
  }
})(srcRoot);

const core = fs.readFileSync(path.join(srcRoot, "player", "core.js"), "utf8");
const exports_ = coreExports(core);

const problems = [];
for (const file of files) {
  const raw = fs.readFileSync(file, "utf8");
  const source = stripCommentsAndStrings(raw);
  const destructured = new Set(
    (source.match(/const\s*\{([\s\S]*?)\}\s*=\s*core;/) ?? [, ""])[1]
      .split(",")
      .map((name) => name.trim())
      .filter(Boolean),
  );
  for (const name of exports_) {
    if (destructured.has(name)) continue;
    if (new RegExp(`core\\s*\\.\\s*${name}\\b`).test(source)) continue;
    if (new RegExp(`(?<![\\w.$])${name}(?![\\w$])`).test(source)) {
      problems.push(`${path.relative(here, file)} uses core export '${name}' without destructuring or core.${name}`);
    }
  }
}

if (problems.length) {
  console.error("embed source check failed:");
  for (const problem of problems) console.error(`  ${problem}`);
  process.exit(1);
}
console.log(`embed source check ok (${files.length} module(s), ${exports_.length} core exports)`);