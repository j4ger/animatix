#!/usr/bin/env python3
"""Compile workspace tests once with unified features, then run binaries with tiered concurrency.

GPU-heavy / software-Vulkan render crates stay single-threaded (`--test-threads=1`)
in a dedicated serial lane for deterministic adapter harnesses; pure CPU and
subprocess test suites run concurrently in a parallel lane using the remaining
CPU cores (`--test-threads=max(1, parallel_threads - 1)` while the serial lane is
active, scaling up to `parallel_threads` once the serial lane finishes).
"""
from __future__ import annotations

import json
import os
from pathlib import Path
import subprocess
import sys
import threading
import traceback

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


def threads_for_binary(entry: dict, parallel_threads: int, serial_lane_active: bool = False) -> int:
    if entry["serial"]:
        return 1
    if serial_lane_active and parallel_threads > 1:
        return parallel_threads - 1
    return parallel_threads


def partition_binaries(binaries: list[dict]) -> tuple[list[dict], list[dict]]:
    """Split compiled test binaries into (serial_gpu_binaries, parallel_cpu_binaries)."""
    serial = [entry for entry in binaries if entry["serial"]]
    parallel = [entry for entry in binaries if not entry["serial"]]
    return serial, parallel


def run_binary(
    entry: dict,
    threads: int,
    env: dict[str, str],
    print_lock: threading.Lock,
    buffered: bool,
    active_procs: set[subprocess.Popen] | None = None,
    proc_lock: threading.Lock | None = None,
) -> int:
    header = (
        f"     Running {entry['package']}::{entry['target_name']} "
        f"(--test-threads={threads})"
    )
    run_env = dict(env, CARGO_MANIFEST_DIR=entry["manifest_dir"], CARGO_PKG_NAME=entry["package"])
    if entry.get("package_version"):
        run_env["CARGO_PKG_VERSION"] = entry["package_version"]
    if not buffered:
        with print_lock:
            print(header, flush=True)
        res = subprocess.run(
            [entry["executable"], f"--test-threads={threads}"],
            cwd=entry["manifest_dir"],
            env=run_env,
        )
        return res.returncode

    proc = subprocess.Popen(
        [entry["executable"], f"--test-threads={threads}"],
        cwd=entry["manifest_dir"],
        env=run_env,
        stdout=subprocess.PIPE,
        stderr=subprocess.STDOUT,
        text=True,
        errors="replace",
    )
    if active_procs is not None and proc_lock is not None:
        with proc_lock:
            active_procs.add(proc)
    try:
        stdout, _ = proc.communicate()
    finally:
        if active_procs is not None and proc_lock is not None:
            with proc_lock:
                active_procs.discard(proc)
    with print_lock:
        print(header, flush=True)
        if stdout:
            sys.stdout.write(stdout)
            if not stdout.endswith("\n"):
                sys.stdout.write("\n")
            sys.stdout.flush()
    return proc.returncode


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

    serial_binaries, parallel_binaries = partition_binaries(binaries)
    overlap_lanes = bool(serial_binaries and parallel_binaries and parallel_threads >= 2)
    print(
        f"Running {len(binaries)} compiled workspace test binaries "
        f"(parallel={parallel_threads} threads, serial packages={sorted(SERIAL_PACKAGES)}, "
        f"overlap_lanes={overlap_lanes})",
        flush=True,
    )

    print_lock = threading.Lock()
    if overlap_lanes:
        stop_event = threading.Event()
        serial_done = threading.Event()
        lane_rc = {"serial": 0, "parallel": 0}
        active_procs: set[subprocess.Popen] = set()
        proc_lock = threading.Lock()

        def abort_active_procs() -> None:
            with proc_lock:
                procs = list(active_procs)
            for p in procs:
                if p.poll() is None:
                    try:
                        p.terminate()
                    except OSError:
                        pass

        def run_serial_lane() -> None:
            try:
                for entry in serial_binaries:
                    if stop_event.is_set():
                        return
                    code = run_binary(
                        entry,
                        1,
                        env,
                        print_lock,
                        buffered=True,
                        active_procs=active_procs,
                        proc_lock=proc_lock,
                    )
                    if code != 0:
                        lane_rc["serial"] = code
                        stop_event.set()
                        abort_active_procs()
                        return
            except Exception:
                with print_lock:
                    traceback.print_exc(file=sys.stderr)
                lane_rc["serial"] = 1
                stop_event.set()
                abort_active_procs()
            finally:
                serial_done.set()

        serial_thread = threading.Thread(target=run_serial_lane, name="gpu-serial-lane")
        serial_thread.start()

        try:
            for entry in parallel_binaries:
                if stop_event.is_set():
                    break
                threads = threads_for_binary(entry, parallel_threads, serial_lane_active=not serial_done.is_set())
                code = run_binary(
                    entry,
                    threads,
                    env,
                    print_lock,
                    buffered=True,
                    active_procs=active_procs,
                    proc_lock=proc_lock,
                )
                if code != 0:
                    lane_rc["parallel"] = code
                    stop_event.set()
                    abort_active_procs()
                    break
        except Exception:
            with print_lock:
                traceback.print_exc(file=sys.stderr)
            lane_rc["parallel"] = 1
            stop_event.set()
            abort_active_procs()

        serial_thread.join()
        if lane_rc["serial"] != 0:
            return lane_rc["serial"]
        if lane_rc["parallel"] != 0:
            return lane_rc["parallel"]
    else:
        for entry in binaries:
            threads = threads_for_binary(entry, parallel_threads)
            code = run_binary(entry, threads, env, print_lock, buffered=False)
            if code != 0:
                return code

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
