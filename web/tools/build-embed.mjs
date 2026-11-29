// npm run build:embed (from web/tools) emits web/embed/amx-player.js.
// Run check-embed-globals.mjs first: esbuild accepts missing core bindings.
import { execFileSync } from "node:child_process";
import * as esbuild from "esbuild";
import { compileLabels } from "./fluent-labels.mjs";

execFileSync(process.execPath, ["check-embed-globals.mjs"], { stdio: "inherit" });

const fluentLabels = {
  name: "fluent-labels",
  setup(build) {
    build.onLoad({ filter: /\.ftl$/ }, ({ path }) => ({
      contents: JSON.stringify(compileLabels(path)),
      loader: "json",
    }));
  },
};

await esbuild.build({
  entryPoints: ["../embed/src/amx-player.js"],
  outfile: "../embed/amx-player.js",
  bundle: true,
  format: "esm",
  minify: true,
  target: "es2022",
  plugins: [fluentLabels],
});

console.log("embed bundle ready: web/embed/amx-player.js");
