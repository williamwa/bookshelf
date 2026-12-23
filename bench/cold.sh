#!/bin/sh
# Approximate cold-cache start for spike ① without sudo (no `purge`):
# metadata.db lives on a disk image that is detached/re-attached before every
# run, so the guest filesystem's vnode/UBC cache is dropped. Caveat: the host
# may still cache the .dmg's backing blocks; see docs/M0-REPORT.md.
# The image is built per call and deleted on exit.
# usage: bench/cold.sh <library dir> [runs] > results.jsonl
set -eu
LIB=${1:?library dir}; RUNS=${2:-5}
ROOT=$(cd "$(dirname "$0")/.." && pwd)
BIN="$ROOT/target/release/calibre-bench"
TMP="$ROOT/bench/tmp"; mkdir -p "$TMP"
NAME=$(basename "$LIB")
IMG="$TMP/$NAME.sparseimage"
MNT="$TMP/mnt-$NAME"
cleanup() {
  hdiutil detach -quiet -force "$MNT" >/dev/null 2>&1 || true
  rm -f "$IMG"
  rmdir "$MNT" 2>/dev/null || true
}
trap cleanup EXIT
trap 'exit 130' INT TERM HUP
cleanup  # leftovers of a killed run
SZ=$(( $(stat -f %z "$LIB/metadata.db") / 1048576 * 2 + 64 ))
hdiutil create -quiet -size ${SZ}m -type SPARSE -fs APFS -volname "bs-$NAME" "$TMP/$NAME" >&2
hdiutil attach -quiet -nobrowse -mountpoint "$MNT" "$IMG" >&2
mkdir -p "$MNT/lib" && cp "$LIB/metadata.db" "$MNT/lib/"
hdiutil detach -quiet "$MNT" >&2
i=0
while [ $i -lt "$RUNS" ]; do
  hdiutil attach -quiet -nobrowse -readonly -mountpoint "$MNT" "$IMG" >&2
  T0=$(python3 -I -c 'import time;print(time.time())')
  "$BIN" --lib "$MNT/lib" --search-iters 3 | python3 -I -c "
import json,sys,time; d=json.load(sys.stdin); d['mode']='cold-dmg'; d['run']=$i
d['wall_incl_exec_ms']=(time.time()-$T0)*1000; print(json.dumps(d))"
  hdiutil detach -quiet "$MNT" >&2
  i=$((i+1))
done
