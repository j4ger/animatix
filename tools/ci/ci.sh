#!/usr/bin/env bash
# The one definition of "is this green".
#
# Gates and job IDs are registered below. Workflows consume the full registered
# PR/release matrix. Each gate runs in its declared shell and fails fast on error.
#
# The `shell=` column is the load-bearing part. Animatix needs five different
# environments and the wrong one fails in a way that looks like a code bug:
#
#   native  macOS/Windows OS verification with their native SDK/toolchain.
#   nix     `nix develop` — provides ALSA + FFmpeg CLI + Vulkan/Mesa + cargo-audit.
#   web     `nix develop .#web-build` — wasm32 std + the pinned wasm-bindgen CLI.
#   web-ci  `nix develop .#web-ci` — web-build plus Chromium/node/python for web-smoke.
#   none    pure planner/result orchestration, with no Rust toolchain.
#
# `ci.sh` deliberately never enters a shell itself. DevShells *prepend* to PATH
# rather than replacing it, so entering one from inside another (or from a
# direnv-loaded login shell) keeps the OUTER rustc first — `rustc --print sysroot`
# then reports the toolchain with no wasm32 std and the build fails exactly as
# before, while wasm-opt and brotli resolve correctly, which makes the shell look
# like it loaded fine. The caller decides the shell; `gate` asserts the one it got.
#
# Usage
#   tools/ci/ci.sh --list                 name<TAB>shell<TAB>os<TAB>setup<TAB>stage, one row per gate
#   tools/ci/ci.sh --matrix               the same as JSON, for the CI matrix
#   tools/ci/ci.sh gates                  human-readable listing
#   tools/ci/ci.sh gate <name> [<name>…]  run gates in this shell
#   tools/ci/ci.sh setup <token>…         provision what the tokens mean here
#   tools/ci/ci.sh shell <name>           print the shell command this gate expects
set -euo pipefail

root="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
cd "$root"

# ── the registry ──────────────────────────────────────────────────────────────
# name | shell | os | setup tokens | stage
#
# Automatic stages and explicit-only orchestration:
#   pr        eligible PR checks; main and release callers run the full set.
#   release   build-only: the distribution jobs that produce the binaries.
#   site      composite gates: site-artifact/dist-site/dist-web-sdk need the
#             gitignored web/runtime SDK in the same job that built them, so
#             they are run by name from the Pages jobs and release.yml and are not
#             matrix rows.
#   control   orchestration gates, never matrix jobs.
#
# Adding a gate here is the whole job: `--list` feeds the matrix, so CI picks it
# up. Nothing in .github/ has to learn its name.
GATE_TABLE='
fmt|nix|ubuntu-latest|nix|pr
lint|nix|ubuntu-latest|nix|pr
check|nix|ubuntu-latest|nix|control
test|nix|ubuntu-latest|nix|pr
feature-contracts|nix|ubuntu-latest|nix|pr
default-native-build|nix|ubuntu-latest|nix|pr
renderer-dependencies|nix|ubuntu-latest|nix|pr
render-smoke|nix|ubuntu-latest|nix|pr
examples|nix|ubuntu-latest|nix|pr
doc|nix|ubuntu-latest|nix|pr
doc-links|none|ubuntu-latest|none|pr
ci-policy-tests|none|ubuntu-latest|none|pr
site-build|nix|ubuntu-latest|nix|pr
embed-build|nix|ubuntu-latest|nix|pr
web-runtime-tests|nix|ubuntu-latest|nix|pr
web-sdk-tests|nix|ubuntu-latest|nix|pr
native-package-tests|nix|ubuntu-latest|nix|pr
perf-policy-tests|nix|ubuntu-latest|nix|pr
perf-budgets|nix|ubuntu-latest|nix|pr
content-sync|none|ubuntu-latest|none|pr
structure|none|ubuntu-latest|none|pr
meta-version|nix|ubuntu-latest|nix|pr
workflows|none|ubuntu-latest|none|pr
eparts|nix|ubuntu-latest|nix|pr
eparts-macos|native|macos-latest|rust-stable|control
eparts|native|windows-latest|rust-stable|pr
theme-sync|nix|ubuntu-latest|nix|pr
audit|nix|ubuntu-latest|nix|pr
scene-audit|nix|ubuntu-latest|nix|pr
wasm-check|web-ci|ubuntu-latest|nix|pr
web-build|web-ci|ubuntu-latest|nix|pr
web-smoke|web-ci|ubuntu-latest|nix|pr
web-site-smoke|web-ci|ubuntu-latest|nix|pr
site-smoke|web-ci|ubuntu-latest|nix|site
web-sdk-integrity|web-ci|ubuntu-latest|nix|pr
text-parity|web-ci|ubuntu-latest|nix|pr
web-raster-proof|web-ci|ubuntu-latest|nix|pr
web-transactions|web-ci|ubuntu-latest|nix|pr
# Composite site-stage gates — never matrix jobs (see the stage note above).
site-artifact|nix|ubuntu-latest|nix|site
dist-site|nix|ubuntu-latest|nix|site
dist-web-sdk|nix|ubuntu-latest|nix|site
dist-npm-sdk|nix|ubuntu-latest|nix|site
web-artifact-verify|nix|ubuntu-latest|nix|site
web-artifact-stage|web-ci|ubuntu-latest|nix|site
cloudflare-site-preflight|none|ubuntu-latest|none|control
cloudflare-pages-publish|none|ubuntu-latest|none|control
cloudflare-pages-build|none|ubuntu-latest|none|control
cloudflare-pages-release|none|ubuntu-latest|none|control
cloudflare-pages-initialize|none|ubuntu-latest|none|control
cloudflare-pages-prune|none|ubuntu-latest|none|control
text-visual-parity|web-ci|ubuntu-latest|nix|site
web-performance|web-ci|ubuntu-latest|nix|site
native-windows-render|native|windows-latest|rust-stable|control
ci-plan|none|ubuntu-latest|none|control
ci-result|none|ubuntu-latest|none|control
release-resolve|none|ubuntu-latest|none|control
release-verify|none|ubuntu-latest|none|control
release-notes|none|ubuntu-latest|none|control
nightly-check-changes|none|ubuntu-latest|none|control
dist-sidecar-linux-x86_64|none|ubuntu-latest|none|control
dist-sidecar-linux-aarch64|none|ubuntu-latest|none|control
dist-sidecar-macos|native|macos-latest|rust-stable|control
dist-sidecar-windows|native|windows-latest|rust-stable|control
dist-bundle-checksums|none|ubuntu-latest|none|control
sync-wiki|none|ubuntu-latest|none|control
'

