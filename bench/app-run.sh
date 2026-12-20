#!/bin/sh
# Run the Tauri app once in a bench mode and print its JSON report.
#   bench/app-run.sh <mode> <out.json> [extra env assignments...]
# Kills the app after BS_APP_TIMEOUT seconds (default 120) if it hangs.
set -eu
mode=$1; out=$2; shift 2
bin=${BS_APP_BIN:-target/release/bookshelf-app}
[ -x "$bin" ] || bin="$bin.exe"
rm -f "$out"
t0=$(python3 -I -c 'import time;print(int(time.time()*1000))')
env BS_BENCH="$mode" BS_BENCH_OUT="$out" BS_T0_MS="$t0" "$@" "$bin" ${BS_APP_ARGS:-} 2>>"${out%.json}.log" &
pid=$!
( sleep "${BS_APP_TIMEOUT:-120}"; kill "$pid" 2>/dev/null ) >/dev/null 2>&1 &
watchdog=$!
wait "$pid" || true
kill "$watchdog" 2>/dev/null || true
wait "$watchdog" 2>/dev/null || true
[ -f "$out" ] && cat "$out" || { echo "no report (timeout?) — see ${out%.json}.log" >&2; exit 1; }
