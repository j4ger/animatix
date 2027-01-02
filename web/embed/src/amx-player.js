// <amx-player> embeds an .amx scene. See web/README.md (Embedding scenes,
// Live figure editors) for attributes, controls, diagnostics, and scripting.
//
//   <script type="module" src="…/amx-player.js"></script>
//   <amx-player src="./scenes/attention.amx" autoplay loop controls></amx-player>
//
// In presentation mode, #step and #pause stop playback until the presenter
// advances. Click / Space / Right / PageDown / Enter advance (snap if in
// flight); Left / PageUp rewind, f toggles fullscreen, b toggles blackout.
//
// configureRuntime({ backend, manifestUrl }) must precede player loading.
// The default manifest sits beside this module. Auto tries WebGPU, then
// WebGL2. Backend selection locks at initialization because the devices
// and canvas context types are part of the page's runtime setup.

import { AmxPlayerPlayback } from "./player/playback.js";
import { installDebugHud } from "./player/hud.js";

class AmxPlayerElement extends AmxPlayerPlayback {}

if (!customElements.get("amx-player")) {
  customElements.define("amx-player", AmxPlayerElement);
}

// Install at entry so ?amxdebug can report "players 0" without any embed.
installDebugHud();

export { AmxPlayerElement };

export { configureRuntime, debugRuntimeStats, highlightLexical, highlightSource, runtimeBackend, warmupRuntime } from "./player/runtime.js";

export { checkSourceProject } from "./player/source-project.js";
