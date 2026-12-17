const sceneParameters: Record<string, Record<string, readonly number[]>> = {
  'camera-lens': { target_fstop: [2.8, 5.6, 8] },
  'micro-physics': {
    damping: [0, 0.05, 0.1, 0.15, 0.2, 0.25, 0.3, 0.35, 0.4, 0.45, 0.5, 0.55, 0.6, 0.65, 0.7, 0.75, 0.8, 0.85, 0.9, 0.95, 1, 1.05, 1.1, 1.15, 1.2, 1.25, 1.3, 1.35, 1.4, 1.45, 1.5],
    restitution: [0.3, 0.32, 0.34, 0.36, 0.38, 0.4, 0.42, 0.44, 0.46, 0.48, 0.5, 0.52, 0.54, 0.56, 0.58, 0.6, 0.62, 0.64, 0.66, 0.68, 0.7, 0.72, 0.74, 0.76, 0.78, 0.8, 0.82, 0.84, 0.86, 0.88, 0.9, 0.92, 0.94, 0.96, 0.98],
  },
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
