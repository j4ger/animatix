#!/usr/bin/env python3
"""Inventory the public scene entry points shared by native quality checks."""
import argparse
import json
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
MANIFEST_PATH = 'examples/manifest.json'


def inventory(root=ROOT):
    manifest = json.loads((root / MANIFEST_PATH).read_text())
    entries = []
    for item in manifest.get('entries', []):
        if not item.get('public_scene'):
            continue
        rel = f"examples/{item['entry']}"
        path = root / rel
        if not path.is_file():
            raise ValueError(f'missing public scene declared in {MANIFEST_PATH}: {rel}')
        if '\n' in rel or '\r' in rel:
            raise ValueError(f'unsupported newline in scene path: {rel!r}')
        entries.append(dict(path=rel, source=MANIFEST_PATH, purpose='canonical'))
    entries.sort(key=lambda e: e['path'])
    if not entries:
        raise ValueError(f'no public scenes in {MANIFEST_PATH}')
    return entries


def scene_files(root=ROOT):
    return [root / item['path'] for item in inventory(root)]


if __name__ == '__main__':
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--json', action='store_true', help='report the source inventory as JSON')
    args = parser.parse_args()
    entries = inventory()
    if args.json:
        print(json.dumps(entries, indent=2))
    else:
        print('\n'.join(item['path'] for item in entries))
