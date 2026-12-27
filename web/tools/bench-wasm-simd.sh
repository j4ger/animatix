#!/usr/bin/env bash
# Build and compare `animatix-web` (`wasm32-unknown-unknown`) across baseline,
# `+simd128` (`-Oz`), and `+simd128` (`-O2`) configurations, measuring raw and
# gzipped `.wasm` sizes against the 3.5 MB (3,500,000 B) shipping gzip budget.
#
# Optional tools:
#   - `wasm-opt` (binaryen): if present, runs the shipping `-Oz`/`-O2` strip pass
#     and enforces the 3.5 MB (3,500,000 B) gzip budget on the default shipping variant.
#   - `wasmtime`: if present, validates `+simd128` compilation via `wasmtime compile -W simd=y`.
#
# Usage:
#   bash web/tools/bench-wasm-simd.sh [--variants baseline-oz,simd128-oz,simd128-o2,simd128-o3] [--exec] [--budget-mb 3.5] [--out-dir <dir>]

set -euo pipefail

root="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
cd "$root"

variants_csv="baseline-oz,simd128-oz,simd128-o2"
budget_mb="3.5"
out_dir="${TMPDIR:-/tmp}/animatix-wasm-simd-bench-$$"
keep_artifacts=0
run_exec_bench=0

while [ $# -gt 0 ]; do
  case "$1" in
    --exec)
      run_exec_bench=1
      shift
      ;;
    --variants)
      variants_csv="${2:?missing value for --variants}"
      shift 2
      ;;
    --budget-mb)
      budget_mb="${2:?missing value for --budget-mb}"
      shift 2
      ;;
    --out-dir)
      out_dir="${2:?missing value for --out-dir}"
      keep_artifacts=1
      shift 2
      ;;
    -h|--help)
      sed -n '2,12p' "$0"
      exit 0
      ;;
    *)
      echo "error: unknown argument: $1" >&2
      exit 2
      ;;
  esac
done

if ! command -v rustc >/dev/null || [ ! -d "$(rustc --print sysroot)/lib/rustlib/wasm32-unknown-unknown" ]; then
  echo "error: wasm32-unknown-unknown target is required (run: rustup target add wasm32-unknown-unknown)" >&2
  exit 1
fi
command -v cargo >/dev/null || { echo "error: cargo is required" >&2; exit 1; }
command -v gzip >/dev/null || { echo "error: gzip is required" >&2; exit 1; }

target_dir="${CARGO_TARGET_DIR:-$root/target}"
mkdir -p "$out_dir"
if [ "$keep_artifacts" -eq 0 ]; then
  trap 'rm -rf "$out_dir"' EXIT
fi

has_wasm_opt=0
if command -v wasm-opt >/dev/null 2>&1; then
  has_wasm_opt=1
fi
has_wasmtime=0
if command -v wasmtime >/dev/null 2>&1; then
  has_wasmtime=1
fi

budget_bytes=$(python3 -c "import sys; print(int(round(float(sys.argv[1]) * 1_000_000)))" "$budget_mb")
raw_budget_bytes=9000000

echo "================================================================================"
echo "Animatix WASM simd128 / opt-level build & size benchmark"
echo "  rustc:      $(rustc --version)"
echo "  variants:   $variants_csv"
echo "  gzip limit: ${budget_mb} MB (${budget_bytes} bytes, post-wasm-opt decimal shipping budget; raw <= ${raw_budget_bytes} B)"
echo "  wasm-opt:   $([ "$has_wasm_opt" -eq 1 ] && wasm-opt --version || echo "not installed (skipping post-link wasm-opt pass)")"
echo "  wasmtime:   $([ "$has_wasmtime" -eq 1 ] && wasmtime --version || echo "not installed (skipping host wasmtime simd128 check)")"
echo "================================================================================"
echo ""

IFS=',' read -r -a variants <<< "$variants_csv"
summary_tsv="$out_dir/summary.tsv"
printf "variant\topt_level\tsimd128\traw_bytes\tgzip_bytes\topt_raw_bytes\topt_gzip_bytes\tbuild_s\n" > "$summary_tsv"

base_rustflags="${RUSTFLAGS:-}"
budget_failed=0

