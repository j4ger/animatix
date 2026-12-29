export interface AmxToken {
  text: string;
  role?: string;
}

// Synced with `crates/animatix-syntax/src/builtins.rs` (`KEYWORDS`) plus boolean/null literals;
// verified by `tools/quality/ecs-guardrails.py` and `web/app/tests/amx-static-highlight.test.mjs`.
export const KEYWORDS = new Set([
  'config',
  'import',
  'as',
  'let',
  'pub',
  'type',
  'component',
  'fn',
  'return',
  'sequence',
  'stagger',
  'always',
  'evolve',
  'state',
  'for',
  'in',
  'if',
  'else',
  'match',
  'play',
  'hex_color',
  'true',
  'false',
  'null',
]);

const ENUM_LITERALS = new Set([
  'in_out',
  'ease_in',
  'ease_out',
  'linear',
  'spring',
  'auto',
  'center',
  'left',
  'right',
  'top',
  'bottom',
  'start',
  'end',
  'bold',
  'semibold',
  'medium',
  'normal',
  'italic',
  'screen',
  'multiply',
  'none',
]);

const TOKEN_RE =
  /\/\/[^\n]*|"(?:\\.|[^"\\])*"|#[a-zA-Z_][\w-]*(?::[\w.-]+)?|#>?-?\d+(?:\.\d+)?(?:ms|s|b)\b|#[0-9a-fA-F]{3,8}\b|\b\d+(?:\.\d+)?(?:ms|s|b|deg|%)?\b|\b[A-Za-z_]\w*\b/g;

export function tokenizeAmx(source: string): AmxToken[] {
  const tokens: AmxToken[] = [];
  let cursor = 0;

  for (const match of source.matchAll(TOKEN_RE)) {
    const start = match.index ?? 0;
    const text = match[0];

    if (start > cursor) {
      tokens.push({text: source.slice(cursor, start)});
    }

    let role: string | undefined;
    if (text.startsWith('//')) {
      role = 'comment';
    } else if (text.startsWith('"')) {
      role = 'string';
    } else if (text.startsWith('#>')) {
      role = 'keyframe';
    } else if (text.startsWith('#')) {
      if (/^#[0-9a-fA-F]{3,8}$/.test(text)) {
        role = 'number';
      } else if (/^#-?\d+(?:\.\d+)?(?:ms|s|b)$/.test(text)) {
        role = 'keyframe';
      } else {
        role = 'cue';
      }
    } else if (/^\d/.test(text)) {
      role = 'number';
    } else if (KEYWORDS.has(text)) {
      role = 'keyword';
    } else if (/^[A-Z]/.test(text)) {
      role = 'type';
    } else {
      const after = source.slice(start + text.length);
      if (/^\s*:(?!:)/.test(after)) {
        const beforeLine = source.slice(source.lastIndexOf('\n', start - 1) + 1, start);
        const isActorDecl = beforeLine.trim() === '' && /^\s*:\s*[A-Z]/.test(after);
        role = isActorDecl ? 'label' : 'property';
      } else if (ENUM_LITERALS.has(text)) {
        role = 'enum_member';
      }
    }

    tokens.push(role ? {text, role} : {text});
    cursor = start + text.length;
  }

  if (cursor < source.length) {
    tokens.push({text: source.slice(cursor)});
  }

  return tokens;
}
