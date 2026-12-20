#!/bin/sh
# Capture the metadata.db schema of the locally installed Calibre, by *observing* a library
# that Calibre itself created (no Calibre source code is copied). Output: calibre-<version>.sql
#
#   sh tools/synth-library/schema/capture.sh [/Applications/calibre.app/Contents/MacOS]
#
# Creates a temp library, lets Calibre add 20 custom columns of every datatype, then dumps
# DDL in creation order plus the rows Calibre seeds (custom_columns, preferences).
set -eu
CAL=${1:-/Applications/calibre.app/Contents/MacOS}
HERE=$(cd "$(dirname "$0")" && pwd)
VER=$("$CAL/calibredb" --version | sed -E 's/.*calibre ([0-9.]+).*/\1/')
TMP=$(mktemp -d)
"$CAL/calibre-debug" "$HERE/capture_custom_columns.py" "$TMP" >/dev/null
"$CAL/calibre-debug" -c "from calibre.library import db; db('$TMP')" >/dev/null   # 2nd open materialises columns
OUT="$HERE/calibre-$VER.sql"
{
  echo "-- Calibre $VER metadata.db schema, captured $(date -u +%Y-%m-%d) by capture.sh (observed, not copied)."
  echo "-- PRAGMA user_version = $(sqlite3 "$TMP/metadata.db" 'pragma user_version');"
  echo "-- Functions referenced by triggers/views (title_sort, uuid4, books_list_filter) are registered by the generator."
  sqlite3 "$TMP/metadata.db" "select sql || ';' from sqlite_master where sql is not null and name not like 'sqlite_%' and name not glob 'annotations_fts*_data' and name not glob 'annotations_fts*_idx' and name not glob 'annotations_fts*_docsize' and name not glob 'annotations_fts*_config' order by rowid"
  sqlite3 "$TMP/metadata.db" ".mode insert custom_columns" "select * from custom_columns order by id"
  sqlite3 "$TMP/metadata.db" ".mode insert preferences" "select * from preferences order by id"
  echo "PRAGMA user_version = $(sqlite3 "$TMP/metadata.db" 'pragma user_version');"
} > "$OUT"
rm -rf "$TMP"
echo "wrote $OUT"
