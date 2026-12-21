#!/bin/sh
# Download the Open Library dump inputs for sample.py (CC0 data, official dumps on archive.org).
#   EDITIONS_BYTES: size of the editions-dump prefix to fetch (default 400 MiB of ~12.7 GB)
set -eu
DUMP=${OL_DUMP:-ol_dump_2026-11-30}
DATE=${DUMP#ol_dump_}
OUT=${1:-data/ol}
BYTES=${EDITIONS_BYTES:-419430400}
mkdir -p "$OUT"
curl -fL -r 0-$((BYTES - 1)) "https://archive.org/download/$DUMP/ol_dump_editions_$DATE.txt.gz" -o "$OUT/editions_prefix.gz"
curl -fL "https://archive.org/download/$DUMP/ol_dump_authors_$DATE.txt.gz" -o "$OUT/authors.gz"
shasum -a 256 "$OUT/editions_prefix.gz" "$OUT/authors.gz"
