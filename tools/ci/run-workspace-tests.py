#!/usr/bin/env python3
"""Compile workspace tests once with unified features, then run binaries with tiered concurrency.

GPU-heavy / software-Vulkan render crates stay single-threaded (`--test-threads=1`)
for deterministic adapter harnesses; pure CPU and subprocess test suites run with
bounded parallelism (`--test-threads=<min(nproc, 4)>`).
"""
from __future__ import annotations

import json
import os
from pathlib import Path
import subprocess
import sys

SERIAL_PACKAGES = {"animatix-render", "animatix-web"}


def default_parallel_threads() -> int:
    raw = os.environ.get("ANIMATIX_TEST_THREADS")
    if raw:
        val = int(raw)
        if not 1 <= val <= 8:
            raise ValueError("ANIMATIX_TEST_THREADS must be between 1 and 8")
        return val
    return max(1, min(os.cpu_count() or 4, 4))


def parse_test_artifacts(json_lines: list[str]) -> list[dict]:
    """Extract unique compiled test binaries from `cargo test --no-run --message-format=json`."""
    seen: set[str] = set()
    binaries: list[dict] = []
    for line in json_lines:
        line = line.strip()
        if not line or not line.startswith("{"):
            continue
        try:
            msg = json.loads(line)
        except json.JSONDecodeError:
            continue
        if msg.get("reason") != "compiler-artifact":
            continue
        if not msg.get("profile", {}).get("test", False):
            continue
        exe = msg.get("executable")
        if not exe or exe in seen:
            continue
        seen.add(exe)
        pkg_id = msg.get("package_id", "")
        target = msg.get("target", {})
        manifest_path = msg.get("manifest_path", "")
        pkg_name = target.get("name", "")
        pkg_version = ""
        # Parse Cargo package name & version from package_id:
        # - Cargo 1.77+: `path+file:///.../crates/foo#0.1.0` (name omitted when dir matches)
        #   or `path+file:///.../crates/foo#name@0.1.0`
        # - Legacy: `name 0.1.0 (path+file://...)`
        if "#" in pkg_id:
            prefix, frag = pkg_id.rsplit("#", 1)
            if "@" in frag:
                pkg_name, pkg_version = frag.split("@", 1)
            else:
                pkg_version = frag
                if manifest_path:
                    pkg_name = Path(manifest_path).parent.name
                else:
                    path_part = prefix.rstrip("/")
                    if "/" in path_part:
                        pkg_name = path_part.rsplit("/", 1)[1]
        elif " " in pkg_id:
            parts = pkg_id.split(" ", 2)
            pkg_name = parts[0]
            if len(parts) > 1:
                pkg_version = parts[1]
        binaries.append({
            "package": pkg_name,
            "package_version": pkg_version,
            "target_name": target.get("name", Path(exe).name),
            "executable": exe,
            "manifest_dir": str(Path(manifest_path).parent) if manifest_path else os.getcwd(),
            "serial": pkg_name in SERIAL_PACKAGES,
        })
    return binaries


def threads_for_binary(entry: dict, parallel_threads: int) -> int:
    return 1 if entry["serial"] else parallel_threads


def main() -> int:
    env = dict(os.environ, ANIMATIX_REQUIRE_GPU=os.environ.get("ANIMATIX_REQUIRE_GPU", "1"))
    try:
        parallel_threads = default_parallel_threads()
    except ValueError as err:
        print(f"error: invalid ANIMATIX_TEST_THREADS: {err}", file=sys.stderr)
        return 1

    compile_cmd = [
        "cargo", "test", "--workspace", "--locked", "--no-run",
        "--message-format=json-render-diagnostics",
    ]
    proc = subprocess.Popen(
        compile_cmd,
        stdout=subprocess.PIPE,
        stderr=sys.stderr,
        text=True,
        env=env,
    )
    assert proc.stdout is not None
    lines = list(proc.stdout)
    rc = proc.wait()
    if rc != 0:
        return rc

    binaries = parse_test_artifacts(lines)
    if not binaries:
        print("error: cargo test --no-run produced no test binaries", file=sys.stderr)
        return 1

    print(
        f"Running {len(binaries)} compiled workspace test binaries "
        f"(parallel={parallel_threads} threads, serial packages={sorted(SERIAL_PACKAGES)})",
        flush=True,
    )

    for entry in binaries:
        threads = threads_for_binary(entry, parallel_threads)
        print(
            f"     Running {entry['package']}::{entry['target_name']} "
            f"(--test-threads={threads})",
            flush=True,
        )
        run_env = dict(env, CARGO_MANIFEST_DIR=entry["manifest_dir"], CARGO_PKG_NAME=entry["package"])
        if entry.get("package_version"):
            run_env["CARGO_PKG_VERSION"] = entry["package_version"]
        res = subprocess.run(
            [entry["executable"], f"--test-threads={threads}"],
            cwd=entry["manifest_dir"],
            env=run_env,
        )
        if res.returncode != 0:
            return res.returncode

    parallel_doc_cmd = ["cargo", "test", "--workspace", "--locked", "--doc"]
    for pkg in sorted(SERIAL_PACKAGES):
        parallel_doc_cmd.extend(["--exclude", pkg])
    doc_res = subprocess.run(parallel_doc_cmd, env=env)
    if doc_res.returncode != 0:
        return doc_res.returncode

    for pkg in sorted(SERIAL_PACKAGES):
        serial_doc = subprocess.run(
            ["cargo", "test", "--locked", "-p", pkg, "--doc", "--", "--test-threads=1"],
            env=env,
        )
        if serial_doc.returncode != 0:
            return serial_doc.returncode
    return 0


if __name__ == "__main__":
    sys.exit(main())
