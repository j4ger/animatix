export const insertionId = 'insertion-sort';

const moves = [
  {id: 'five', label: 'Shift 5', targets: ['sorted[2].at', 'five.at']},
  {id: 'four', label: 'Shift 4', targets: ['sorted[1].at', 'four.at']},
  {id: 'key', label: 'Insert 3', targets: ['key.at']},
];

const CUE_ABS = /^\s*#((?:\d+(?:\.\d+)?|\.\d+)(ms|s))\b(?:\s*\[([^\]]*)\])?\s*(?:\/\/.*)?$/;
const CUE_REL_PREV = /^\s*#(\+((?:\d+(?:\.\d+)?|\.\d+)(ms|s)))\b(?:\s*\[([^\]]*)\])?\s*(?:\/\/.*)?$/;
const CUE_REL_END = /^\s*#(>(?:(-)?((?:\d+(?:\.\d+)?|\.\d+)(ms|s)))?)(?:\s*\[([^\]]*)\])?\s*(?:\/\/.*)?$/;

function toMs(raw: string, unit: string): number {
  return Math.round(Number(raw) * (unit === 'ms' ? 1 : 1000));
}

function stripLineComment(line: string): string {
  let quote: string | null = null;
  let escaped = false;
  for (let i = 0; i < line.length; i++) {
    const ch = line[i];
    if (quote !== null) {
      if (escaped) {
        escaped = false;
      } else if (ch === '\\') {
        escaped = true;
      } else if (ch === quote) {
        quote = null;
      }
      continue;
    }
    if (ch === '"' || ch === "'") {
      quote = ch;
    } else if (ch === '/' && line[i + 1] === '/') {
      return line.slice(0, i);
    }
  }
  return line;
}

function parseDurationUnit(raw: string): number | null {
  const match = /^((?:\d+(?:\.\d+)?|\.\d+))(ms|s)$/.exec(raw.trim());
  return match ? toMs(match[1], match[2]) : null;
}

function parseModifierBracket(bracket: string): {durMs: number | null; delayMs: number} {
  let durMs: number | null = null;
  let delayMs = 0;
  for (const part of bracket.split(',')) {
    const trimmed = part.trim();
    if (!trimmed) continue;
    const kv = /^([A-Za-z_][A-Za-z0-9_]*)\s*:\s*(.+)$/.exec(trimmed);
    if (kv) {
      const key = kv[1];
      const val = kv[2].trim();
      if (key === 'duration') {
        const ms = parseDurationUnit(val);
        if (ms !== null) durMs = ms;
      } else if (key === 'delay') {
        const ms = parseDurationUnit(val);
        if (ms !== null) delayMs = ms;
      }
    } else if (durMs === null) {
      const ms = parseDurationUnit(trimmed);
      if (ms !== null) durMs = ms;
    }
  }
  return {durMs, delayMs};
}

function extractTrailingModifier(code: string): {durMs: number | null; delayMs: number} | null {
  const trimmed = code.trimEnd();
  if (!trimmed.endsWith(']')) return null;
  let depth = 0;
  let quote: string | null = null;
  let escaped = false;
  let open = -1;
  for (let i = 0; i < trimmed.length; i++) {
    const ch = trimmed[i];
    if (quote !== null) {
      if (escaped) {
        escaped = false;
      } else if (ch === '\\') {
        escaped = true;
      } else if (ch === quote) {
        quote = null;
      }
      continue;
    }
    if (ch === '"' || ch === "'") {
      quote = ch;
    } else if (ch === '[') {
      if (depth === 0) open = i;
      depth++;
    } else if (ch === ']') {
      depth--;
    }
  }
  if (depth !== 0 || open < 0) return null;
  const before = trimmed.slice(0, open);
  // Require `=` or `)` before the trailing `[...]` so actor declarations or `target[i]` aren't mistaken.
  if (!before.includes('=') && !before.trimEnd().endsWith(')')) return null;
  return parseModifierBracket(trimmed.slice(open + 1, -1));
}

