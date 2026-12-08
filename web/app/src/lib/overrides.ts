const sceneParameters: Record<string, Record<string, readonly number[]>> = {
  'sideways-circle': { view_mode: [0, 1, 2], harmonics: [1, 2, 3] },
  'micro-rhythm': { delay: [0.02, 0.04, 0.06, 0.08, 0.1, 0.12, 0.14, 0.16, 0.18, 0.2], spin: [0, 15, 30, 45, 60, 75, 90] },
  'micro-formula': { freq: [1, 1.5, 2, 2.5, 3, 3.5, 4, 4.5, 5], amp: [0.4, 0.6, 0.8, 1, 1.2, 1.4, 1.6, 1.8, 2] },
  'micro-section': { cut: [-40, -30, -20, -10, 0, 10, 20, 30, 40], pitch: [10, 15, 20, 24, 25, 30, 35, 40, 45] },
  'micro-optics': { glow: [0.2, 0.4, 0.6, 0.75, 0.8, 1, 1.2, 1.4, 1.6], frost: [0, 2, 4, 6, 8, 10, 12, 14, 16, 18] },
  'ripple-and-cascade': { start_pattern: [0, 1] },
  'when-waves-meet': { phase_degrees: [0, 90, 180] },
  'quiet-carriage': { speaker_level: [0.5, 1] },
  'rain-umbrella': { run_speed: [1, 2, 4] },
  'give-it-a-beat': { beat: [0.06, 0.12, 0.2], diagonal: [0, 1], stress: [0, 1, 2, 3] },
};

const parameterNames = Object.values(sceneParameters).flatMap(Object.keys);
export const parameterQueryNames = [...parameterNames, 'preset'];

export function canonicalSceneId(id: string) {
  if (id === 'label-spacing') return 'compose';
  return id === 'one-rule-many-forms' ? 'ripple-and-cascade' : id;
}

function defaultPattern(name: string) {
  return new RegExp('^let ' + name + ' = ([^\\r\\n]+)', 'm');
}

export function numericDefault(source: string, name: string) {
  const value = defaultPattern(name).exec(source)?.[1].split('//')[0].trim();
  return value ? Number(value) : NaN;
}

/** Change a declared numeric default in the canonical, editable AMX. */
export function withOverride(source: string, name: string, value: number): string {
  if (!parameterNames.includes(name) || !Number.isFinite(value)) throw Error('Unsupported scene preset');
  const pattern = defaultPattern(name);
  if (!pattern.test(source)) throw Error(`Source has no ${name} default`);
  return source.replace(pattern, `let ${name} = ${value}`);
}

export function overridesFor(id: string, query: URLSearchParams): [string, number][] {
  const result: [string, number][] = [];
  for (const [name, allowed] of Object.entries(sceneParameters[canonicalSceneId(id)] ?? {})) {
    const raw = (query.get(name) ?? (name === 'start_pattern' ? query.get('preset') : null))?.trim();
    if (raw && allowed.includes(Number(raw))) result.push([name, Number(raw)]);
  }
  return result;
}
