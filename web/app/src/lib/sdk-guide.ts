const scriptTag =
  '<script type="module" src="https://amx.j4ger.dev/runtime/amx-player.js"></script>';

export const localServerCommand = 'python3 -m http.server --bind 127.0.0.1 8000';

export const embedExample = `<!doctype html>
<html lang="en">
<head>
  <meta charset="utf-8">
  <meta name="viewport" content="width=device-width, initial-scale=1">
  ${scriptTag}
  <style>
    amx-player { display: block; max-width: 720px; }
  </style>
</head>
<body>
  <amx-player src="./scrub.amx" title="Moving tile" controls></amx-player>
</body>
</html>`;

export const cueExample = `<!doctype html>
<html lang="en">
<head>
  <meta charset="utf-8">
  <meta name="viewport" content="width=device-width, initial-scale=1">
  ${scriptTag}
  <style>
    amx-player { display: block; max-width: 720px; margin-bottom: 12px; }
    button[aria-current="true"] { outline: 2px solid currentColor; font-weight: 600; }
  </style>
</head>
<body>
  <amx-player id="tile" src="./scrub.amx" title="Moving tile" controls eager></amx-player>
  <button type="button" data-cue="start" disabled>Show start</button>
  <button type="button" data-cue="middle" disabled>Show middle</button>
  <p id="status" role="status"></p>

  <script type="module">
    const player = document.querySelector('#tile');
    const buttons = document.querySelectorAll('[data-cue]');
    const status = document.querySelector('#status');

    function highlight(cue) {
      for (const button of buttons) {
        if (button.dataset.cue === cue?.id) button.setAttribute('aria-current', 'true');
        else button.removeAttribute('aria-current');
      }
    }

    // 1. Enable controls once the scene finishes loading
    player.addEventListener('amxready', () => {
      highlight(player.activeCue);
      status.textContent = '';
      for (const button of buttons) button.disabled = false;
    });

    player.addEventListener('amxerror', ({ detail }) => {
      for (const button of buttons) button.disabled = true;
      status.textContent = detail.message;
    });

    // 2. Keep the active button synced during playback or scrubbing
    player.addEventListener('amxcuechange', ({ detail }) => {
      highlight(detail.cue);
    });

    // 3. Look up the cue timestamp at click time so edits in AMX need no HTML change
    for (const button of buttons) {
      button.addEventListener('click', () => {
        const cue = player.timelineMarkers.find(
          (m) => m.kind === 'cue' && m.id === button.dataset.cue,
        );
        if (!cue) {
          status.textContent = \`Cue not found: \${button.dataset.cue}\`;
          return;
        }
        status.textContent = '';
        player.pause();
        player.seek(cue.t);
      });
    }
  </script>
</body>
</html>`;

export const presentationExample = `<amx-player
  src="./scrub.amx"
  title="Moving tile"
  presentation
  controls
></amx-player>`;

export const presentationCustomControlsExample = `const player = document.querySelector('amx-player');

player.addEventListener('amxready', () => {
  document.querySelector('#prev').addEventListener('click', () => player.stepPrev());
  document.querySelector('#next').addEventListener('click', () => player.stepNext());
}, { once: true });`;

export const runtimeApiExample = `// Update declared numeric inputs at frame time (no rebuild)
player.setInputs({ damping: 0.25, speed: 1.5 });

// Rebuild the scene with new top-level variable overrides
await player.setVars({ target_fstop: 2.8 });

// Rebuild from edited AMX source; keeps the last good scene on error
await player.applySource(editor.value);`;
