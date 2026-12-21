import manifest from '../../../../examples/manifest.json' with {type: 'json'};

export interface ExampleManifestEntry {
  readonly id: string;
  readonly kind: 'showcase' | 'labs' | 'learn' | 'reference' | 'comparison';
  readonly public_scene: boolean;
  readonly catalog?: boolean;
  readonly entry: string;
  readonly locales: readonly string[];
  readonly params: Readonly<Record<string, readonly number[]>>;
}

export const exampleEntries: readonly ExampleManifestEntry[] = manifest.entries as unknown as readonly ExampleManifestEntry[];

export const exampleById: ReadonlyMap<string, ExampleManifestEntry> = new Map(
  exampleEntries.map(entry => [entry.id, entry]),
);

export const publicSceneEntries: readonly ExampleManifestEntry[] = exampleEntries.filter(
  entry => entry.public_scene,
);
