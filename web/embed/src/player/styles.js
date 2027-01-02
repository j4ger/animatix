import { timelineStyles } from "./timeline.js";

export const playerStyles = `
      :host { display: block; position: relative; overflow: hidden; container-type: inline-size;
              color-scheme: light dark;
              border-radius: var(--amx-player-radius, 8px); background: var(--amx-player-surface, light-dark(#f8f8f5, #0a0f17)); }
      :host(:fullscreen) {
        display: flex; flex-direction: column; justify-content: center;
        width: 100vw; height: 100vh; border-radius: 0; background: #000;
      }
      :host(:fullscreen) .stage {
        flex: 1 1 0; min-height: 0; width: 100%; max-height: 100%; margin: auto;
      }
      ${timelineStyles}
      .stage { position: relative; overflow: hidden; }
      .frame-diagnostic {
        position: absolute; z-index: 4; inset: 8px 8px auto;
        padding: 5px 8px; border-radius: 6px; pointer-events: none;
        background: var(--amx-player-error-bg, light-dark(#fbeae8, #361d1c)); color: var(--amx-player-error-ink, light-dark(#b42318, #ffb6a6));
        font: 12px/1.35 system-ui, sans-serif;
        overflow: hidden; white-space: nowrap; text-overflow: ellipsis;
      }
      .skeleton {
        position: absolute; inset: 0;
        display: flex; align-items: center; justify-content: center;
        background: linear-gradient(120deg,
          var(--amx-player-surface, light-dark(#f8f8f5, #0a0f17)) 40%,
          color-mix(in srgb, var(--amx-player-surface, light-dark(#f8f8f5, #0a0f17)) 90%, var(--amx-player-ink, light-dark(#0d0e10, #e8edf4))) 50%,
          var(--amx-player-surface, light-dark(#f8f8f5, #0a0f17)) 60%);
        background-size: 300% 100%;
        animation: shimmer 2.2s linear infinite;
        color: var(--amx-player-muted, light-dark(#57595e, #98a2b3)); font: 13px/1.4 system-ui, sans-serif;
        transition: opacity 0.28s cubic-bezier(0.2, 0, 0, 1);
      }
      .skeleton.fade-out { opacity: 0; pointer-events: none; }
      .skeleton-badge {
        display: inline-flex; align-items: center; gap: 8px;
        background: color-mix(in srgb, var(--amx-player-surface, light-dark(#f8f8f5, #0a0f17)) 80%, transparent);
        border: 1px solid var(--amx-player-line, light-dark(rgba(13,14,16,0.12), rgba(255,255,255,0.1)));
        border-radius: 20px; padding: 6px 14px; font: 12px system-ui, sans-serif;
        color: var(--amx-player-ink, light-dark(#0d0e10, #e8edf4));
      }
      .skeleton-spinner {
        width: 12px; height: 12px;
        border: 2px solid color-mix(in srgb, var(--amx-player-accent, #ffad08) 25%, transparent);
        border-top-color: var(--amx-player-accent, #ffad08); border-radius: 50%;
        animation: spin 0.8s linear infinite; display: none;
      }
      .skeleton.loading .skeleton-spinner { display: inline-block; }
      @keyframes spin { to { transform: rotate(360deg); } }
      @keyframes shimmer { to { background-position: -300% 0; } }
      canvas { position: absolute; inset: 0; width: 100%; height: 100%;
               display: block; object-fit: contain; }
      .hud-flash {
        position: absolute; left: 50%; top: 50%;
        transform: translate(-50%, -50%) scale(0.85);
        width: 64px; height: 64px; border-radius: 50%;
        background: color-mix(in srgb, var(--amx-player-surface, light-dark(#f8f8f5, #0a0f17)) 84%, transparent);
        border: 1px solid color-mix(in srgb, var(--amx-player-accent, #ffad08) 45%, transparent);
        color: var(--amx-player-accent, #ffad08); display: flex; align-items: center; justify-content: center;
        pointer-events: none; opacity: 0;
        transition: opacity 0.3s ease-out, transform 0.3s cubic-bezier(0.16, 1, 0.3, 1);
        z-index: 5;
      }
      .hud-flash.show { opacity: 1; transform: translate(-50%, -50%) scale(1.15); }
      .hud-flash svg { width: 26px; height: 26px; display: block; }
      .hud-skip {
        position: absolute; top: 50%; transform: translateY(-50%);
        max-width: 80%; overflow: hidden; text-overflow: ellipsis; white-space: nowrap;
        padding: 6px 14px; border-radius: 18px;
        background: color-mix(in srgb, var(--amx-player-surface, light-dark(#f8f8f5, #0a0f17)) 88%, transparent);
        border: 1px solid var(--amx-player-line, rgba(255,255,255,0.15));
        color: var(--amx-player-accent, #ffad08); font: 12px ui-monospace, monospace;
        pointer-events: none; opacity: 0;
        transition: opacity 0.25s, transform 0.25s; z-index: 5;
      }
      .hud-skip.left { left: 10%; }
      .hud-skip.right { right: 10%; }
      .hud-skip.show { opacity: 1; }
      .veil {
        position: absolute; inset: 0; display: flex; flex-direction: column;
        align-items: center; justify-content: center; gap: 10px;
        color: var(--amx-player-muted, light-dark(#57595e, #98a2b3)); font: 13px/1.4 system-ui, sans-serif;
        background: color-mix(in srgb, var(--amx-player-surface, light-dark(#f8f8f5, #0a0f17)) 84%, transparent);
        opacity: 0; transition: opacity .3s;
        pointer-events: none; text-align: center; padding: 16px;
      }
      .veil.show { opacity: 1; pointer-events: auto; }
      .veil.error {
        color: var(--amx-player-error-ink, light-dark(#b42318, #ffb6a6));
        background: color-mix(in srgb, var(--amx-player-error-bg, light-dark(#fbeae8, #361d1c)) 90%, transparent);
      }
      .veil .retry-btn {
        margin-top: 8px; padding: 6px 16px; border-radius: 6px;
        border: 1px solid var(--amx-player-line, rgba(255,255,255,0.25));
        background: var(--amx-player-highlight, rgba(255,173,8,0.14));
        color: var(--amx-player-ink, light-dark(#0d0e10, #e8edf4)); cursor: pointer; font: 12px system-ui, sans-serif;
        transition: background 0.15s, border-color 0.15s;
      }
      .veil .retry-btn:hover {
        border-color: var(--amx-player-accent, #ffad08);
        background: color-mix(in srgb, var(--amx-player-accent, #ffad08) 24%, transparent);
      }
      .veil .retry-btn:focus-visible { outline: 2px solid var(--amx-player-accent, #ffad08); outline-offset: 2px; }
      .playbtn {
        position: absolute; left: 50%; top: 50%;
        transform: translate(-50%, -50%);
        width: 52px; height: 52px; border-radius: 50%;
        border: 1px solid color-mix(in srgb, var(--amx-player-accent, #ffad08) 50%, transparent);
        background: color-mix(in srgb, var(--amx-player-accent, #ffad08) 14%, transparent);
        color: var(--amx-player-accent, #ffad08); cursor: pointer; display: none;
        align-items: center; justify-content: center; padding: 0;
      }
      .playbtn.show { display: flex; }
      .playbtn svg { display: block; }
      .strip {
        flex: none;
        border-top: 1px solid var(--amx-player-line, rgba(255,255,255,.07));
        background: var(--amx-player-surface, light-dark(#f8f8f5, #0a0f17));
        user-select: none; -webkit-user-select: none;
      }
      :is(.strip, .track):focus-visible { outline: 2px solid var(--amx-player-accent, #ffad08); outline-offset: -2px; border-radius: 6px; }
      .strip-btn {
        width: 36px; height: 36px; flex: none;
        border: none; border-radius: 8px; background: none;
        color: var(--amx-player-muted, #c7cfd9); cursor: pointer; padding: 0;
        display: flex; align-items: center; justify-content: center;
        transition: background 0.15s, color 0.15s;
      }
      .strip-btn:hover { background: var(--amx-player-highlight, rgba(255,255,255,.14)); color: var(--amx-player-ink, light-dark(#0d0e10, #e8edf4)); }
      .strip-btn:focus-visible { outline: 2px solid var(--amx-player-accent, #ffad08); }
      .strip-btn svg { width: 18px; height: 18px; display: block; }
      .track { touch-action: none; }
      .stage.blackout canvas { opacity: 0 !important; }
      .scrub-pill {
        position: absolute; bottom: 100%;
        left: clamp(3.5rem, var(--amx-peek-position, 50%), calc(100% - 3.5rem));
        transform: translate(-50%, -12px);
        background: var(--amx-player-surface, rgba(10,15,23,0.92)); border: 1px solid var(--amx-player-line, rgba(255,255,255,0.18));
        box-shadow: 0 4px 12px rgba(0,0,0,0.4);
        color: var(--amx-player-ink, light-dark(#0d0e10, #e8edf4)); font: 11px/1.3 ui-monospace, monospace;
        padding: 3px 8px; border-radius: 6px; white-space: nowrap;
        pointer-events: none; opacity: 0; transition: opacity 0.15s;
        z-index: 10;
      }
      .scrub-pill.show { opacity: 1; }
      .chip {
        flex: none;
        color: var(--amx-player-muted, #c7cfd9); font: 12px ui-monospace, monospace; white-space: nowrap;
        font-variant-numeric: tabular-nums;
        background: var(--amx-player-highlight, rgba(5,8,12,.55)); border-radius: 6px; padding: 3px 8px;
        pointer-events: none;
      }
      .chip.dbg {
        color: var(--amx-player-ink, light-dark(#0d0e10, #e8edf4));
        background: color-mix(in srgb, var(--amx-player-surface, light-dark(#f8f8f5, #0a0f17)) 88%, transparent);
        border: 1px solid var(--amx-player-line, rgba(255,255,255,0.14));
        white-space: normal;
      }
      .speed {
        flex: none; width: 44px; height: 36px;
        border: none; border-radius: 8px; background: none;
        color: var(--amx-player-muted, #c7cfd9); cursor: pointer; padding: 0;
        font: 12px ui-monospace, monospace;
        display: flex; align-items: center; justify-content: center;
      }
      .speed:hover { background: var(--amx-player-highlight, rgba(255,255,255,.14)); color: var(--amx-player-ink, light-dark(#0d0e10, #e8edf4)); }
      .speed:focus-visible { outline: 2px solid var(--amx-player-accent, #ffad08); }
      @media (pointer: coarse) {
        .strip-btn { width: 44px; height: 44px; }
        .strip-btn svg { width: 22px; height: 22px; }
        .speed { width: 48px; height: 44px; }
        .scrub-pill {
          transform: translate(-50%, -46px);
          font-size: 13px; padding: 5px 10px; border-radius: 8px;
        }
      }
      @container (max-width: 28rem) {
        .chip { font-size: 11px; padding: 2px 6px; }
      }
    `;
