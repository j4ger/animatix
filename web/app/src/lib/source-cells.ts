import type {HighlightRange} from './source-highlight';

const BLOCKED_ROLES = new Set(['string', 'comment', 'cue', 'number']);

function mergeSpans(spans: [number, number][]): [number, number][] {
  if (spans.length <= 1) return spans;
  spans.sort((a, b) => a[0] - b[0] || a[1] - b[1]);
  const merged: [number, number][] = [spans[0]];
  for (let i = 1; i < spans.length; i++) {
    const prev = merged[merged.length - 1];
    const next = spans[i];
    if (next[0] <= prev[1]) {
      prev[1] = Math.max(prev[1], next[1]);
    } else {
      merged.push(next);
    }
  }
  return merged;
}

function isHeaderCandidate(trimmed: string): boolean {
  if (!trimmed.startsWith('#')) return false;
  if (/^#cue(?::|\s*:|$|\s)/.test(trimmed)) return false;
  if (/^#(?:>|\+(?:\d+(?:\.\d+)?|\.\d+)(?:ms|s|b)\b|\+\(|\()/.test(trimmed)) return true;
  if (/^#(?:\d+(?:\.\d+)?|\.\d+)(?:ms|s|b)\b/.test(trimmed)) return true;
  if (/^#[A-Za-z_][A-Za-z0-9_]*[@+\[]/.test(trimmed)) return true;
  if (/^#\s+[A-Za-z_][A-Za-z0-9_]*/.test(trimmed)) return true;
  if (/^#[A-Za-z_][A-Za-z0-9_]*/.test(trimmed)) {
    return !/^#(?:[0-9a-fA-F]{3}|[0-9a-fA-F]{4}|[0-9a-fA-F]{6}|[0-9a-fA-F]{8})(?:\s*(?:$|\/\/))/.test(trimmed);
  }
  return false;
}

// Use the tokenizer's ranges so a timestamp inside a string or comment never
// starts a card, while recovering local `#` headers when parsing fails.
// Whitespace between cards still occupies its original rows.
export function sourceCells(lines: readonly string[], ranges: readonly HighlightRange[]) {
  const keyframes = new Set(
    ranges.filter(([, , role]) => role === 'keyframe' || role.startsWith('keyframe.')).map(([start]) => start),
  );
  const blocked = mergeSpans(
    ranges
      .filter(([, , role]) => BLOCKED_ROLES.has(role))
      .map(([start, end]): [number, number] => [start, end]),
  );

  const starts = [{line: 0, keyframe: false}];
  let offset = 0;
  let blockIndex = 0;

  for (const [line, text] of lines.entries()) {
    const trimmed = text.trimStart();
    const indent = text.length - trimmed.length;
    const pos = offset + indent;

    while (blockIndex < blocked.length && blocked[blockIndex][1] <= pos) {
      blockIndex++;
    }
    const insideBlocked = blockIndex < blocked.length && blocked[blockIndex][0] <= pos;

    if (keyframes.has(pos) || (!insideBlocked && isHeaderCandidate(trimmed))) {
      if (line === 0) starts[0].keyframe = true;
      else starts.push({line, keyframe: true});
    }
    offset += text.length + 1;
  }

  return starts.map(({line: start, keyframe}, index) => {
    const next = starts[index + 1]?.line ?? lines.length;
    let end = next;
    while (end > start + 1 && !lines[end - 1].trim()) end--;
    return {start, end, next, keyframe};
  });
}