# ── CI matrix jobs ────────────────────────────────────────────────────────────
# name | gates | shell | os | setup tokens | stage | stable id
#
# Consolidated jobs for CI. Rather than spawning a separate VM for each
# individual gate (which caused 21 runners to hammer GitHub API and Nix caches,
# taking minutes to spin up each for 3-second checks), related checks run in
# the same job and reuse compiler/toolchain artifacts.
#
# Every gate listed here is defined above in GATE_TABLE and can still be run
# individually via `tools/ci/ci.sh gate <name>`. The `workflows` gate verifies
# each job's shell/os/stage/setup against every gate it lists, so a job cannot
# silently run a gate in the wrong environment.
JOB_TABLE='
Fast Checks|fmt site-build meta-version embed-build web-runtime-tests web-sdk-tests native-package-tests perf-policy-tests|nix|ubuntu-latest|nix|pr|fast-checks
Docs & Policy|doc-links ci-policy-tests structure workflows content-sync|none|ubuntu-latest|none|pr|docs-policy
Security Audit|audit|nix|ubuntu-latest|nix|pr|security-audit
Check & Lint|lint renderer-dependencies doc theme-sync|nix|ubuntu-latest|nix|pr|check-lint
Audits & Features|scene-audit perf-budgets|nix|ubuntu-latest|nix|pr|audits-features
Native Build & Smoke|default-native-build render-smoke|nix|ubuntu-latest|nix|pr|native-build-smoke
Workspace Tests|test|nix|ubuntu-latest|nix|pr|workspace-tests
Examples & Eparts|examples eparts feature-contracts|nix|ubuntu-latest|nix|pr|examples-eparts
eparts|eparts|native|windows-latest|rust-stable|pr|eparts-windows
Web Build|web-build web-sdk-integrity text-parity web-raster-proof web-smoke web-transactions wasm-check web-site-smoke|web-ci|ubuntu-latest|nix|pr|web-build
'

# The commands each gate expects to be run by. Kept as prose so `ci.sh shell`
# can print them and a human can copy one.
shell_for() {
  case "$1" in
    native) echo '' ;;
    nix) echo 'nix develop --command' ;;
    web) echo 'nix develop .#web-build --command' ;;
    web-ci) echo 'nix develop .#web-ci --command' ;;
    none) echo '' ;;
    *) echo "unknown shell: $1" >&2; return 1 ;;
  esac
}

# Repeated gate names (eparts) have different requirements on each OS.
# RUNNER_OS is supplied by Actions; local queries derive it from uname.
gate_field() {
  local platform="${RUNNER_OS:-$(uname -s)}" runner
  case "$platform" in
    Linux) runner=ubuntu-latest ;;
    macOS|Darwin) runner=macos-latest ;;
    Windows|MINGW*|MSYS*|CYGWIN*) runner=windows-latest ;;
    *) echo "error: unsupported platform: $platform" >&2; return 1 ;;
  esac
  awk -F'|' -v g="$1" -v col="$2" -v os="$runner" '
    $1==g { count++; value=$col; if ($3==os) { found=1; selected=$col } }
    END { if (found) print selected; else if (count==1) print value;
          else { print "error: no unambiguous gate row for " g " on " os > "/dev/stderr"; exit 1 } }
  ' <<<"$GATE_TABLE"
}
gate_shell() { gate_field "$1" 2; }
gate_os() { gate_field "$1" 3; }
gate_setup() { gate_field "$1" 4; }
gate_stage() { gate_field "$1" 5; }

# ── environment assertions ────────────────────────────────────────────────────
# Each gate checks the environment it was promised, because the interesting
# failures are the ones that look like code faults: a stable rustc formatting
# against unstable rustfmt options, a rustc whose sysroot has no wasm32 std.
want_cargo() {
  command -v cargo >/dev/null 2>&1 || { echo "error: no cargo on PATH" >&2; return 1; }
}

want_node() {
  command -v node >/dev/null 2>&1 || { echo "error: no node on PATH" >&2; return 1; }
}

want_chromium() {
  command -v chromium >/dev/null 2>&1 || {
    echo "error: chromium is not on PATH — the web-smoke gate needs it." >&2
    echo "       Run it as: $(shell_for web-ci) tools/ci/ci.sh gate web-smoke" >&2
    return 1
  }
}

want_nix_shell() {
  [ -n "${IN_NIX_SHELL:-}" ] || {
    echo "error: this gate is shell=$(gate_shell "$1") — run it as:" >&2
    echo "       $(shell_for "$(gate_shell "$1")") tools/ci/ci.sh gate $1" >&2
    return 1
  }
}

want_wasm_std() {
  if ! ls "$(rustc --print sysroot)/lib/rustlib/wasm32-unknown-unknown" >/dev/null 2>&1; then
    echo "error: this rustc has no wasm32-unknown-unknown std (sysroot: $(rustc --print sysroot))." >&2
    echo "       That is the shell, not the code: the target may be installed under" >&2
    echo "       ~/.rustup while this toolchain cannot see it. Run it as:" >&2
    echo "       $(shell_for "$(gate_shell "$1")") tools/ci/ci.sh gate $1" >&2
    return 1
  fi
}

# ── gates ─────────────────────────────────────────────────────────────────────
gate_fmt() {
  want_cargo
  cargo fmt --all -- --check
}

gate_lint() {
  want_cargo
  cargo clippy --workspace --all-targets -- -D warnings
}

gate_check() {
  want_cargo
  cargo check --workspace --all-targets
}

gate_test() {
  want_cargo
  # Compile the workspace test suite once with unified features, keeping
  # GPU-heavy render crates single-threaded while CPU/subprocess suites run
  # with bounded parallelism.
  ANIMATIX_REQUIRE_GPU=1 python3 tools/ci/run-workspace-tests.py
}

measure_phase() {
  shift 3
  "$@"
}

gate_default_native_build() {
  want_cargo
  # Link the default CLI and GUI together as a standalone package selection,
  # not as workspace test harnesses. The Nix shell itself still ships FFmpeg.
  measure_phase default-native-build default-binaries cargo cargo build -p animatix-cli -p animatix-gui
}

