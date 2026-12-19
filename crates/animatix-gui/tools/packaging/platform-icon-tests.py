#!/usr/bin/env python3
"""Cross-platform fixtures, not claims of Finder/Explorer visual verification."""
from pathlib import Path
import os
import plistlib
import runpy
import shutil
import struct
import subprocess
import sys
import tempfile
import unittest
import zipfile

ROOT = Path(__file__).resolve().parents[4]
CHECK = runpy.run_path(str(ROOT / "crates/animatix-gui/tools/packaging/platform-icon-check.py"))


def icns():
    chunk = b"ic07" + struct.pack(">I", 16) + b"fixture!"
    return b"icns" + struct.pack(">I", len(chunk) + 8) + chunk


def pe_with_icon(missing_image=False):
    image = b"fixture icon bytes"
    group = struct.pack("<HHHBBBBHHIH", 0, 1, 1, 32, 32, 0, 0, 1, 32, len(image), 99 if missing_image else 1)
    tree = {3: {1: {1033: image}}, 14: {1: {1033: group}}}
    blob = bytearray()

    def directory(children):
        position = len(blob)
        blob.extend(bytes(16 + len(children) * 8))
        struct.pack_into("<HH", blob, position + 12, 0, len(children))
        for index, (key, value) in enumerate(children.items()):
            if isinstance(value, dict):
                target = directory(value) | 0x80000000
            else:
                target = len(blob)
                blob.extend(bytes(16))
                start = len(blob)
                blob.extend(value)
                blob.extend(bytes((-len(blob)) % 4))
                struct.pack_into("<II", blob, target, 0x1000 + start, len(value))
            struct.pack_into("<II", blob, position + 16 + index * 8, key, target)
        return position

    directory(tree)
    data = bytearray(0x200 + len(blob))
    struct.pack_into("<I", data, 0x3C, 0x80)
    data[0x80:0x84] = b"PE\0\0"
    struct.pack_into("<HHIIIHH", data, 0x84, 0x8664, 1, 0, 0, 0, 240, 0)
    struct.pack_into("<H", data, 0x98, 0x20B)
    struct.pack_into("<II", data, 0x98 + 128, 0x1000, len(blob))
    struct.pack_into("<IIII", data, 0x98 + 240 + 8, len(blob), 0x1000, len(blob), 0x200)
    data[0x200:] = blob
    return data


