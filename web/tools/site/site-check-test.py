#!/usr/bin/env python3
"""Publication failures use isolated fixtures, never moving authored media."""
import hashlib
import json
import os
from pathlib import Path
import shutil
import subprocess
import tempfile
import unittest

CHECK = Path(__file__).with_name('site-check.py').resolve()
def digest(path):
    return hashlib.sha256(path.read_bytes()).hexdigest()

class SiteCheckTests(unittest.TestCase):
    def setUp(self):
        self.temp = tempfile.TemporaryDirectory()
        self.addCleanup(self.temp.cleanup)
        self.root = Path(self.temp.name) / 'output'
        self.root.mkdir()
        self.source = Path(self.temp.name) / 'source'
        content = self.source / 'web/content'
        (content / 'scenes').mkdir(parents=True)
        works = []
        for i in range(10):
            (content / f'scenes/scene{i}.amx').write_text('config { canvas_size: (640, 360) }')
            if i < 3:
                item = {'id': f'scene{i}'}
                for role, name in [('source',f'scenes/scene{i}.amx'),('poster',f'poster{i}.png')]:
                    path = content / name
                    if not path.exists():
                        path.write_bytes(b'fixture')
                    item[role] = name
                    item[role+'_sha256'] = digest(path)
                works.append(item)
        (content / 'preview-manifest.json').write_text(json.dumps({'schema_version':1,'works':works}))

    def run_check(self, *args, base='/'):
        return subprocess.run(['python3',str(CHECK),str(self.root),'--source-root',str(self.source),*args],
                              capture_output=True, env=dict(os.environ,SITE_BASE=base))

    def pages(self, base='/'):
        playgrounds = ['playground/index.html', 'zh/playground/index.html']
        pages = ['index.html','showcase/index.html','learn/index.html', *playgrounds]
        pages += [f'lesson{i}/index.html' for i in range(9)]
        for name in pages + ['_astro/client.js']:
            path = self.root / name
            path.parent.mkdir(parents=True,exist_ok=True)
            path.write_text('<title>Test</title>' if name.endswith('.html') else 'export {};')
        for name in playgrounds:
            choices = ''.join(f'<option value="{scene.stem}" data-source="{base}content/scenes/{scene.name}"></option>'
                              for scene in (self.source/'web/content/scenes').glob('*.amx'))
            (self.root/name).write_text(f'<select>{choices}</select>')
        return pages

    def assembly(self):
        pages = self.pages()
        result = self.run_check('--write-manifest')
        self.assertEqual(result.returncode,0,result.stderr)
        shutil.copytree(self.source/'web/content',self.root/'content')
        (self.root/'runtime').mkdir()
        for name in ('amx-player.js','runtime-manifest.json'):
            (self.root/'runtime'/name).write_text('fixture')
        return pages

    def test_retired_source_and_developer_tools_are_not_published(self):
        self.assembly()
        for name in ('demos/old.amx', 'tour/scenes/old.amx', 'recipes/old.amx', 'scenes/hero.amx'):
            path = self.root / name
            path.parent.mkdir(parents=True, exist_ok=True)
            path.write_text('retired fixture')
        (self.root / 'dev').mkdir()
        result = self.run_check('--assembled')
        self.assertNotEqual(result.returncode, 0)
        self.assertEqual(result.stderr.count(b'retired source in site artifact:'), 4)
        self.assertIn(b'developer tools in site artifact', result.stderr)

    def test_empty_output_fails(self):
        result = self.run_check()
        self.assertNotEqual(result.returncode,0)
        self.assertIn(b'missing entry page',result.stderr)

    def test_unlisted_source_cannot_ship(self):
        self.assembly()
        (self.root / 'content/scenes/extra.amx').write_text('#0s')
        result = self.run_check('--assembled')
        self.assertNotEqual(result.returncode, 0)
        self.assertIn(b'unlisted deployed source: extra.amx', result.stderr)

    def test_missing_target_and_base_escape_fail(self):
        self.pages(base='/animatix/')
        result = self.run_check(base='/animatix/')
        self.assertEqual(result.returncode,0,result.stderr)
        (self.root/'index.html').write_text('<a href="/missing/">bad base</a><a href="/animatix/absent/">missing</a>')
        result = self.run_check(base='/animatix/')
        self.assertNotEqual(result.returncode,0)
        self.assertIn(b'URL escapes base',result.stderr)
        self.assertIn(b'missing target',result.stderr)

    def test_missing_catalog_choice_and_unlisted_source_fail(self):
        self.pages()
        relative = 'zh/playground/index.html'
        page = self.root / relative
        page.write_text(page.read_text().replace('value="scene8"', 'value="scene0"'))
        self.assertIn(b'scene choices must match', self.run_check().stderr)
        self.pages()
        (self.source/'web/content/scenes/unlisted.amx').write_text('#0s')
        self.assertIn(b'scene choices must match', self.run_check().stderr)

    def test_legacy_pages_cannot_mask_missing_generated_page(self):
        pages = self.assembly()
        result = self.run_check('--assembled')
        self.assertEqual(result.returncode,0,result.stderr)
        (self.root/pages[-1]).unlink()
        for i in range(20):
            (self.root/f'legacy{i}.html').write_text('<title>Legacy</title>')
        result = self.run_check('--assembled')
        self.assertNotEqual(result.returncode,0)
        self.assertIn(b'missing or changed generated file',result.stderr)

    def test_changed_bundle_and_absent_manifest_fail(self):
        self.assembly()
        (self.root/'_astro/client.js').write_text('changed')
        result = self.run_check('--assembled')
        self.assertNotEqual(result.returncode,0)
        self.assertIn(b'missing or changed generated file',result.stderr)
        (self.root/'site-manifest.json').unlink()
        result = self.run_check('--assembled')
        self.assertNotEqual(result.returncode,0)
        self.assertIn(b'invalid site manifest',result.stderr)

    def test_relative_url_cannot_escape_output(self):
        self.pages()
        (self.root/'index.html').write_text('<a href="../outside.html">escape</a>')
        result = self.run_check()
        self.assertNotEqual(result.returncode,0)
        self.assertIn(b'URL escapes output',result.stderr)

    def test_stale_teaching_still_fails(self):
        self.pages()
        content = self.source / 'web/content'
        manifest = content / 'preview-manifest.json'
        data = json.loads(manifest.read_text())
        still = dict(data['works'][0], id='lesson')
        data['stills'] = [still]
        manifest.write_text(json.dumps(data))
        self.assertEqual(self.run_check().returncode, 0)
        (content / still['source']).write_text('changed source')
        result = self.run_check()
        self.assertNotEqual(result.returncode, 0)
        self.assertIn(b'stale or missing preview source: lesson', result.stderr)

    def test_favicon_uses_deployment_root_and_existing_logo(self):
        self.pages()
        logo = self.source / 'web/logo.svg'
        logo.write_text('<svg/>')
        for base in ('/', '/animatix/'):
            self.pages(base=base)
            href = base + 'logo.svg'
            (self.root/'index.html').write_text(f'<link rel="icon" href="{href}">')
            self.assertEqual(self.run_check(base=base).returncode, 0)
            (self.root/'index.html').write_text('<link rel="icon" href="/wrong.svg">')
            result = self.run_check(base=base)
            self.assertNotEqual(result.returncode, 0)
            self.assertIn(b'favicon must reference deployment logo', result.stderr)
        (self.root/'index.html').write_text('<link rel="icon" href="/logo.svg">')
        logo.unlink()
        self.assertNotEqual(self.run_check().returncode, 0)

    def test_stale_preview_fails(self):
        self.assembly()
        (self.root/'content/poster0.png').write_bytes(b'changed')
        result = self.run_check('--assembled')
        self.assertNotEqual(result.returncode,0)
        self.assertIn(b'stale or missing preview poster',result.stderr)

    def test_examples_manifest_resolves_scenes_and_catalog_links_pre_assembly(self):
        self.pages()
        for f in (self.source / 'web/content/scenes').glob('*.amx'):
            f.unlink()
        examples = self.source / 'examples'
        (examples / 'learn').mkdir(parents=True)
        (examples / 'reference').mkdir(parents=True)
        entries = []
        for i in range(10):
            p = examples / f'learn/scene{i}.amx'
            p.write_text('config { canvas_size: (640, 360) }')
            entries.append({'id': f'scene{i}', 'public_scene': True, 'entry': f'learn/scene{i}.amx'})
        cat = examples / 'reference/data-chart.amx'
        cat.write_text('#0s')
        entries.append({'id': 'data-chart', 'public_scene': False, 'catalog': True, 'entry': 'reference/data-chart.amx'})
        priv = examples / 'reference/private.amx'
        priv.write_text('#0s')
        entries.append({'id': 'private', 'public_scene': False, 'entry': 'reference/private.amx'})
        (examples / 'manifest.json').write_text(json.dumps({'entries': entries}))
        for pg_rel in ('playground/index.html', 'zh/playground/index.html'):
            pg = self.root / pg_rel
            pg.write_text(pg.read_text().replace(
                '</select>',
                '<option value="data-chart" data-source="/content/catalog/data-chart.amx"></option></select>',
            ))
        (self.root / 'index.html').write_text(
            '<a href="/content/scenes/scene0.amx">scene</a>'
            '<a href="/content/catalog/data-chart.amx">cat</a>'
        )
        res = self.run_check()
        self.assertEqual(res.returncode, 0, res.stderr)
        (self.root / 'index.html').write_text('<a href="/content/scenes/private.amx">priv</a>')
        bad = self.run_check()
        self.assertNotEqual(bad.returncode, 0)
        self.assertIn(b'missing target: /content/scenes/private.amx', bad.stderr)

    def test_og_image_same_origin_target_must_exist(self):
        self.pages()
        (self.root / 'index.html').write_text(
            '<meta property="og:image" content="https://amx.j4ger.dev/content/poster0.png"/>'
        )
        self.assertEqual(self.run_check().returncode, 0)
        (self.root / 'index.html').write_text(
            '<meta property="og:image" content="https://amx.j4ger.dev/content/films/missing.webp"/>'
        )
        result = self.run_check()
        self.assertNotEqual(result.returncode, 0)
        self.assertIn(b'missing target: https://amx.j4ger.dev/content/films/missing.webp', result.stderr)

if __name__ == '__main__':
    unittest.main()