gate_feature_contracts() {
  want_cargo
  # Keep the cheap feature checks with ordinary native validation. FFmpeg in
  # the dev shell is not proof that the default Cargo graph leaves video off.
  measure_phase feature-contracts minimal-engine cargo cargo check -p animatix --no-default-features
  measure_phase feature-contracts minimal-engine-clippy cargo cargo clippy --locked -p animatix --no-default-features --all-targets -- -D warnings
  local pkg tree
  tree=$(measure_phase feature-contracts minimal-dependency-graph cargo cargo tree -p animatix --no-default-features -e normal --prefix none --format '{p}')
  if grep -Eq '^(typst([_-][[:alnum:]_-]+)?|syntect) v' <<<"$tree"; then
    echo "error: minimal engine dependencies include retired typst/syntect stack" >&2
    return 1
  fi
  if grep -Eq '^(wgpu([_-][[:alnum:]_-]+)?|vello|vello_gpu|vello_hybrid) v' <<<"$tree"; then
    echo "error: minimal engine dependencies include a GPU renderer" >&2
    return 1
  fi
  for pkg in animatix-cli animatix-gui; do
    if ! tree="$(measure_phase feature-contracts "$pkg-feature-graph" cargo cargo tree -e features -p "$pkg" 2>/dev/null)"; then
      echo "error: cargo tree failed for $pkg; cannot verify rsmpeg is absent" >&2
      return 1
    fi
    if grep -q 'rsmpeg' <<<"$tree"; then
      echo "error: $pkg dependency graph unexpectedly pulls in rsmpeg (video uses the FFmpeg CLI sidecar)" >&2
      return 1
    fi
  done
  echo "feature-contracts: minimal engine excludes typst/syntect and GPU; CLI/GUI exclude rsmpeg"
}

gate_scene_audit() {
  want_nix_shell 'scene-audit'
  cargo build --bin animatix

  local default_jobs
  default_jobs="$(nproc 2>/dev/null || echo 2)"
  if [ "$default_jobs" -gt 4 ]; then default_jobs=4; fi
  if [ "$default_jobs" -lt 1 ]; then default_jobs=1; fi
  local jobs="${ANIMATIX_SCENE_AUDIT_JOBS:-$default_jobs}"
  if ! [[ "$jobs" =~ ^[1-4]$ ]]; then
    echo "error: ANIMATIX_SCENE_AUDIT_JOBS must be between 1 and 4" >&2
    return 2
  fi

  scenes() {
    python3 tools/quality/audit_corpus.py
  }

  audit_one() {
    local f="$1" output status
    output=$(mktemp) || {
      echo "FAIL scene-audit (temp file): $f" >&2
      return 1
    }
    local cleanup
    printf -v cleanup 'rm -f -- %q' "$output"
    trap "$cleanup" EXIT
    if ./target/debug/animatix audit "$f" --no-gpu --policy default --fail-on warning \
      --format json > "$output"; then
      :
    else
      status=$?
      echo "FAIL scene-audit (exit $status): $f" >&2
      python3 - "$output" >&2 <<'PY_REPORT'
import json, sys
try:
    with open(sys.argv[1]) as stream:
        report = json.load(stream)
    findings = [row for row in report.get("findings", [])
                if row.get("severity") in ("error", "warning")]
    for row in findings[:12]:
        print("audit finding:", json.dumps({k: row.get(k) for k in
              ("code", "severity", "actor", "source_line", "time_s", "message")}, ensure_ascii=False))
    if len(findings) > 12:
        print(f"audit findings: {len(findings) - 12} more")
except (ValueError, OSError, AttributeError, TypeError) as error:
    print(f"audit report unavailable: {error}")
PY_REPORT
      return 1
    fi

    if ! python3 -c '
import json, sys
try:
    with open(sys.argv[1]) as f:
        data = json.load(f)
    if data.get("schema_version") != 5:
        print("schema_version %s != 5" % data.get("schema_version"), file=sys.stderr)
        sys.exit(1)
    if data.get("kind") != "audit":
        print("kind %s != audit" % data.get("kind"), file=sys.stderr)
        sys.exit(1)
    if data.get("summary", {}).get("errors", 0) != 0:
        print("errors %s != 0" % data.get("summary", {}).get("errors"), file=sys.stderr)
        sys.exit(1)
    if data.get("summary", {}).get("warnings", 0) != 0:
        print("warnings %s != 0" % data.get("summary", {}).get("warnings"), file=sys.stderr)
        sys.exit(1)
except Exception as e:
    print(f"JSON error: {e}", file=sys.stderr)
    sys.exit(1)
' "$output"; then
      echo "FAIL scene-audit (validation): $f" >&2
      rm -rf -- "$output" "$run_dir"
      return 1
    fi
    rm -rf -- "$output" "$run_dir"
    printf 'OK scene-audit: %s\n' "$f"
  }
  export -f audit_one scenes

  # GNU xargs keeps each pathname intact and reports nonzero if any worker fails.
  if ! bash -u -o pipefail -c \
    'scenes | xargs -d "\n" -r -n 1 -P "$1" bash -c '\''audit_one "$1"'\'' _' _ "$jobs"; then
    echo "scene-audit: one or more scene audits failed" >&2
    return 1
  fi
}

gate_render_smoke() {
  want_cargo
  cargo build --bin animatix
  ANIMATIX_REQUIRE_GPU=1 bash tools/quality/render_smoke.sh
}

gate_examples() {
  want_cargo
  cargo build --bin animatix
  bash tools/quality/check_examples.sh
}

gate_doc() {
  want_cargo
  RUSTDOCFLAGS="-D warnings" measure_phase doc rustdoc cargo cargo doc --workspace --no-deps
  # Preserve cargo run exactly; its build + program cost is honestly mixed.
  measure_phase doc sync-docs mixed cargo xtask sync-docs --check
  measure_phase doc mcp-package cargo cargo package --list -p animatix-mcp --allow-dirty >/dev/null
}

gate_doc_links() { bash tools/docs/check-docs.sh; }

gate_renderer_dependencies() {
  want_cargo
  python3 tools/ci/dependency-gates.py \
    --stage minimal-engine --stage wasm-renderer --stage workspace-renderer \
    --output target/ci/renderer-dependencies.json
}

gate_ci_policy_tests() {
  python3 web/tools/test/test-web-smoke-gates.py
  python3 web/tools/dev/test-serve-web-base.py
  python3 tools/ci/test-pr-job-filter.py
  python3 tools/ci/test-run-workspace-tests.py
  python3 tools/ci/test-structure.py
  python3 tools/release/test-release.py
}

