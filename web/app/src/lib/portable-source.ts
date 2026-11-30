// The published module is declaration-only so it can travel with an AMX draft.
const sharedLayoutImport = /^[\t ]*import[\t ]+"\.\.\/templates\/layout\.amx"[\t ]*(?=\r?$)/m;

export function withSharedLayout(source: string, layout: string): string {
  return source.replace(sharedLayoutImport, () => layout.trimEnd());
}

export type SourceDependencies = {modules: readonly string[]; assets: readonly string[]};

export function downloadFilename(id: string, edited: boolean) {
  return `${id}${edited ? '-edited' : ''}.amx`;
}

export function externalDownloadFiles(
  source: string,
  dependencies: SourceDependencies,
  sourceUrl: string,
  layoutInlined: boolean,
) {
  const base = new URL(sourceUrl);
  const layoutUrl = new URL('../templates/layout.amx', base).href;
  const files = new Map<string, string>();
  const add = (path: string, module: boolean) => {
    try {
      const url = new URL(path, base);
      if (module && layoutInlined && sharedLayoutImport.test(source) && url.href === layoutUrl) return;
      if (url.protocol === 'data:') return;
      const display = url.origin !== base.origin ? url.origin + url.pathname
        : module && !path.startsWith('//') && !/^[a-z]+:/i.test(path) ? path.split(/[?#]/, 1)[0] : url.pathname;
      if (!files.has(url.href)) files.set(url.href, display);
    } catch {
      if (!files.has(path)) files.set(path, path);
    }
  };
  for (const module of dependencies.modules) add(module, true);
  for (const asset of dependencies.assets) add(asset, false);
  return [...files.values()];
}
