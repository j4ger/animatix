#!/usr/bin/env python3
"""Path-prefix regression tests without opening sockets or requiring a built SDK."""
import importlib.util
from pathlib import Path
import tempfile
import unittest
from unittest.mock import patch

spec = importlib.util.spec_from_file_location('serve_web', Path(__file__).with_name('serve-web.py'))
server = importlib.util.module_from_spec(spec)
spec.loader.exec_module(server)


class BasePathTests(unittest.TestCase):
    def setUp(self):
        self.base = server.SERVE_BASE
        self.root = server.WEB_DIR
        self.fallback = server.FALLBACK_DIR
        server.FALLBACK_DIR = None
        self.tmp = tempfile.TemporaryDirectory()
        server.WEB_DIR = self.tmp.name
        self.handler = object.__new__(server.Handler)
        self.handler.directory = self.tmp.name

    def tearDown(self):
        server.SERVE_BASE = self.base
        server.WEB_DIR = self.root
        server.FALLBACK_DIR = self.fallback
        self.tmp.cleanup()

    def test_project_pages_resources_resolve_inside_artifact(self):
        server.SERVE_BASE = server.normalize_base('/animatix/')
        for path in ['index.html', 'runtime/amx-player.js', 'content/scenes/first-move.amx']:
            self.assertEqual(self.handler.translate_path('/animatix/' + path + '?x=1'), str(Path(self.tmp.name, path)))
        self.assertEqual(self.handler.translate_path('/animatix/'), self.tmp.name + '/')
        self.assertEqual(server.strip_base('/animatix/learn/'), '/learn/')

    def test_root_base_is_unchanged(self):
        server.SERVE_BASE = server.normalize_base('/')
        self.assertEqual(self.handler.translate_path('/runtime/amx-player.js'), str(Path(self.tmp.name, 'runtime/amx-player.js')))

    def test_prefix_boundary_is_not_optional(self):
        server.SERVE_BASE = '/animatix'
        for path in ['/runtime/amx-player.js', '/animatix-other/runtime/a.js']:
            self.assertIsNone(server.strip_base(path))
            self.assertEqual(self.handler.translate_path(path), str(Path(self.tmp.name, '__rejected_path__')))

    def test_probe_imports_resolve_inside_the_served_tree(self):
        server.SERVE_BASE = '/animatix'
        path = self.handler.translate_path('/animatix/dev/lib/theme.amx')
        self.assertEqual(path, str(Path(self.tmp.name, 'dev/lib/theme.amx')))

    def test_nix_store_script_finds_checker_from_served_checkout(self):
        repo = Path(self.tmp.name)
        (repo / 'Cargo.toml').write_text('[workspace]')
        (repo / 'web/tools').mkdir(parents=True)
        (repo / 'web/tools/sdk.mjs').write_text('// verifier')
        (repo / 'web/runtime').mkdir()
        (repo / 'web/runtime/runtime-manifest.json').write_text('{}')
        with patch.object(server, '__file__', '/nix/store/hash-serve-web.py'), \
             patch.object(server.subprocess, 'run') as run:
            result = server.check_wasm_staleness(str(repo / 'web'))
        self.assertEqual(result['results'][0][1], 'fresh')
        self.assertEqual(run.call_args.kwargs['cwd'], str(repo))
        self.assertIn('--current', run.call_args.args[0])
        self.assertEqual(run.call_args.args[0][1], str(repo / 'web/tools/sdk.mjs'))

    def test_invalid_configuration_fails_closed(self):
        for base in ['animatix', '/../private', '/a//b', '/%2e', '/a?b']:
            with self.assertRaises(ValueError):
                server.normalize_base(base)

    def test_fallback_serves_runtime_and_content_while_primary_wins_for_pages(self):
        primary = Path(self.tmp.name) / 'dist'
        fallback = Path(self.tmp.name) / 'web'
        (primary).mkdir()
        (fallback / 'content/scenes').mkdir(parents=True)
        (fallback / 'runtime').mkdir(parents=True)
        (primary / 'index.html').write_text('dist index')
        (fallback / 'index.html').write_text('fallback index')
        (fallback / 'logo.svg').write_text('<svg/>')
        (fallback / 'content/scenes/first-move.amx').write_text('scene')
        (fallback / 'runtime/amx-player.js').write_text('export {};')

        server.WEB_DIR = str(primary)
        self.handler.directory = str(primary)
        server.FALLBACK_DIR = str(fallback)

        for base, prefix in [('/', '/'), ('/animatix/', '/animatix/')]:
            server.SERVE_BASE = server.normalize_base(base)
            self.assertEqual(self.handler.translate_path(prefix), str(primary) + '/')
            self.assertEqual(self.handler.translate_path(prefix + 'index.html'), str(primary / 'index.html'))
            self.assertEqual(self.handler.translate_path(prefix + 'logo.svg'), str(fallback / 'logo.svg'))
            self.assertEqual(
                self.handler.translate_path(prefix + 'content/scenes/first-move.amx'),
                str(fallback / 'content/scenes/first-move.amx'),
            )
            self.assertEqual(
                self.handler.translate_path(prefix + 'runtime/amx-player.js'),
                str(fallback / 'runtime/amx-player.js'),
            )
            self.assertEqual(self.handler.translate_path(prefix + 'missing.txt'), str(primary / 'missing.txt'))

    def test_fallback_blocks_path_traversal(self):
        primary = Path(self.tmp.name) / 'dist'
        fallback = Path(self.tmp.name) / 'web'
        primary.mkdir()
        fallback.mkdir()
        outside = Path(self.tmp.name) / 'outside.txt'
        outside.write_text('secret')

        server.WEB_DIR = str(primary)
        self.handler.directory = str(primary)
        server.FALLBACK_DIR = str(fallback)

        server.SERVE_BASE = server.normalize_base('/')
        resolved = self.handler.translate_path('/../outside.txt')
        self.assertNotEqual(resolved, str(outside))
        self.assertEqual(resolved, str(primary / 'outside.txt'))

        server.SERVE_BASE = server.normalize_base('/animatix/')
        resolved_prefixed = self.handler.translate_path('/animatix/%2e%2e/outside.txt')
        self.assertNotEqual(resolved_prefixed, str(outside))
        self.assertEqual(resolved_prefixed, str(primary / 'outside.txt'))

    def test_check_wasm_staleness_finds_runtime_in_fallback(self):
        repo = Path(self.tmp.name)
        (repo / 'Cargo.toml').write_text('[workspace]')
        (repo / 'web/tools').mkdir(parents=True)
        (repo / 'web/tools/sdk.mjs').write_text('// verifier')
        (repo / 'web/runtime').mkdir()
        (repo / 'web/runtime/runtime-manifest.json').write_text('{}')
        (repo / 'web/app/dist').mkdir(parents=True)

        with patch.object(server, '__file__', '/nix/store/hash-serve-web.py'), \
             patch.object(server.subprocess, 'run') as run:
            result = server.check_wasm_staleness(str(repo / 'web/app/dist'), fallback_dir=str(repo / 'web'))
        self.assertEqual(result['results'][0][1], 'fresh')
        self.assertEqual(run.call_args.kwargs['cwd'], str(repo))
        self.assertIn('--current', run.call_args.args[0])
        self.assertEqual(run.call_args.args[0][1], str(repo / 'web/tools/sdk.mjs'))
        self.assertEqual(run.call_args.args[0][2], 'verify')
        self.assertEqual(run.call_args.args[0][3], str(repo / 'web/runtime'))

    def test_source_checkout_projects_public_scenes_from_examples_manifest(self):
        repo = Path(self.tmp.name)
        web_dir = repo / 'web'
        (web_dir / 'content/scenes').mkdir(parents=True)
        (repo / 'examples/learn').mkdir(parents=True)
        (repo / 'examples/labs').mkdir(parents=True)
        (repo / 'examples/lib').mkdir(parents=True)
        (repo / 'examples/learn/first-move.amx').write_text('#0s')
        (repo / 'examples/labs/private.amx').write_text('#0s')
        (repo / 'examples/labs/specimen.amx').write_text('#0s')
        (repo / 'examples/lib/helper.amx').write_text('#0s')
        (repo / 'examples/manifest.json').write_text(
            '{"entries": ['
            '{"id": "first-move", "public_scene": true, "entry": "learn/first-move.amx"},'
            '{"id": "private", "public_scene": false, "entry": "labs/private.amx"},'
            '{"id": "spec", "catalog": true, "entry": "labs/specimen.amx"}'
            ']}'
        )
        server.WEB_DIR = str(web_dir)
        self.handler.directory = str(web_dir)
        server.SERVE_BASE = server.normalize_base('/')
        self.assertEqual(
            self.handler.translate_path('/content/scenes/first-move.amx'),
            str((repo / 'examples/learn/first-move.amx').resolve()),
        )
        self.assertEqual(
            self.handler.translate_path('/content/catalog/specimen.amx'),
            str((repo / 'examples/labs/specimen.amx').resolve()),
        )
        self.assertEqual(
            self.handler.translate_path('/content/lib/helper.amx'),
            str((repo / 'examples/lib/helper.amx').resolve()),
        )
        self.assertEqual(
            self.handler.translate_path('/content/scenes/private.amx'),
            str(web_dir / 'content/scenes/private.amx'),
        )
        self.assertEqual(
            self.handler.translate_path('/content/lib/../../Cargo.toml'),
            str(web_dir / 'Cargo.toml'),
        )
        # Assembled _site inside the checkout must NEVER fall back to ../examples.
        assembled_dir = repo / '_site'
        (assembled_dir / 'content/scenes').mkdir(parents=True)
        server.WEB_DIR = str(assembled_dir)
        self.handler.directory = str(assembled_dir)
        self.assertEqual(
            self.handler.translate_path('/content/scenes/first-move.amx'),
            str(assembled_dir / 'content/scenes/first-move.amx'),
        )

    def test_mime_types_cover_site_media_and_locales(self):
        self.assertEqual(self.handler.guess_type('poster.webp'), 'image/webp')
        self.assertEqual(self.handler.guess_type('film.mp4'), 'video/mp4')
        self.assertEqual(self.handler.guess_type('engine.wasm'), 'application/wasm')
        self.assertEqual(self.handler.guess_type('site.ftl'), 'text/plain; charset=utf-8')

    def test_send_head_negotiates_br_and_gzip_twins_without_double_encoding(self):
        server.SERVE_BASE = server.normalize_base('/')
        root = Path(self.tmp.name)
        wasm = root / 'engine.wasm'
        wasm_gz = root / 'engine.wasm.gz'
        asset = root / 'app.js'
        asset_gz = root / 'app.js.gz'
        asset_br = root / 'app.js.br'
        wasm.write_bytes(b'raw-wasm')
        wasm_gz.write_bytes(b'gz-wasm')
        asset.write_bytes(b'raw-js')
        asset_gz.write_bytes(b'gz-js')
        asset_br.write_bytes(b'br-js')

        def invoke(req_path, accept_encoding):
            handler = object.__new__(server.Handler)
            handler.directory = self.tmp.name
            handler.path = req_path
            handler.headers = {'Accept-Encoding': accept_encoding}
            status = []
            headers = {}
            handler.send_response = lambda code: status.append(code)
            handler.send_header = lambda k, v: headers.__setitem__(k, v)
            handler.end_headers = lambda: None
            with patch.object(server.http.server.SimpleHTTPRequestHandler, 'send_head', return_value='super'):
                result = handler.send_head()
            if hasattr(result, 'read'):
                body = result.read()
                result.close()
                return result, status, headers, body
            return result, status, headers, None

        _, status, headers, body = invoke('/engine.wasm', 'gzip, deflate')
        self.assertEqual(status, [200])
        self.assertEqual(headers['Content-Type'], 'application/wasm')
        self.assertEqual(headers['Content-Encoding'], 'gzip')
        self.assertEqual(headers['Vary'], 'Accept-Encoding')
        self.assertEqual(headers['Content-Length'], str(len(b'gz-wasm')))
        self.assertEqual(body, b'gz-wasm')

        _, status, headers, body = invoke('/app.js', 'gzip, br')
        self.assertEqual(status, [200])
        self.assertEqual(headers['Content-Encoding'], 'br')
        self.assertEqual(body, b'br-js')

        res, status, headers, _ = invoke('/engine.wasm.gz', 'gzip, br')
        self.assertEqual(res, 'super')
        self.assertEqual(status, [])
        self.assertEqual(headers, {})

        res, status, headers, _ = invoke('/engine.wasm', 'identity')
        self.assertEqual(res, 'super')
        self.assertEqual(status, [])
        self.assertEqual(headers, {})

        # Explicit q=0 exclusions, q-value preference ordering, wildcard, and non-substring tokens.
        _, status, headers, body = invoke('/app.js', 'gzip, deflate, br;q=0')
        self.assertEqual(status, [200])
        self.assertEqual(headers['Content-Encoding'], 'gzip')
        self.assertEqual(body, b'gz-js')

        res, status, headers, _ = invoke('/engine.wasm', 'gzip;q=0.000, identity;q=1')
        self.assertEqual(res, 'super')
        self.assertEqual(status, [])

        _, status, headers, body = invoke('/app.js', 'GZIP;q=1.0, BR;q=0.5')
        self.assertEqual(status, [200])
        self.assertEqual(headers['Content-Encoding'], 'gzip')
        self.assertEqual(body, b'gz-js')

        _, status, headers, body = invoke('/app.js', 'br;q=0, *;q=0.8')
        self.assertEqual(status, [200])
        self.assertEqual(headers['Content-Encoding'], 'gzip')
        self.assertEqual(body, b'gz-js')

        res, status, headers, _ = invoke('/app.js', 'br2, x-gzipped, *;q=0')
        self.assertEqual(res, 'super')
        self.assertEqual(status, [])
        _, status, headers, body = invoke('/app.js', 'br;q=nan, *;q=0.8')
        self.assertEqual(status, [200])
        self.assertEqual(headers['Content-Encoding'], 'br')
        self.assertEqual(body, b'br-js')


if __name__ == '__main__':
    unittest.main()