class PlatformIconTests(unittest.TestCase):
    def setUp(self):
        self.temporary = tempfile.TemporaryDirectory(prefix="animatix-platform-icons-")
        self.addCleanup(self.temporary.cleanup)
        self.root = Path(self.temporary.name)

    def test_windows_resource_tree_resolves_group_images(self):
        binary = self.root / "gui.exe"
        binary.write_bytes(pe_with_icon())
        self.assertEqual(CHECK["check_windows"](binary), [(32, 32)])
        binary.write_bytes(pe_with_icon(missing_image=True))
        with self.assertRaisesRegex(AssertionError, "missing image"):
            CHECK["check_windows"](binary)

    def test_windows_missing_and_truncated_resources_fail(self):
        binary = self.root / "gui.exe"
        data = pe_with_icon()
        struct.pack_into("<II", data, 0x98 + 128, 0, 0)
        binary.write_bytes(data)
        with self.assertRaisesRegex(AssertionError, "no embedded resources"):
            CHECK["check_windows"](binary)
        binary.write_bytes(pe_with_icon()[:540])
        with self.assertRaises((AssertionError, struct.error)):
            CHECK["check_windows"](binary)

    def fixture_project(self):
        for name in (
            "tools/release/native-package-check.py",
            "crates/animatix-gui/tools/packaging/package-macos.py",
            "crates/animatix-gui/tools/packaging/platform-icon-check.py",
        ):
            destination = self.root / name
            destination.parent.mkdir(parents=True, exist_ok=True)
            shutil.copyfile(ROOT / name, destination)
        assets = self.root / "crates/animatix-gui/assets"
        assets.mkdir(parents=True)
        (assets / "icon.icns").write_bytes(icns())
        (self.root / "bin").mkdir()

    def test_macos_bundle_and_package_check(self):
        self.fixture_project()
        # Dependency-free arm64 Mach-O header for the structural package checker.
        binary = struct.pack("<IIIIIIII", 0xFEEDFACF, 0x100000C, 0, 2, 0, 0, 0, 0)
        for name in ("animatix", "animatix-lsp", "animatix-gui"):
            (self.root / "bin" / name).write_bytes(binary)
        subprocess.run(
            [sys.executable, "tools/release/native-package-check.py", "macos", "bin"],
            cwd=self.root, check=True, stdout=subprocess.PIPE, stderr=subprocess.PIPE,
        )
        bundle = self.root / "stage/Animatix Studio.app"
        subprocess.run(
            [sys.executable, "crates/animatix-gui/tools/packaging/package-macos.py",
             "bin/animatix-gui", str(bundle), "0.1.0"],
            cwd=self.root, check=True, stdout=subprocess.PIPE, stderr=subprocess.PIPE,
        )
        info = plistlib.loads((bundle / "Contents/Info.plist").read_bytes())
        self.assertEqual(info["CFBundleVersion"], "0.1.0")
        self.assertEqual(info["CFBundleDisplayName"], "Animatix Studio")
        self.assertEqual(info["CFBundleIconFile"], "Animatix.icns")
        self.assertIn("record narration", info["NSMicrophoneUsageDescription"])
        self.assertEqual((bundle / "Contents/MacOS/animatix-gui").read_bytes(), binary)
        self.assertEqual((bundle / "Contents/Resources/Animatix.icns").read_bytes(), icns())
        self.assertTrue((bundle / "Contents/MacOS/animatix-gui").stat().st_mode & 0o111)
        subprocess.run(
            [sys.executable, "crates/animatix-gui/tools/packaging/platform-icon-check.py",
             "macos", str(bundle)],
            cwd=self.root, check=True, stdout=subprocess.PIPE, stderr=subprocess.PIPE,
        )
        shutil.move(str(bundle), str(self.root / "Moved.app"))
        CHECK["check_macos"](self.root / "Moved.app")

    def test_windows_package_and_icon_check(self):
        self.fixture_project()
        for name in ("animatix.exe", "animatix-lsp.exe", "animatix-gui.exe"):
            (self.root / "bin" / name).write_bytes(pe_with_icon())
        subprocess.run(
            [sys.executable, "tools/release/native-package-check.py", "windows", "bin"],
            cwd=self.root, check=True, stdout=subprocess.PIPE, stderr=subprocess.PIPE,
        )
        subprocess.run(
            [sys.executable, "crates/animatix-gui/tools/packaging/platform-icon-check.py",
             "windows", "bin/animatix-gui.exe"],
            cwd=self.root, check=True, stdout=subprocess.PIPE, stderr=subprocess.PIPE,
        )
        data = pe_with_icon()
        struct.pack_into("<II", data, 0x98 + 128, 0, 0)
        (self.root / "bin/animatix-gui.exe").write_bytes(data)
        with self.assertRaises(subprocess.CalledProcessError):
            subprocess.run(
                [sys.executable, "crates/animatix-gui/tools/packaging/platform-icon-check.py",
                 "windows", "bin/animatix-gui.exe"],
                cwd=self.root, check=True, stdout=subprocess.PIPE, stderr=subprocess.PIPE,
            )

    def test_build_script_uses_target_not_host_and_tracks_icon(self):
        source = (ROOT / "crates/animatix-gui/build.rs").read_text()
        self.assertIn('CARGO_CFG_TARGET_OS', source)
        self.assertIn('cargo:rerun-if-changed=assets/icon.ico', source)
        self.assertIn('.set_icon("assets/icon.ico")', source)
        manifest = (ROOT / "crates/animatix-gui/Cargo.toml").read_text()
        self.assertIn('[build-dependencies]', manifest)
        self.assertIn('winresource = { version = "0.1.34", default-features = false }', manifest)


if __name__ == "__main__":
    unittest.main()
