#!/bin/sh
# Fetch the prebuilt PDFium shared library (bblanchon/pdfium-binaries, MIT
# packaging; PDFium itself BSD-3-Clause + bundled third-party licences, see
# licenses/ inside the archive). Pinned to the API version pdfium-render 0.9.8
# targets by default (feature pdfium_latest = pdfium_8179).
# usage: tools/pdfium/fetch.sh [mac-arm64|mac-x64|win-x64|linux-x64]
set -eu
TAG=chromium/8179
ROOT=$(cd "$(dirname "$0")/../.." && pwd)
PLAT=${1:-}
if [ -z "$PLAT" ]; then
  case "$(uname -s)-$(uname -m)" in
    Darwin-arm64) PLAT=mac-arm64 ;;
    Darwin-x86_64) PLAT=mac-x64 ;;
    Linux-x86_64) PLAT=linux-x64 ;;
    MINGW*|MSYS*|CYGWIN*) PLAT=win-x64 ;;
    *) echo "unsupported platform; pass one explicitly" >&2; exit 2 ;;
  esac
fi
case "$PLAT" in
  mac-arm64) SHA=44b7c6f55dd33454d0909728bd0adf6c86a8e141b36f07a6b6f50e228e1dfb46 ;;
  win-x64)   SHA=836a77c9053f624839c66010cddea7b675628a36b8831d2330178bb169d241b6 ;;
  linux-x64) SHA=b4766a6bf2856efbcc6c3cc7d6ae9022bdc6bb36ddc1acdd92d1f1873f773f4b ;;
  *) echo "no pinned checksum for $PLAT" >&2; exit 2 ;;
esac
DL="$ROOT/data/pdfium-dl"; OUT="$ROOT/data/pdfium/$PLAT"
mkdir -p "$DL" "$OUT"
TGZ="$DL/pdfium-$PLAT.tgz"
if [ ! -f "$TGZ" ]; then
  curl -fL --retry 3 -o "$TGZ.part" "https://github.com/bblanchon/pdfium-binaries/releases/download/$TAG/pdfium-$PLAT.tgz"
  mv "$TGZ.part" "$TGZ"
fi
if command -v sha256sum >/dev/null 2>&1; then GOT=$(sha256sum "$TGZ" | cut -d' ' -f1); else GOT=$(shasum -a 256 "$TGZ" | cut -d' ' -f1); fi
[ "$GOT" = "$SHA" ] || { echo "checksum mismatch for $TGZ: $GOT" >&2; exit 1; }
tar -xzf "$TGZ" -C "$OUT"
echo "$OUT"
