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
        if manifest_path:
            # Prefer Cargo package name parsed from package_id (`path+file://...#name@ver` or `name ver ...`)
            if "#" in pkg_id:
                frag = pkg_id.rsplit("#", 1)[1]
                pkg_name = frag.split("@", 1)[0]
            elif " " in pkg_id:
                pkg_name = pkg_id.split(" ", 1)[0]
        binaries.append({
            "package": pkg_name,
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
    parallel_threads = default_parallel_threads()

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
        res = subprocess.run(
            [entry["executable"], f"--test-threads={threads}"],
            cwd=entry["manifest_dir"],
            env=run_env,
        )
        if res.returncode != 0:
            return res.returncode

    doc_res = subprocess.run(
        ["cargo", "test", "--workspace", "--locked", "--doc"],
        env=env,
    )
    return doc_res.returncode


if __name__ == "__main__":
    sys.exit(main())
