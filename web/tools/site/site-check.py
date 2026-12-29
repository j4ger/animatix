#!/usr/bin/env python3
"""Check the generated site and its public scenes."""
import argparse
import hashlib
import json
import os
from html.parser import HTMLParser
from pathlib import Path
from urllib.parse import unquote, urlsplit

ROOT = Path(__file__).resolve().parents[3]

class Links(HTMLParser):
    def __init__(self):
        super().__init__()
        self.urls = []
        self.icons = []
        self.choices = []
    def handle_starttag(self, tag, attrs):
        attrs = dict(attrs)
        if tag == "link" and "icon" in attrs.get("rel", "").split():
            self.icons.append(attrs.get("href", ""))
        if tag == 'option' and 'data-source' in attrs:
            self.choices.append((attrs.get('value'), attrs['data-source']))
        if tag == 'meta' and attrs.get('content'):
            if attrs.get('property') == 'og:image' or attrs.get('name') == 'twitter:image':
                self.urls.append(attrs['content'])
        for name in ('src', 'href', 'poster', 'data-source', 'data-module'):
            if name in attrs:
                self.urls.append(attrs[name])

def main():
    ap = argparse.ArgumentParser()
    ap.add_argument('output', type=Path)
    ap.add_argument('--source-root', type=Path, default=ROOT, help='canonical source checkout (also permits isolated fixtures)')
    ap.add_argument('--assembled', action='store_true')
    ap.add_argument('--write-manifest', action='store_true', help='record verified static output')
    args = ap.parse_args()
    output = args.output.resolve()
    source_root = args.source_root.resolve()
    base = '/' + os.environ.get('SITE_BASE', '/').strip('/')
    base = base.rstrip('/')
    site_host = urlsplit(os.environ.get('SITE_URL', 'https://amx.j4ger.dev')).netloc
    errors = []
    if args.assembled and args.write_manifest:
        ap.error('--assembled and --write-manifest are mutually exclusive')
    content = output / 'content' if args.assembled else source_root / 'web/content'
    examples_root = source_root / 'examples'
    examples_manifest_path = examples_root / 'manifest.json'
    examples_manifest = json.loads(examples_manifest_path.read_text()) if examples_manifest_path.is_file() else None
    public_scene_by_id = (
        {e['id']: examples_root / e['entry'] for e in examples_manifest.get('entries', []) if e.get('public_scene')}
        if examples_manifest else {}
    )
    catalog_by_name = (
        {Path(e['entry']).name: examples_root / e['entry'] for e in examples_manifest.get('entries', []) if e.get('catalog')}
        if examples_manifest else {}
    )

    def resolve_source_asset(rel_name: str):
        if args.assembled or examples_manifest is None:
            path = (content / rel_name).resolve()
            return path, path.is_relative_to(content.resolve())
        direct = (content / rel_name).resolve()
        if direct.is_relative_to(content.resolve()) and direct.is_file():
            return direct, True
        if rel_name.startswith('scenes/'):
            sub = rel_name.removeprefix('scenes/')
            if '/' not in sub and sub.endswith('.amx') and sub[:-4] in public_scene_by_id:
                path = public_scene_by_id[sub[:-4]].resolve()
                return path, path.is_relative_to(examples_root.resolve())
            if sub.startswith(('wagon-wheel/', 'locales/')):
                path = (examples_root / 'showcase' / sub).resolve()
                return path, path.is_relative_to(examples_root.resolve())
        if rel_name.startswith('catalog/'):
            sub = rel_name.removeprefix('catalog/')
            if '/' not in sub and sub in catalog_by_name:
                path = catalog_by_name[sub].resolve()
                return path, path.is_relative_to(examples_root.resolve())
        if rel_name.startswith('lib/'):
            path = (examples_root / rel_name).resolve()
            return path, path.is_relative_to(examples_root.resolve())
        return direct, direct.is_relative_to(content.resolve())

    manifest = content / 'preview-manifest.json'
    try:
        previews = json.loads(manifest.read_text())
        works = previews['works']
        if previews.get('schema_version') != 1 or len(works) < 3:
            errors.append('preview manifest must describe at least three works with schema_version 1')
        for name, digest in previews.get('source_modules', {}).items():
            module, inside = resolve_source_asset(name)
            if (not inside or not module.is_file()
                    or hashlib.sha256(module.read_bytes()).hexdigest() != digest):
                errors.append(f"stale or missing preview source module: {name}")
        ids = set()
        for work in works + previews.get('films', []) + previews.get('stills', []):
            if work['id'] in ids:
                errors.append(f"duplicate preview id: {work['id']}")
            ids.add(work['id'])
            roles = ('source', 'poster')
            for role in roles:
                if role == 'source':
                    path, inside = resolve_source_asset(work[role])
                else:
                    path = (content / work[role]).resolve()
                    inside = path.is_relative_to(content.resolve())
                if not inside:
                    errors.append(f"preview path escapes content: {work[role]}")
                    continue
                if not path.is_file() or hashlib.sha256(path.read_bytes()).hexdigest() != work[role + '_sha256']:
                    errors.append(f"stale or missing preview {role}: {work['id']}")
    except (OSError, ValueError, KeyError, TypeError) as exc:
        errors.append(f'invalid preview manifest: {exc}')
    if examples_manifest is not None:
        scenes = sorted(
            (e['id'], examples_root / e['entry'])
            for e in examples_manifest.get('entries', [])
            if e.get('public_scene')
        )
        allowed_catalog_choices = {
            e['id']: f'{base}/content/catalog/{Path(e["entry"]).name}'
            for e in examples_manifest.get('entries', [])
            if e.get('catalog')
        }
    else:
        scenes = sorted(
            (scene.stem, scene)
            for scene in (source_root / 'web/content/scenes').glob('*.amx')
        )
        catalog_dir = source_root / 'web/content/catalog'
        allowed_catalog_choices = (
            {cat.stem: f'{base}/content/catalog/{cat.name}' for cat in catalog_dir.glob('*.amx')}
            if catalog_dir.is_dir() else {}
        )
    if not scenes:
        errors.append('public scene inventory is empty')
    expected_choices = {scene_id: f'{base}/content/scenes/{scene_id}.amx' for scene_id, _ in scenes}
    if args.assembled:
        deployed_names = {scene.name for scene in (content / 'scenes').glob('*.amx')}
        for name in sorted(deployed_names - {f'{scene_id}.amx' for scene_id, _ in scenes}):
            errors.append(f'unlisted deployed source: {name}')
    for scene_id, scene in scenes:
        if not scene.read_text().strip():
            errors.append(f'empty canonical scene: {scene.name}')
        if args.assembled:
            deployed = output / 'content/scenes' / f'{scene_id}.amx'
            if not deployed.is_file() or deployed.read_bytes() != scene.read_bytes():
                errors.append(f'missing or stale deployed source: {scene_id}.amx')
    # A missing output must never pass by checking zero pages.
    playground_pages = ('playground/index.html', 'zh/playground/index.html')
    for page in ('index.html', 'showcase/index.html', 'learn/index.html', *playground_pages):
        if not (output / page).is_file():
            errors.append(f'missing entry page: {page}')
    pages = sorted(output.rglob('*.html'))
    if args.assembled:
        # The installed artifact must be verifiable without a source build tree.
        # Legacy pages must not mask missing generated routes or JS/CSS bundles.
        try:
            built = json.loads((output / 'site-manifest.json').read_text())
            if built.get('schema_version') != 1 or built.get('base') != base:
                errors.append('site manifest schema/base does not match requested deployment')
            files = built['files']
            if not isinstance(files, dict) or not files:
                raise ValueError('generated-file inventory is empty')
            pages = []
            for name, digest in files.items():
                target = (output / name).resolve()
                if not target.is_relative_to(output) or name == 'site-manifest.json':
                    errors.append(f'invalid generated-file path: {name}')
                    continue
                if not target.is_file() or hashlib.sha256(target.read_bytes()).hexdigest() != digest:
                    errors.append(f'missing or changed generated file: {name}')
                    continue
                if target.suffix == '.html':
                    pages.append(target)
        except (OSError, ValueError, KeyError, TypeError, AttributeError) as exc:
            errors.append(f'invalid site manifest: {exc}')
            pages = []
    if len(pages) < 13:
        errors.append(f'expected at least 13 generated pages, found {len(pages)}')
    for page in pages:
        parser = Links()
        parser.feed(page.read_text())
        if page.relative_to(output).as_posix() in playground_pages:
            choices = dict(parser.choices)
            public_ok = all(choices.get(k) == v for k, v in expected_choices.items())
            extra_keys = set(choices) - set(expected_choices)
            catalog_ok = all(
                k in allowed_catalog_choices and choices[k] == allowed_catalog_choices[k]
                for k in extra_keys
            )
            if len(choices) != len(parser.choices) or not public_ok or not catalog_ok:
                errors.append(f'{page.relative_to(output)}: scene choices must match the public AMX sources')
        allowed_icons = {base + '/logo.svg', base + '/favicon.ico'}
        for icon in parser.icons:
            if icon not in allowed_icons:
                errors.append(f'{page.relative_to(output)}: favicon must reference deployment logo: {icon}')
        for raw in parser.urls:
            url = urlsplit(raw)
            if url.scheme or url.netloc:
                if url.scheme in ('http', 'https') and site_host and url.netloc == site_host and url.path:
                    pass
                else:
                    continue
            elif not url.path:
                continue
            path = unquote(url.path)
            if path.startswith('/'):
                if base and not (path == base or path.startswith(base + '/')):
                    errors.append(f'{page.relative_to(output)}: URL escapes base: {raw}')
                    continue
                rel = path[len(base):].lstrip('/')
                target = output / rel
            else:
                target = page.parent / path
                rel = str(target.relative_to(output))
            if not target.resolve().is_relative_to(output):
                errors.append(f'{page.relative_to(output)}: URL escapes output: {raw}')
                continue
            if not args.assembled and rel.startswith('runtime/'):
                continue  # independently verified SDK; required in final assembly
            if not args.assembled and rel == 'logo.svg':
                target = source_root / 'web/logo.svg'
            elif not args.assembled and rel.startswith('content/'):
                resolved_target, inside = resolve_source_asset(rel.removeprefix('content/'))
                if not inside:
                    errors.append(f'{page.relative_to(output)}: URL escapes content: {raw}')
                    continue
                target = resolved_target
            if target.is_dir():
                target = target / 'index.html'
            if not target.is_file():
                errors.append(f'{page.relative_to(output)}: missing target: {raw}')
    if args.assembled:
        # Keep retired pages and regression sources out of the public artifact.
        for retired in ('archive', 'demos', 'tour', 'recipes', 'gallery.html'):
            route = output / retired
            if route.is_file() or any(route.rglob('*.html')):
                errors.append(f'retired page in site artifact: {retired}')
        for retired in ('demos', 'tour', 'recipes', 'scenes'):
            for scene in (output / retired).rglob('*.amx'):
                errors.append(f'retired source in site artifact: {scene.relative_to(output)}')
        if (output / 'dev').exists():
            errors.append('developer tools in site artifact: dev')
        for name in ('amx-player.js', 'runtime-manifest.json'):
            if not (output / 'runtime' / name).is_file():
                errors.append(f'missing runtime/{name}')
    if errors:
        raise SystemExit('\n'.join(errors))
    if args.write_manifest:
        files = {str(path.relative_to(output)): hashlib.sha256(path.read_bytes()).hexdigest()
                 for path in sorted(output.rglob('*'))
                 if path.is_file() and path.name != 'site-manifest.json'}
        (output / 'site-manifest.json').write_text(json.dumps({
            'schema_version': 1, 'base': base, 'files': files,
        }, indent=2, sort_keys=True) + '\n')
    print(f'site-check: {len(pages)} HTML files; {len(scenes)} nonempty canonical scenes; links valid')

if __name__ == '__main__':
    main()
