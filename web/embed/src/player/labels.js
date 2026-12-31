import en from "../locales/en.ftl";
import zh from "../locales/zh-Hans.ftl";

const controlLabels = {
  playback: "web-player-controls",
  play: "web-client-play",
  pause: "web-client-pause",
  replay: "web-client-replay",
  retry: "web-client-retry",
  timeline: "web-player-timeline",
  speed: "web-player-speed",
  scene: "web-player-scene",
  graphicsUnavailable: "web-player-graphics-unavailable",
  frameIssue: "web-player-frame-issue",
  loadFailed: "web-player-load-failed",
  recoveryFailed: "web-player-recovery-failed",
  hudKeyframePrev: "web-player-hud-keyframe-prev",
  hudKeyframeNext: "web-player-hud-keyframe-next",
  hudBlackout: "web-player-hud-blackout",
  hudResume: "web-player-hud-resume",
  hudSkipBack: "web-player-hud-skip-back",
  hudSkipForward: "web-player-hud-skip-forward",
  hudEnd: "web-player-hud-end",
  hudCopiedReport: "web-player-hud-copied-report",
  hudStart: "web-player-hud-start",
  hudStepNext: "web-player-hud-step-next",
  hudRestart: "web-player-hud-restart",
  hudEndStep: "web-player-hud-end-step",
  hudStepLabel: "web-player-hud-step-label",
  hudPaused: "web-player-hud-paused",
};

function labels(preferred) {
  return Object.fromEntries(Object.entries(controlLabels).map(([name, id]) => [
    name, preferred[id] ?? en[id] ?? id,
  ]));
}

const english = labels(en);
const chinese = labels(zh);

export function playerLabels(locale = "") {
  return /^zh(?:-|$)/i.test(locale) ? chinese : english;
}