for variant in "${variants[@]}"; do
  case "$variant" in
    baseline-oz)
      opt_level="z"
      simd_flag=""
      simd_label="off"
      wopt_flag="-Oz"
      ;;
    simd128-oz)
      opt_level="z"
      simd_flag="-C target-feature=+simd128"
      simd_label="on"
      wopt_flag="-Oz"
      ;;
    baseline-o2)
      opt_level="2"
      simd_flag=""
      simd_label="off"
      wopt_flag="-O2"
      ;;
    simd128-o2)
      opt_level="2"
      simd_flag="-C target-feature=+simd128"
      simd_label="on"
      wopt_flag="-O2"
      ;;
    baseline-o3)
      opt_level="3"
      simd_flag=""
      simd_label="off"
      wopt_flag="-O3"
      ;;
    simd128-o3)
      opt_level="3"
      simd_flag="-C target-feature=+simd128"
      simd_label="on"
      wopt_flag="-O3"
      ;;
    *)
      echo "error: unsupported variant '$variant' (expected baseline-oz, simd128-oz, baseline-o2, simd128-o2, baseline-o3, or simd128-o3)" >&2
      exit 2
      ;;
  esac

  echo "--> Building variant: $variant (opt-level=$opt_level, simd128=$simd_label)"
  start_ns=$(python3 -c 'import time; print(time.monotonic_ns())')

  variant_rustflags="$base_rustflags"
  if [ -n "$simd_flag" ]; then
    variant_rustflags="${variant_rustflags:+$variant_rustflags }$simd_flag"
  fi

  env \
    RUSTFLAGS="$variant_rustflags" \
    CARGO_PROFILE_WASM_RELEASE_OPT_LEVEL="$opt_level" \
    cargo build --locked -p animatix-web --target wasm32-unknown-unknown --profile wasm-release

  end_ns=$(python3 -c 'import time; print(time.monotonic_ns())')
  build_s=$(python3 -c "print(f'{($end_ns - $start_ns) / 1e9:.1f}')")

  src_wasm="$target_dir/wasm32-unknown-unknown/wasm-release/animatix_web.wasm"
  if [ ! -f "$src_wasm" ]; then
    echo "error: expected built wasm at $src_wasm" >&2
    exit 1
  fi

  dst_wasm="$out_dir/${variant}.wasm"
  cp "$src_wasm" "$dst_wasm"
  gzip -9 -c "$dst_wasm" > "${dst_wasm}.gz"
  raw_bytes=$(wc -c < "$dst_wasm" | tr -d ' ')
  gzip_bytes=$(wc -c < "${dst_wasm}.gz" | tr -d ' ')

  opt_raw_bytes="-"
  opt_gzip_bytes="-"
  if [ "$has_wasm_opt" -eq 1 ]; then
    opt_wasm="$out_dir/${variant}.opt.wasm"
    wasm-opt "$wopt_flag" \
      --strip-debug --strip-producers --converge --zero-filled-memory \
      --enable-simd --enable-bulk-memory --enable-nontrapping-float-to-int \
      --enable-sign-ext --enable-mutable-globals \
      -o "$opt_wasm" "$dst_wasm"
    gzip -9 -c "$opt_wasm" > "${opt_wasm}.gz"
    opt_raw_bytes=$(wc -c < "$opt_wasm" | tr -d ' ')
    opt_gzip_bytes=$(wc -c < "${opt_wasm}.gz" | tr -d ' ')

    # Enforce the 3.5 MB (3,500,000 B) shipping gzip budget & 9.0 MB raw budget on the default shipping profile
    # (simd128-oz) and baseline-oz once wasm-opt has stripped custom sections.
    if [ "$variant" = "simd128-oz" ] || [ "$variant" = "baseline-oz" ]; then
      if [ "$opt_gzip_bytes" -gt "$budget_bytes" ] || [ "$opt_raw_bytes" -gt "$raw_budget_bytes" ]; then
        budget_failed=1
      fi
    fi
  fi

  printf "%s\t%s\t%s\t%s\t%s\t%s\t%s\t%s\n" \
    "$variant" "$opt_level" "$simd_label" "$raw_bytes" "$gzip_bytes" \
    "$opt_raw_bytes" "$opt_gzip_bytes" "$build_s" >> "$summary_tsv"
done

echo ""
python3 - "$summary_tsv" "$budget_bytes" "$raw_budget_bytes" << 'EOF'
import csv, sys

tsv_path = sys.argv[1]
budget_bytes = int(sys.argv[2])
raw_budget_bytes = int(sys.argv[3])

rows = []
with open(tsv_path, newline="") as f:
    for r in csv.DictReader(f, delimiter="\t"):
        rows.append(r)

baseline_gz = None
for r in rows:
    if r["variant"] == "baseline-oz":
        baseline_gz = int(r["gzip_bytes"])
        break

has_opt = any(r["opt_gzip_bytes"] != "-" for r in rows)

def mb(n):
    return f"{int(n) / 1_000_000:.2f} MB"

if has_opt:
    print(f"{'VARIANT':<14} {'OPT':>3} {'SIMD':>4} {'RAW':>10} {'GZIP':>10} {'WOPT-RAW':>10} {'WOPT-GZ':>10} {'DELTA':>9} {'BUDGET':>8} {'BUILD':>6}")
else:
    print(f"{'VARIANT':<14} {'OPT':>3} {'SIMD':>4} {'RAW':>10} {'GZIP':>10} {'DELTA':>9} {'BUDGET':>8} {'BUILD':>6}")