gate_ci_plan() {
  local event="${GITHUB_EVENT_NAME:-workflow_dispatch}"
  if [ -n "${ANIMATIX_CI_CHECKOUT_REF:-}" ] || [ "${ANIMATIX_CI_REUSABLE:-false}" = true ]; then
    event=workflow_call
  fi
  local matrix_json
  matrix_json="$("$root/tools/ci/ci.sh" --matrix pr)"
  python3 - "$event" "$matrix_json" "$root" <<'PY'
import importlib.util, json, os, sys
from pathlib import Path

event, raw_matrix, repo_root = sys.argv[1], sys.argv[2], sys.argv[3]
matrix = json.loads(raw_matrix)
all_jobs = matrix["include"]
if not all_jobs:
    sys.exit("ci-plan: PR matrix is empty")

spec = importlib.util.spec_from_file_location("pr_job_filter", Path(repo_root) / "tools/ci/pr-job-filter.py")
mod = importlib.util.module_from_spec(spec)
spec.loader.exec_module(mod)
jobs, reason = mod.filter_matrix_jobs(
    all_jobs,
    event=event,
    repo_root=repo_root,
    base_ref=os.environ.get("ANIMATIX_PR_BASE_SHA", ""),
    head_ref=os.environ.get("ANIMATIX_PR_HEAD_SHA") or "HEAD",
)
matrix["include"] = jobs
depth = "deep" if event in {"push", "workflow_call", "workflow_dispatch"} else "critical"
publish_web_eligible = (
    event == "push"
    and os.environ.get("GITHUB_EVENT_NAME") == "push"
    and os.environ.get("GITHUB_REF") == "refs/heads/main"
    and os.environ.get("GITHUB_REPOSITORY") == "j4ger/animatix"
    and not os.environ.get("ANIMATIX_CI_CHECKOUT_REF")
    and any(job["id"] == "web-build" for job in jobs)
)
if publish_web_eligible:
    publish_web, publish_web_reason = mod.should_publish_web(
        repo_root,
        os.environ.get("ANIMATIX_PUSH_BEFORE_SHA", ""),
        os.environ.get("GITHUB_SHA") or "HEAD",
        {job["id"] for job in all_jobs},
    )
else:
    publish_web, publish_web_reason = False, "not-main-push"
job_ids = ",".join(job["id"] for job in jobs)
print(
    f"CI plan: event={event}; jobs={len(jobs)}/{len(all_jobs)} ({job_ids}); "
    f"reason={reason}; web_smoke_depth={depth}; "
    f"publish_web={str(publish_web).lower()} ({publish_web_reason})"
)
output = os.environ.get("GITHUB_OUTPUT")
if output:
    with open(output, "a", encoding="utf-8") as stream:
        stream.write(f"publish_web={str(publish_web).lower()}\n")
        stream.write(f"web_smoke_depth={depth}\n")
        stream.write("matrix=" + json.dumps(matrix, separators=(",", ":")) + "\n")
PY
}

gate_ci_result() {
  python3 - <<'PY'
import json, os, sys

needs = json.loads(os.environ.get("ANIMATIX_CI_NEEDS", "{}"))
if set(needs) != {"plan", "gate"}:
    sys.exit("ci-result: CI Required expects results from both plan and gate")
failures = {k: v.get("result") for k, v in needs.items() if v.get("result") != "success"}
if failures:
    sys.exit(f"ci-result: selected CI jobs did not succeed: {failures}")
print("CI Required: plan and every matrix job succeeded")
PY
}

# Web content and SDK boundary checks.
gate_cloudflare_site_preflight() {
  python3 web/tools/deploy/cloudflare-site-check.py "${ANIMATIX_SITE_DIR:-_site}"
}

gate_cloudflare_pages_publish() {
  python3 web/tools/deploy/cloudflare-pages.py publish
}

gate_cloudflare_pages_initialize() {
  python3 web/tools/deploy/cloudflare-pages-release.py --initialize
}

gate_cloudflare_pages_release() {
  python3 web/tools/deploy/cloudflare-pages-release.py
}

gate_cloudflare_pages_prune() {
  bash tools/release/cleanup-cf-pages-tags.sh --keep "${ANIMATIX_CF_PAGES_KEEP:-3}" --apply
}

gate_cloudflare_pages_build() {
  python3 web/tools/deploy/cloudflare-pages.py build
}

gate_site_build() {
  want_nix_shell 'site-build'
  python3 web/tools/deploy/cloudflare-retirement-test.py
  python3 web/tools/deploy/cloudflare-pages-test.py
  python3 web/tools/deploy/cloudflare-pages-release-test.py
  python3 web/tools/deploy/cloudflare-permit-test.py
  python3 web/tools/deploy/cloudflare-sdk-consumer-test.py
  python3 web/tools/deploy/cloudflare-nix-bootstrap-test.py
  python3 web/tools/deploy/cloudflare-site-check-test.py
  bash web/tools/site/site-build.sh
}

ensure_web_tools_deps() {
  local stamp="web/tools/node_modules/.animatix-lock.sha256"
  local want
  want="$(sha256sum web/tools/package-lock.json | awk '{print $1}')"
  if [ -d web/tools/node_modules ] && [ -f "$stamp" ] && [ "$(cat "$stamp")" = "$want" ]; then
    return 0
  fi
  if ! npm --prefix web/tools ci --silent; then
    echo "error: npm ci failed for web/tools" >&2
    return 1
  fi
  printf '%s\n' "$want" > "$stamp"
}

gate_embed_build() {
  # Build the <amx-player> web component bundle twice from the same source and
  # require byte-identical output. The bundle is gitignored, so a clean
  # checkout has no committed artifact to compare against; a single build only
  # proves "a non-empty file appeared", which is not a gate. Two builds catch a
  # bundle that silently omits a module (the old raw-copy failure) and a build
  # that mutates its own inputs.
  command -v npm >/dev/null 2>&1 || { echo "error: npm not on PATH" >&2; return 1; }
  local src_before src_after first_hash second_hash
  embed_src_digest() {
    ( cd web/embed/src && find . -type f -print0 |
        LC_ALL=C sort -z | xargs -0 sha256sum ) | sha256sum | awk '{print $1}'
  }
  src_before="$(embed_src_digest)"
  ensure_web_tools_deps || return 1
  if ! npm --prefix web/tools run build:embed; then
    echo "error: npm run build:embed failed (first build)" >&2
    return 1
  fi
  if [ ! -s web/embed/amx-player.js ]; then
    echo "error: web/embed/amx-player.js missing or empty after the first build" >&2
    return 1
  fi
  first_hash="$(sha256sum web/embed/amx-player.js | awk '{print $1}')"
  src_after="$(embed_src_digest)"
  if [ "$src_before" != "$src_after" ]; then
    echo "error: the embed build modified web/embed/src; refusing to certify a" >&2
    echo "       bundle built from a moving source tree." >&2
    return 1
  fi
  if ! npm --prefix web/tools run build:embed; then
    echo "error: npm run build:embed failed (second build)" >&2
    return 1
  fi
  if [ ! -s web/embed/amx-player.js ]; then
    echo "error: web/embed/amx-player.js missing or empty after the second build" >&2
    return 1
  fi
  second_hash="$(sha256sum web/embed/amx-player.js | awk '{print $1}')"
  src_after="$(embed_src_digest)"
  if [ "$src_before" != "$src_after" ]; then
    echo "error: the embed source tree changed between builds; cannot compare outputs" >&2
    return 1
  fi
  if [ "$first_hash" != "$second_hash" ]; then
    echo "error: two consecutive builds of web/embed/src produced different bundles" >&2
    echo "       (first $first_hash, second $second_hash). The build is not deterministic." >&2
    return 1
  fi
  echo "embed bundle build smoke: two consecutive builds are byte-identical ($second_hash)"
}