function parseStatementTiming(
  line: string,
  blockDefaultDurMs: number | null,
): {durMs: number; delayMs: number} | null {
  const code = stripLineComment(line).trim();
  if (!code) return null;
  const trailing = extractTrailingModifier(code);
  if (trailing) {
    return {
      durMs: trailing.durMs ?? (blockDefaultDurMs ?? 0),
      delayMs: trailing.delayMs,
    };
  }
  // Legacy action calls such as `fade_in(target: x, duration: 1s, delay: 200ms)`.
  const legacyDur = /\bduration\s*:\s*((?:\d+(?:\.\d+)?|\.\d+))(ms|s)\b/.exec(code);
  const legacyDelay = /\bdelay\s*:\s*((?:\d+(?:\.\d+)?|\.\d+))(ms|s)\b/.exec(code);
  if (legacyDur || legacyDelay) {
    return {
      durMs: legacyDur ? toMs(legacyDur[1], legacyDur[2]) : (blockDefaultDurMs ?? 0),
      delayMs: legacyDelay ? toMs(legacyDelay[1], legacyDelay[2]) : 0,
    };
  }
  // Plain assignment or action call without explicit `[...]` inherits block default duration if present.
  if (blockDefaultDurMs !== null && (code.includes('=') || code.endsWith(')'))) {
    return {durMs: blockDefaultDurMs, delayMs: 0};
  }
  return null;
}

type ResolvedCue = {line: number; label: string; time: number; blockDefaultDurMs: number | null};

function resolveCues(source: string): ResolvedCue[] {
  const cues: ResolvedCue[] = [];
  let prevCueStartMs = 0;
  let prevBlockMaxEndMs = 0;
  let activeStartMs: number | null = null;
  let activeMaxEndMs = 0;
  let activeDefaultDurMs: number | null = null;
  let inMultilineBlock: string | null = null;

  for (const [index, line] of source.split('\n').entries()) {
    const trimmed = line.trim();
    if (inMultilineBlock !== null) {
      if (trimmed.includes(inMultilineBlock)) inMultilineBlock = null;
      continue;
    }
    if (trimmed.includes('$$')) {
      const count = trimmed.split('$$').length - 1;
      if (count % 2 === 1) inMultilineBlock = '$$';
    } else if (trimmed.includes('r#"') && !trimmed.includes('"#')) {
      inMultilineBlock = '"#';
    }

    let label: string | null = null;
    let startMs: number | null = null;
    let bracketRaw: string | undefined;

    let match = CUE_ABS.exec(line);
    if (match) {
      label = match[1];
      const numStr = match[1].slice(0, match[1].length - match[2].length);
      startMs = toMs(numStr, match[2]);
      bracketRaw = match[3];
    } else if ((match = CUE_REL_PREV.exec(line))) {
      label = match[1];
      const numStr = match[2].slice(0, match[2].length - match[3].length);
      startMs = prevCueStartMs + toMs(numStr, match[3]);
      bracketRaw = match[4];
    } else if ((match = CUE_REL_END.exec(line))) {
      label = match[1];
      const prevEnd = activeStartMs !== null ? activeMaxEndMs : prevBlockMaxEndMs;
      if (match[3]) {
        const numStr = match[3].slice(0, match[3].length - match[4].length);
        const offsetMs = toMs(numStr, match[4]);
        startMs = Math.max(0, prevEnd + (match[2] === '-' ? -offsetMs : offsetMs));
      } else {
        startMs = Math.max(0, prevEnd);
      }
      bracketRaw = match[5];
    }

    if (startMs !== null && label !== null) {
      if (activeStartMs !== null) {
        prevCueStartMs = activeStartMs;
        prevBlockMaxEndMs = activeMaxEndMs;
      }
      activeStartMs = startMs;
      activeMaxEndMs = startMs;
      activeDefaultDurMs = bracketRaw ? parseModifierBracket(bracketRaw).durMs : null;
      cues.push({line: index + 1, label, time: startMs / 1000, blockDefaultDurMs: activeDefaultDurMs});
      continue;
    }

    if (activeStartMs !== null) {
      const timing = parseStatementTiming(line, activeDefaultDurMs);
      if (timing) {
        activeMaxEndMs = Math.max(activeMaxEndMs, activeStartMs + timing.delayMs + timing.durMs);
      }
    }
  }
  return cues;
}

// This editor marks literal, absolute, and relative (#+ / #>) AMX keyframe times.
export function sourceCues(source: string) {
  return resolveCues(source).map(({line, label, time}) => ({line, label, time}));
}

// The final move of each card is the one the inspector follows.
// Read the authored cue, duration and line from the file visible to the visitor.
export function insertionSteps(source: string) {
  const lines = source.split('\n');
  const cues = resolveCues(source);
  return moves.flatMap(move => {
    const index = lines.findLastIndex(line =>
      move.targets.some(target => line.trimStart().startsWith(target + ' =')));
    if (index < 0) return [];
    const cue = cues.findLast(cue => cue.line <= index);
    if (!cue) return [];
    const trailing = extractTrailingModifier(stripLineComment(lines[index]));
    const durMs = trailing?.durMs ?? (cue.blockDefaultDurMs ?? 0);
    return [{...move, start: cue.time, duration: durMs / 1000, line: index + 1, code: lines[index].trim()}];
  });
}
