// Contracts name the artifact and user action, not legacy directories.
export function contracts(suite, depth = 'critical') {
  if (!['critical', 'deep'].includes(depth)) throw new Error(`Unknown smoke depth: ${depth}`);
  if (suite === 'sdk') return ['shapes', 'text', 'svg', 'video', 'shared', 'imports', 'cues'].map(name => ({
    path: `/dev/smoke/?case=${name}`, action: 'fixture', name,
    players: name === 'shared' ? 2 : 1, fonts: name === 'text',
    motion: name === 'shapes' || name === 'shared' || name === 'imports',
    modules: name === 'imports' ? ['palette.amx', 'tokens.amx'] : [],
    paint: name === 'text' ? {color:'#F3F5F7',x:0.5,y:395/720,tolerance:0.08} : name === 'svg' ? {color:'#e5484d',x:0.5,y:0.47,tolerance:0.12} : undefined,
    samples: name === 'video' ? [
      {time: 0.25, paint: {color:'#e04040',x:0.5,y:0.5,tolerance:0.15}},
      {time: 1.5, paint: {color:'#3070e0',x:0.5,y:0.5,tolerance:0.15}},
    ] : undefined,
  }));
  if (suite !== 'site') throw new Error(`Unknown smoke suite: ${suite}`);
  const pages = [
    { path: '/', action: 'preview', players: 1, links: ['/films/camera-lens/', '/showcase/', '/docs/', '/playground/'] },
    { path: '/zh/films/rain-umbrella/', action: 'rain-preset', players: 1 },
    { path: '/docs/', action: 'static', players: 0, links: ['/docs/quickstart/', '/learn/', '/docs/reference/'] },
    { path: '/docs/quickstart/', action: 'static', players: 0, links: ['/docs/', '/playground/'] },
    { path: '/journey/', action: 'story', players: 1 },
    { path: '/learn/make-something-move/', action: 'load', players: 1, motion: true },
    { path: '/learn/techniques/stagger/', action: 'load', players: 1, editSource: {duration: 5.5, stamp: 1} },
    { path: '/showcase/move-the-basis/', action: 'load', players: 1, editSource: {duration: 18, stamp: 1} },
    { path: '/showcase/ripple-and-cascade/', action: 'load', players: 1, preset: true },
    { path: '/showcase/ripple-and-cascade/?check=webgl2', action: 'load', players: 1, backend: 'webgl2' },
    { path: '/showcase/ripple-and-cascade/?check=no-graphics', action: 'graphics-failure', players: 0, forceGraphicsFailure: true, locale: 'en' },
    { path: '/zh/showcase/ripple-and-cascade/?check=no-graphics', action: 'graphics-failure', players: 0, forceGraphicsFailure: true, locale: 'zh-Hans' },
    { path: '/zh/docs/?check=direct-player', action: 'direct-embed', players: 1 },
    { path: '/zh/docs/?check=direct-player-failure', action: 'direct-embed', players: 1, forceGraphicsFailure: true },
    { path: '/playground/?scene=first-move&check=no-graphics', action: 'edit-without-graphics', players: 0, forceGraphicsFailure: true },
    { path: '/playground/?scene=first-move', action: 'edit', players: 1, motion: true },
  ];
  if (depth === 'deep') {
    const editor = pages.pop(); // Keep dirty-editor recovery last: navigation asks before discarding edits.
    for (const id of ['make-room', 'when-waves-meet', 'words-keep-time']) {
      pages.push({path: `/showcase/${id}/`, action: 'load', players: 1});
    }
    for (const id of ['compose-a-scene', 'repeat-with-intent', 'values-drive-motion', 'structure-time', 'finish-and-share']) {
      pages.push({path: `/learn/${id}/`, action: 'load', players: 1});
    }
    for (const id of ['focus', 'labels', 'reveal', 'sketch', 'text-path', 'data-coords', 'mask']) {
      pages.push({path: `/learn/techniques/${id}/`, action: 'load', players: 1});
    }
    pages.push(editor);
  }
  return pages;
}

export function siteBase(value = '/') {
  if (value === '' || value === '/') return '';
  if (!/^\/(?:[A-Za-z0-9_-]+\/)*[A-Za-z0-9_-]+\/?$/.test(value)) throw Error('SITE_BASE must be an absolute URL path prefix');
  return value.replace(/\/$/, '');
}
export function withBase(contract, prefix) {
  return {...contract,base:prefix,path:prefix+contract.path,links:contract.links?.map(path=>prefix+path)};
}