gate_web_runtime_tests() {
  want_node
  ensure_web_tools_deps
  node --test web/tools/runtime.test.mjs web/tools/perf-statistics.test.mjs web/tools/test/rgba-comparison.test.mjs web/tools/test/cdp-client.test.mjs web/tools/test/player-fit-and-layout.test.mjs
}

gate_web_sdk_tests() {
  want_node
  node web/tools/test/web-sdk-tests.mjs
  node --test web/tools/third-party-licenses.test.mjs web/tools/test/pack-npm.test.mjs
}

gate_native_package_tests() {
  python3 crates/animatix-gui/tools/packaging/platform-icon-tests.py
}

gate_perf_policy_tests() {
  python3 crates/animatix-render/tools/test-offscreen-blur-area.py
}

gate_perf_budgets() {
  want_cargo
  cargo xtask cpu-budget
  cargo xtask gpu-budget
}

gate_web_build() {
  want_cargo; want_wasm_std 'web-build'; want_nix_shell 'web-build'
  . web/tools/build/wasm-tools.sh
  check_wbg
  bash web/tools/build/build-web.sh
  gate_web_sdk_integrity
  node web/tools/test/web-size-report.mjs
}

gate_web_sdk_integrity() {
  want_node
  node web/tools/sdk.mjs verify web/runtime --release --current --commit "$(git rev-parse HEAD)" --version "$(workspace_version)"
}

gate_text_parity() {
  want_cargo; want_node; want_nix_shell 'text-parity'
  gate_web_sdk_integrity
  node web/tools/test/text-parity.mjs web/runtime/runtime-manifest.json
}

gate_web_raster_proof() {
  want_node
  gate_web_sdk_integrity
  node web/tools/test/web-raster-proof.mjs web/runtime
}

# Hardware evidence gates run explicitly, outside the PR matrix. The harnesses
# require WPR_GPU=1 and reject software adapters; performance also needs an idle
# host, as documented in docs/performance_evaluation.md.
gate_text_visual_parity() {
  want_cargo; want_node; want_nix_shell 'text-visual-parity'
  gate_web_sdk_integrity
  node web/tools/test/text-visual-parity.mjs
}

gate_web_performance() {
  want_node; want_nix_shell 'web-performance'
  gate_web_sdk_integrity
  node web/tools/test/web-runtime-perf.mjs
}

workspace_version() {
  sed -nE '/^\[workspace\.package\]/,/^\[/s/^version = "([^"]+)".*/\1/p' Cargo.toml | head -1
}

gate_web_artifact_verify() {
  want_node
  node web/tools/sdk.mjs verify web/runtime --release --current --commit "${ANIMATIX_ARTIFACT_COMMIT:-$(git rev-parse HEAD)}" --version "$(workspace_version)"
}

gate_web_artifact_stage() {
  gate_web_artifact_verify
  rm -rf target/web-runtime-artifact
  mkdir -p target/web-runtime-artifact
  cp -RL web/runtime/. target/web-runtime-artifact/
  node web/tools/sdk.mjs verify target/web-runtime-artifact --release
}

gate_web_transactions() {
  want_nix_shell 'web-transactions'
  want_node; want_chromium
  command -v xvfb-run >/dev/null || { echo 'web-transactions requires xvfb-run from the web-ci shell' >&2; return 1; }
  node --test web/tools/test/web-transactions-browser.test.mjs
  bash web/tools/build/web-distribution-check.sh
}

# Retry only failures classified by the runner as pre-navigation environment
# startup errors (75). Scene, shader, JS, resource and paint failures never retry.
run_browser_smoke() {
  local suite="$1" attempt status
  for attempt in 1 2; do
    if SMOKE_SUITE="$suite" SMOKE_ATTEMPT="$attempt" \
      SMOKE_OUTPUT_DIR="target/web-smoke/$suite/attempt-$attempt" node web/tools/test/web-smoke.mjs; then
      return 0
    else
      status=$?
    fi
    if [ "$status" -ne 75 ] || [ "$attempt" -eq 2 ]; then
      return "$status"
    fi
    echo "web-smoke: browser environment unavailable; one clean startup retry" >&2
    sleep 2
  done
}

gate_web_smoke() {
  want_nix_shell 'web-smoke'; want_node; want_chromium
  command -v xvfb-run >/dev/null || { echo 'web-smoke requires xvfb-run from the web-ci shell' >&2; return 1; }
  node --test web/tools/test/web-smoke-*.test.mjs
  run_browser_smoke sdk
}

gate_site_smoke() {
  want_nix_shell 'site-smoke'; want_node; want_chromium
  command -v xvfb-run >/dev/null || { echo 'site-smoke requires xvfb-run from the web-ci shell' >&2; return 1; }
  # Never fall back to web/: it contains the obsolete pre-Astro website.
  [ -f _site/index.html ] || { echo 'site-smoke requires gate site-artifact first' >&2; return 1; }
  ANIMATIX_WEB_ROOT="$root/_site" run_browser_smoke site
  ANIMATIX_LAYOUT_ROOT="$root/_site" node web/tools/test/web-layout-invariants.mjs
}

gate_web_site_smoke() {
  want_nix_shell 'web-site-smoke'; want_node; want_chromium
  # Same job, same verified SDK. Assembly deliberately does not rebuild wasm.
  gate_site_artifact
  gate_site_smoke
}

gate_wasm_check() {
  want_cargo; want_wasm_std 'wasm-check'; want_nix_shell 'wasm-check'
  # animatix-web's render module is #[cfg(target_arch = "wasm32")], so a change to
  # the frame-presenting path can compile everywhere, pass every test, and still
  # break the site. This is the check that looks at it.
  # Default features are compiled immediately afterward by gate_web_build; check
  # the --no-default-features cfg matrix here without duplicating the default build.
  cargo check --locked -p animatix-web --target wasm32-unknown-unknown --no-default-features
}

gate_content_sync() {
  # python3, git and coreutils only — no toolchain, so this gate is cheap enough
  # to run on every PR.
  bash tools/content/content-sync.sh
}

gate_structure() {
  # Direct ceilings on file and function length (docs/ecs.md §7) plus
  # static analyzer/LSP architecture guardrails.
  bash tools/quality/structure.sh
  python3 tools/quality/analyzer-guardrails.py
  python3 tools/quality/ecs-guardrails.py
}

