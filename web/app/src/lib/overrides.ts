import manifest from '../../../../examples/manifest.json' with {type: 'json'};

interface ManifestEntryWithParams {
  readonly id: string;
  readonly params?: Readonly<Record<string, readonly number[]>>;
}

const manifestEntries = manifest.entries as unknown as readonly ManifestEntryWithParams[];

const sceneParameters: Record<string, Readonly<Record<string, readonly number[]>>> = Object.fromEntries(
  manifestEntries
    .filter((entry): entry is ManifestEntryWithParams & {readonly params: Readonly<Record<string, readonly number[]>>} =>
      Boolean(entry.params && Object.keys(entry.params).length > 0),
    )
    .map(entry => [entry.id, entry.params]),
);

const parameterNames = Object.values(sceneParameters).flatMap(Object.keys);
export const parameterQueryNames = [...parameterNames, 'preset'];

export function canonicalSceneId(id: string) {
  if (id === 'label-spacing') return 'compose';
  return id === 'one-rule-many-forms' ? 'ripple-and-cascade' : id;
}

function defaultPattern(name: string) {
  return new RegExp('^let ' + name + ' = ([^\\r\\n]+)', 'm');
}

const SCALAR_WITH_UNIT_RE = /^(-?\d+(?:\.\d+)?)(deg|rad|px|%|ms|s)?$/;

export function numericDefault(source: string, name: string) {
  const value = defaultPattern(name).exec(source)?.[1].split('//')[0].trim();
  if (!value) return NaN;
  const match = SCALAR_WITH_UNIT_RE.exec(value);
  return match ? Number(match[1]) : Number(value);
}

/** Change a declared numeric default in the canonical, editable AMX. */
export function withOverride(source: string, name: string, value: number): string {
  if (!parameterNames.includes(name) || !Number.isFinite(value)) throw Error('Unsupported scene preset');
  const pattern = defaultPattern(name);
  if (!pattern.test(source)) throw Error(`Source has no ${name} default`);
  return source.replace(pattern, (_full, raw: string) => {
    const commentIndex = raw.indexOf('//');
    const codePart = commentIndex === -1 ? raw : raw.slice(0, commentIndex);
    const trimmed = codePart.trim();
    const unit = SCALAR_WITH_UNIT_RE.exec(trimmed)?.[2] ?? '';
    const trailing = commentIndex === -1 ? '' : raw.slice(codePart.trimEnd().length);
    return `let ${name} = ${value}${unit}${trailing}`;
  });
}

export function overridesFor(id: string, query: URLSearchParams): [string, number][] {
  const result: [string, number][] = [];
  for (const [name, allowed] of Object.entries(sceneParameters[canonicalSceneId(id)] ?? {})) {
    const raw = (query.get(name) ?? (name === 'start_pattern' ? query.get('preset') : null))?.trim();
    if (raw && allowed.includes(Number(raw))) result.push([name, Number(raw)]);
  }
  return result;
}
