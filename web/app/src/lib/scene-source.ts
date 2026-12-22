import {exampleById} from './examples-manifest';

const sources = {
  ...import.meta.glob<string>('../../../../examples/{showcase,labs,learn}/*.amx', {
    query: '?raw',
    import: 'default',
    eager: true,
  }),
  ...import.meta.glob<string>('../../../../examples/comparisons/**/*.amx', {
    query: '?raw',
    import: 'default',
    eager: true,
  }),
};

export function sceneSource(id: string): string {
  const entry = exampleById.get(id);
  const source = entry ? sources[`../../../../examples/${entry.entry}`] : undefined;
  if (source === undefined) throw new Error(`Missing AMX source for ${id}`);
  return source;
}