gate_meta_version() {
  want_cargo
  # Version single-source: every workspace member must inherit [workspace.package],
  # so `tools/release/bump-version.sh` (explicit version update) has exactly one place to
  # write and a hand-edited member cannot hide.
  python3 - "$root" <<'PY'
import json, re, subprocess, sys, tomllib
root = sys.argv[1]
meta = json.loads(subprocess.run(
    ["cargo", "metadata", "--format-version", "1", "--no-deps", "--locked"],
    cwd=root, check=True, capture_output=True).stdout)
with open(meta["workspace_root"] + "/Cargo.toml") as source:
    text = source.read()
m = re.search(r'^\[workspace\.package\][^\[]*?^version = "([^"]+)"', text, re.M | re.S)
if not m:
    print("error: no [workspace.package] version in the root Cargo.toml", file=sys.stderr)
    sys.exit(1)
want = m.group(1)
bad = [(p["name"], p["version"]) for p in meta["packages"] if p["version"] != want]
for package in meta["packages"]:
    with open(package["manifest_path"], "rb") as source:
        declared = tomllib.load(source).get("package", {}).get("version")
    if declared != {"workspace": True}:
        bad.append((package["name"], "must declare version.workspace = true"))
if bad:
    print("error: packages not at workspace version %s:" % want, file=sys.stderr)
    for name, ver in bad:
        print("  %s = %s" % (name, ver), file=sys.stderr)
    sys.exit(1)
print("all %d workspace packages at version %s" % (len(meta["packages"]), want))
PY
}