for r in rows:
    gz = int(r["gzip_bytes"])
    delta = "-"
    if baseline_gz is not None and r["variant"] != "baseline-oz":
        pct = (gz - baseline_gz) / baseline_gz * 100.0
        delta = f"{pct:+.2f}%"
    if has_opt:
        opt_gz = int(r["opt_gzip_bytes"])
        opt_raw = int(r["opt_raw_bytes"])
        status = "PASS" if (opt_gz <= budget_bytes and opt_raw <= raw_budget_bytes) else "OVER"
        print(
            f"{r['variant']:<14} {r['opt_level']:>3} {r['simd128']:>4} "
            f"{mb(r['raw_bytes']):>10} {mb(r['gzip_bytes']):>10} "
            f"{mb(r['opt_raw_bytes']):>10} {mb(r['opt_gzip_bytes']):>10} "
            f"{delta:>9} {status:>8} {r['build_s']:>5}s"
        )
    else:
        status = "PASS" if gz <= budget_bytes else "PRE-WOPT"
        print(
            f"{r['variant']:<14} {r['opt_level']:>3} {r['simd128']:>4} "
            f"{mb(r['raw_bytes']):>10} {mb(r['gzip_bytes']):>10} "
            f"{delta:>9} {status:>8} {r['build_s']:>5}s"
        )
EOF

echo ""
if [ "$has_wasm_opt" -eq 0 ]; then
  echo "Note: \`wasm-opt\` is not installed; reported sizes are pre-wasm-opt rustc cdylib outputs."
  echo "      Install binaryen (or enter \`nix develop .#web-build\`) to run the shipping wasm-opt pass"
  echo "      and enforce the ${budget_mb} MB (${budget_bytes} B) post-wasm-opt gzip budget."
fi
if [ "$has_wasmtime" -eq 0 ]; then
  echo "Note: \`wasmtime\` is not installed; skipped host \`wasmtime -W simd=y\` compilation/microbenchmark."
  echo "      Install wasmtime (https://wasmtime.dev) to run host-side SIMD128 execution checks."
else
  echo "--> Validating simd128 module compilation with wasmtime..."
  for variant in "${variants[@]}"; do
    if [ -f "$out_dir/${variant}.wasm" ]; then
      wasmtime compile -W simd=y -o "$out_dir/${variant}.cwasm" "$out_dir/${variant}.wasm" \
        && echo "    wasmtime compile -W simd=y ($variant): OK" \
        || echo "    wasmtime compile -W simd=y ($variant): FAILED"
    fi
  done
fi

if [ "$run_exec_bench" -eq 1 ]; then
  if ! command -v node >/dev/null 2>&1; then
    echo "error: --exec requires node (V8 WASM SIMD128 host)" >&2
    exit 1
  fi
  echo ""
  echo "--> Running host-side V8 WASM SIMD128 execution micro-benchmarks (--features wasm-bench)..."
  for variant in "${variants[@]}"; do
    case "$variant" in
      baseline-oz) opt_level="z"; simd_flag=""; wopt_flag="-Oz" ;;
      simd128-oz)  opt_level="z"; simd_flag="-C target-feature=+simd128"; wopt_flag="-Oz" ;;
      baseline-o2) opt_level="2"; simd_flag=""; wopt_flag="-O2" ;;
      simd128-o2)  opt_level="2"; simd_flag="-C target-feature=+simd128"; wopt_flag="-O2" ;;
      baseline-o3) opt_level="3"; simd_flag=""; wopt_flag="-O3" ;;
      simd128-o3)  opt_level="3"; simd_flag="-C target-feature=+simd128"; wopt_flag="-O3" ;;
    esac
    variant_rustflags="$base_rustflags"
    if [ -n "$simd_flag" ]; then
      variant_rustflags="${variant_rustflags:+$variant_rustflags }$simd_flag"
    fi
    env       RUSTFLAGS="$variant_rustflags"       CARGO_PROFILE_WASM_RELEASE_OPT_LEVEL="$opt_level"       cargo build --locked -p animatix-web --target wasm32-unknown-unknown --profile wasm-release --features wasm-bench
    bench_wasm="$out_dir/${variant}.bench.wasm"
    cp "$target_dir/wasm32-unknown-unknown/wasm-release/animatix_web.wasm" "$bench_wasm"
    if [ "$has_wasm_opt" -eq 1 ]; then
      wasm-opt "$wopt_flag"         --strip-debug --strip-producers --converge --zero-filled-memory         --enable-simd --enable-bulk-memory --enable-nontrapping-float-to-int         --enable-sign-ext --enable-mutable-globals         -o "${bench_wasm}.opt" "$bench_wasm"
      bench_wasm="${bench_wasm}.opt"
    fi
    echo "  [$variant]"
    node "$root/web/tools/bench-wasm-exec.mjs" "$bench_wasm"
  done
fi

if [ "$budget_failed" -ne 0 ]; then
  echo ""
  echo "error: post-wasm-opt size exceeded ${budget_mb} MB gzip (${budget_bytes} B) or 9.0 MB raw (${raw_budget_bytes} B) budget." >&2
  exit 1
fi
