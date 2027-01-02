import {readFileSync} from 'node:fs';
import {registerHooks, stripTypeScriptTypes} from 'node:module';
import {fileURLToPath} from 'node:url';

registerHooks({
  resolve(specifier, context, nextResolve) {
    if (
      context.parentURL?.includes('/web/app/src/') &&
      (specifier.startsWith('./') || specifier.startsWith('../')) &&
      !/\.[a-z]+$/i.test(specifier)
    ) {
      return nextResolve(`${specifier}.ts`, context);
    }
    return nextResolve(specifier, context);
  },
  load(url, context, nextLoad) {
    if (url.endsWith('/web/app/src/lib/content.ts')) {
      const raw = readFileSync(fileURLToPath(url), 'utf8').replaceAll('import.meta.env.BASE_URL', "'/'");
      return {format: 'module', source: stripTypeScriptTypes(raw), shortCircuit: true};
    }
    return nextLoad(url, context);
  },
});