# The honesty gate. Without it the duplication this file removes simply returns:
# someone adds a `run: cargo test ...` line to a workflow, it passes, and the next
# person copies that instead of registering a gate.
gate_workflows() {
  local bad=0 f
  for f in .github/workflows/*.yml .github/workflows/*.yaml; do
    [ -e "$f" ] || continue
    if awk '
      # A `run:` key opens a block; its body is every later line indented deeper.
      /^[[:space:]]*-[[:space:]]+run:[[:space:]]*/ { inrun = 1; indent = match($0, /[^[:space:]]/); inline = $0; sub(/^[[:space:]]*-[[:space:]]+run:[[:space:]]*/, "", inline); body(inline, FILENAME, FNR); next }
      /^[[:space:]]*run:[[:space:]]*/            { inrun = 1; indent = match($0, /[^[:space:]]/); inline = $0; sub(/^[[:space:]]*run:[[:space:]]*/, "", inline); body(inline, FILENAME, FNR); next }
      { if (inrun) { if ($0 ~ /^[[:space:]]*$/ || match($0, /[^[:space:]]/) > indent) body($0, FILENAME, FNR); else inrun = 0 } }
      END { exit 0 }
      function body(line, file, n,    trimmed) {
        trimmed = line
        sub(/^[[:space:]]+/, "", trimmed)
        if (trimmed == "" || trimmed ~ /^#/) return
        # Commands that mean "build/test/lint this repo" must be a gate. Matched
        # anywhere in the line, not just at the start: `nix develop --command cargo
        # build ...` is the same command wearing the shell as a prefix.
        if (trimmed ~ /(^|[ ;])cargo[ ]/ || trimmed ~ /tools\// || trimmed ~ /scripts\//) {
          if (trimmed !~ /tools\/ci\/ci\.sh/) { printf "%s:%d: %s\n", file, n, trimmed; bad = 1 }
        }
      }
    ' "$f" | grep .; then
      bad=1
    fi
  done
  if [ "$bad" -ne 0 ]; then
    cat >&2 <<'MSG'
error: the workflow lines above run cargo or a repository tool directly.
       Every check is a gate in tools/ci/ci.sh — add or reuse one and call
       `tools/ci/ci.sh gate <name>`. A command typed into YAML is a command
       that local CI, the other workflows and the release pipeline do not run.
MSG
    return 1
  fi
  echo "workflows route every command through tools/ci/ci.sh"

  # A job-level `if:` is evaluated before matrix expansion; GitHub rejects the
  # whole workflow with "Unrecognized named-value: 'matrix'". Step-level `if:`
  # (eight spaces) may use matrix.*, so only flag the four-space job scope.
  if grep -nE '^    if:.*\bmatrix\.' .github/workflows/*.yml .github/workflows/*.yaml 2>/dev/null; then
    cat >&2 <<'MSG'
error: a job-level `if:` references matrix.* — GitHub evaluates job-level
       conditions before the matrix exists and refuses the whole workflow.
       Move the condition into the matrix/matrix-generation step instead.
MSG
    return 1
  fi

  # Parity check: every pr/release gate must be scheduled in JOB_TABLE, every
  # job gate must exist in GATE_TABLE, and the job's shell/os/stage/setup must
  # be compatible with every gate it runs. The old check compared gate names
  # only, which let a `web` gate run in a `web-ci` job and a site-stage gate sit
  # in no matrix at all without a word.
  python3 tools/ci/ci-registry-check.py "$GATE_TABLE" "$JOB_TABLE"
}

gate_eparts_macos() { gate_eparts; }

gate_eparts() {
  want_cargo
  cargo check -p eparts --all-targets
  cargo check -p eparts --features theme-json --all-targets
  cargo test -p eparts --lib --example consumer_smoke
  cargo test -p eparts --lib --features theme-json
}

gate_theme_sync() {
  want_cargo
  cargo xtask sync-theme --check
}

gate_audit() {
  want_nix_shell 'audit'
  command -v cargo-audit >/dev/null 2>&1 || cargo audit --version >/dev/null 2>&1 || {
    echo "error: cargo-audit not in this shell — it comes from nixpkgs in devShells.default" >&2
    return 1
  }
  python3 tools/ci/security-audit.py
}

gate_release_resolve() {
  local tag
  if [ "${GITHUB_EVENT_NAME:-}" = workflow_dispatch ]; then
    tag="${DISPATCHED:-}"
  elif [ "${GITHUB_EVENT_NAME:-}" = push ] && [ "${GITHUB_REF:-}" = "refs/tags/${TAGGED:-}" ]; then
    tag="${TAGGED:-}"
  else
    echo 'release resolution requires an explicit tag push or manual dispatch' >&2
    return 1
  fi
  local args=(resolve "$tag" --github-output "$GITHUB_OUTPUT")
  if [ "${GITHUB_EVENT_NAME:-}" = push ]; then
    args+=(--expected-commit "$GITHUB_SHA")
  fi
  python3 tools/release/release.py "${args[@]}"
  local publish=false
  if [ "${GITHUB_EVENT_NAME:-}" = push ] || [ "${PUBLISH_RELEASE:-false}" = true ]; then
    publish=true
  fi
  echo "publish=$publish" >> "$GITHUB_OUTPUT"
}

gate_release_verify() {
  python3 tools/release/release.py verify "$ANIMATIX_RELEASE_VERSION" \
    --expected-commit "$ANIMATIX_RELEASE_COMMIT" \
    --expected-tag-object "$ANIMATIX_RELEASE_TAG_OBJECT" --remote origin
}

gate_release_notes() {
  python3 tools/release/release.py notes "$ANIMATIX_RELEASE_VERSION" \
    --expected-commit "$ANIMATIX_RELEASE_COMMIT" \
    --expected-tag-object "$ANIMATIX_RELEASE_TAG_OBJECT" --output target/release-notes.md
}

# ── release-stage gates ───────────────────────────────────────────────────────
gate_site_artifact() {
  # Assemble only — the Pages release job deploys this directory, and it owes nobody a zip.
  # Packaging the same tree into a release asset is dist-site.
  bash web/tools/site/site-artifact.sh _site
}

gate_dist_site() {
  bash tools/release/dist-package.sh site
}

gate_dist_web_sdk() {
  bash tools/release/dist-package.sh web-sdk
}

gate_dist_npm_sdk() {
  bash tools/release/dist-package.sh npm-sdk
}

gate_native_windows_render() {
  want_cargo
  cargo build --locked --profile dist -p animatix-cli
  python3 tools/release/native/windows-render-diagnostics.py
}

gate_sync_wiki() {
  python3 tools/docs/sync-wiki.py \
    --source-dir "${ANIMATIX_WIKI_SOURCE_DIR:-docs}" \
    --output-dir "${ANIMATIX_WIKI_OUTPUT_DIR:-wiki-repo}" \
    --repo "${GITHUB_REPOSITORY:?GITHUB_REPOSITORY is required}" \
    --branch "${ANIMATIX_WIKI_BRANCH:-main}"
}

gate_nightly_check_changes() {
  bash tools/release/sidecar-dist.sh nightly-check-changes
}

gate_dist_sidecar_linux_x86_64() {
  bash tools/release/sidecar-dist.sh linux-x86_64
}

gate_dist_sidecar_linux_aarch64() {
  bash tools/release/sidecar-dist.sh linux-aarch64
}

gate_dist_sidecar_macos() {
  bash tools/release/sidecar-dist.sh macos
}

gate_dist_sidecar_windows() {
  bash tools/release/sidecar-dist.sh windows-x86_64
}

gate_dist_bundle_checksums() {
  bash tools/release/sidecar-dist.sh bundle-checksums "${ANIMATIX_BUNDLE_DIR:-bundle}"
}

# ── setup ─────────────────────────────────────────────────────────────────────
# Provisioning the runner needs that is *not* a toolchain. The toolchain hints
# (rust-stable / rust-nightly / node / nix) are installed by GitHub Actions and
# verified here, because a script that installs a toolchain inside a job that
# already picked one is how two toolchains end up on PATH.
setup_one() {
  case "$1" in
    ffmpeg|gpu)
      echo "setup $1: provided by the nix dev shell; nothing to install here"
      ;;
    wasm-bindgen)
      # The CLI must equal the crate's `=0.2.128` pin exactly; a mismatch fails
      # at glue generation, several build minutes in. Version read from the pin.
      # .#web-build already carries the verified pinned CLI, so this is a no-op
      # inside that shell; the non-Nix fallback downloads and checks the tarball.
      # shellcheck source=web/tools/build/wasm-tools.sh
      . web/tools/build/wasm-tools.sh
      local want
      want="$(wbg_pin)"
      if command -v wasm-bindgen >/dev/null 2>&1 && \
         [ "$(wasm-bindgen --version | awk '{print $NF}')" = "$want" ]; then
        echo "setup wasm-bindgen: $(wasm-bindgen --version) already on PATH"
      else
        install_wbg
      fi
      ;;
    rust-stable|rust-nightly|node|nix|none)
      echo "setup $1: provided by the workflow's own steps; nothing to install here"
      ;;
    *)
      echo "error: unknown setup token: $1" >&2
      return 1
      ;;
  esac
}

# ── dispatch ──────────────────────────────────────────────────────────────────
run_gate() {
  local name="$1" fn required start_s
  fn="gate_$(tr '-' '_' <<<"$name")"
  if ! declare -F "$fn" >/dev/null; then
    echo "error: no gate named '$name'" >&2
    echo "known gates:" >&2
    gate_names >&2
    return 2
  fi
  required="$(gate_shell "$name")"
  printf '\n\033[1m── gate: %s (shell=%s)\033[0m\n' "$name" "$required"
  if [ "$required" != native ] && [ "$required" != none ]; then
    want_nix_shell "$name"
    if [ "${ANIMATIX_CI_SHELL:-}" != "$required" ]; then
      echo "error: $name requires shell=$required; got ${ANIMATIX_CI_SHELL:-unmarked}. Start from a clean shell: $(shell_for "$required") tools/ci/ci.sh gate $name" >&2
      return 1
    fi
  fi
  start_s="$SECONDS"
  "$fn"
  printf 'OK gate: %s (%ss)\n' "$name" "$((SECONDS - start_s))"
}

run_explicit_gates() {
  local arg g gates=()
  for arg in "$@"; do
    for g in $arg; do
      gates+=("$g")
    done
  done

  local has_text_parity=0 has_web_smoke=0 has_web_transactions=0
  local has_wasm_check=0 has_web_site_smoke=0
  for g in "${gates[@]}"; do
    [ "$g" = "text-parity" ] && has_text_parity=1
    [ "$g" = "web-smoke" ] && has_web_smoke=1
    [ "$g" = "web-transactions" ] && has_web_transactions=1
    [ "$g" = "wasm-check" ] && has_wasm_check=1
    [ "$g" = "web-site-smoke" ] && has_web_site_smoke=1
  done

  local parity_pid="" parity_log="" parity_rc=0
  local wasm_check_pid="" wasm_check_log="" wasm_check_rc=0
  local built_site_in_job=0

  await_bg_gate() {
    local pid="$1" log="$2" rc=0
    if wait "$pid"; then rc=0; else rc=$?; fi
    cat "$log"
    rm -f "$log"
    return "$rc"
  }

  cleanup_bg_gates() {
    if [ -n "${parity_pid:-}" ]; then
      kill "$parity_pid" 2>/dev/null || true
      wait "$parity_pid" 2>/dev/null || true
      rm -f "${parity_log:-}"
      parity_pid=""
    fi
    if [ -n "${wasm_check_pid:-}" ]; then
      kill "$wasm_check_pid" 2>/dev/null || true
      wait "$wasm_check_pid" 2>/dev/null || true
      rm -f "${wasm_check_log:-}"
      wasm_check_pid=""
    fi
  }
  trap cleanup_bg_gates EXIT

  for g in "${gates[@]}"; do
    # Overlap native text-parity compilation/run with web-raster-proof,
    # web-smoke, and web-transactions (Cargo serializes any concurrent build
    # lock automatically; await before wasm-check or web-site-smoke).
    if [ "$g" = "text-parity" ] && [ "$has_text_parity" -eq 1 ] && { [ "$has_web_smoke" -eq 1 ] || [ "$has_web_transactions" -eq 1 ]; }; then
      parity_log="$(mktemp)"
      ( renice -n 10 "$BASHPID" >/dev/null 2>&1 || true; CARGO_BUILD_JOBS=2 run_gate text-parity ) >"$parity_log" 2>&1 &
      parity_pid=$!
      continue
    fi

    if [ -n "$parity_pid" ] && [ "$g" != "web-raster-proof" ] && [ "$g" != "web-smoke" ] && [ "$g" != "web-transactions" ]; then
      if await_bg_gate "$parity_pid" "$parity_log"; then parity_rc=0; else parity_rc=$?; fi
      parity_pid=""
      [ "$parity_rc" -eq 0 ] || return "$parity_rc"
    fi

    # Overlap wasm-check (cargo check --no-default-features) with browser-bound
    # web-site-smoke (zero shared write targets and no Cargo calls in web-site-smoke).
    if [ "$g" = "wasm-check" ] && [ "$has_wasm_check" -eq 1 ] && [ "$has_web_site_smoke" -eq 1 ]; then
      wasm_check_log="$(mktemp)"
      ( renice -n 10 "$BASHPID" >/dev/null 2>&1 || true; CARGO_BUILD_JOBS=2 run_gate wasm-check ) >"$wasm_check_log" 2>&1 &
      wasm_check_pid=$!
      continue
    fi

    if [ -n "$wasm_check_pid" ] && [ "$g" != "web-site-smoke" ]; then
      if await_bg_gate "$wasm_check_pid" "$wasm_check_log"; then wasm_check_rc=0; else wasm_check_rc=$?; fi
      wasm_check_pid=""
      [ "$wasm_check_rc" -eq 0 ] || return "$wasm_check_rc"
    fi

    if [ "$g" = "web-site-smoke" ] && [ "$built_site_in_job" -eq 1 ]; then
      ANIMATIX_REUSE_SITE_BUILD=1 run_gate "$g"
    else
      run_gate "$g"
    fi

    if [ "$g" = "web-transactions" ] || [ "$g" = "site-build" ]; then
      built_site_in_job=1
    fi
  done

  if [ -n "$parity_pid" ]; then
    if await_bg_gate "$parity_pid" "$parity_log"; then parity_rc=0; else parity_rc=$?; fi
    parity_pid=""
    [ "$parity_rc" -eq 0 ] || return "$parity_rc"
  fi

  if [ -n "$wasm_check_pid" ]; then
    if await_bg_gate "$wasm_check_pid" "$wasm_check_log"; then wasm_check_rc=0; else wasm_check_rc=$?; fi
    wasm_check_pid=""
    [ "$wasm_check_rc" -eq 0 ] || return "$wasm_check_rc"
  fi

  trap - EXIT
}

gate_names() {
  awk -F'|' -v s="${1:-}" 'NF>1 && $1!="" && (s=="" || s=="all" || $5==s) { if (!seen[$1]++) print $1 }' <<<"$GATE_TABLE"
}

rows() {
  awk -F'|' -v s="${1:-}" 'NF>1 && $1!="" && (s=="" || s=="all" || $5==s) { printf "%s\t%s\t%s\t%s\t%s\n", $1, $2, $3, $4, $5 }' <<<"$GATE_TABLE"
}

job_rows() {
  awk -F'|' -v s="${1:-}" 'NF>1 && $1!="" && ((s=="" || s=="all") ? ($6=="pr" || $6=="release") : $6==s) { printf "%s\t%s\t%s\t%s\t%s\t%s\t%s\n", $1, $2, $3, $4, $5, $6, $7 }' <<<"$JOB_TABLE"
}

stage="${2:-}"
case "${1:-}" in
  --list)
    rows "$stage"
    ;;
  --matrix)
    case "$stage" in
      ""|all|pr|release) ;;
      *)
        echo "error: --matrix supports pr|release only; '$stage' gates are composite (run by name)" >&2
        exit 2
        ;;
    esac
    # Retain the manual --skip-web compatibility filter; never put matrix context
    # in a job-level if.
    if [ "${3:-}" = "--skip-web" ]; then
      job_rows "$stage" | grep -v '^Web Build'$'\t' || true
    else
      job_rows "$stage"
    fi | python3 -c '
import json, sys
rows = [l.rstrip("\n").split("\t") for l in sys.stdin if l.strip()]
print(json.dumps({"include": [
    {"name": "%s (%s)" % (n, o) if not n.endswith(")") else n,
     "gate": g, "shell": s, "os": o, "setup": d, "stage": st, "id": ident}
    for n, g, s, o, d, st, ident in rows]}))
'
    ;;
  gates)
    gate_names "$stage" | while read -r g; do
      printf '%-14s %-8s shell=%-7s setup=%s\n' "$g" "$(gate_stage "$g")" "$(gate_shell "$g")" "$(gate_setup "$g")"
    done
    ;;
  shell) shift; shell_for "$(gate_shell "${1:?usage: ci.sh shell <gate>}")"
    ;;
  gate)
    shift
    [ $# -ge 1 ] || { echo "usage: ci.sh gate <name> [<name>…]" >&2; exit 2; }
    run_explicit_gates "$@"
    ;;
  setup)
    shift
    [ $# -ge 1 ] || { echo "usage: ci.sh setup <token>…" >&2; exit 2; }
    for arg in "$@"; do
      for t in $arg; do setup_one "$t"; done
    done
    ;;
  all)
    if [ -z "$stage" ] || [ "$stage" = all ]; then
      { gate_names pr; gate_names release; } | awk '!seen[$0]++' |
        while read -r g; do run_gate "$g"; done
    elif [ "$stage" = control ]; then
      echo "error: control gates require an explicit gate name" >&2
      exit 2
    elif [ "$stage" = pr ] || [ "$stage" = release ] || [ "$stage" = site ]; then
      gate_names "$stage" | while read -r g; do run_gate "$g"; done
    else
      echo "error: unknown stage: $stage" >&2
      exit 2
    fi
    ;;
  ""|-h|--help)
    sed -n '1,/^set -euo pipefail/p' "${BASH_SOURCE[0]}" | sed '$d' | sed 's/^# \{0,1\}//'
    ;;
  *)
    echo "error: unknown command: $1" >&2
    echo "usage: ci.sh [--list|--matrix|gates|shell <gate>|gate <name>…|setup <token>…|all] [pr|release|all]" >&2
    exit 2
    ;;
esac
