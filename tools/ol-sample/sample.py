#!/usr/bin/env python3
"""Build a compact metadata sample from the official Open Library data dumps.

Why a *prefix* of the editions dump: the full editions dump is ~12.7 GB gzip (2026-11-30).
We download only its first N bytes (HTTP range request against archive.org, see fetch.sh),
which still holds >1M editions, and sample from that. The dump is ordered by key, not by
subject/date, so a prefix is a reasonable unbiased-ish sample (documented limitation:
keys starting OL1xxxxx are over-represented). The authors dump (~0.8 GB) is streamed in
full to resolve author names.

Usage:
    python3 -I tools/ol-sample/sample.py --editions data/ol/editions_prefix.gz \
        --authors data/ol/authors.gz --count 100000 --seed 42 --out data/ol/sample-100k.jsonl

Output: one JSON object per line with keys
    title, subtitle, authors[], publishers[], pubdate, isbns[], oclc, olid, languages[],
    subjects[], series, pages, description
Open Library data is released under CC0 (https://openlibrary.org/developers/dumps).
"""
from __future__ import annotations

import argparse
import gzip
import json
import random
import sys
import zlib

CJK_LANGS = {"chi", "jpn", "kor", "zho"}


def iter_gz_lines(path: str):
    """Iterate lines of a (possibly truncated) gzip file."""
    d = zlib.decompressobj(16 + zlib.MAX_WBITS)
    buf = b""
    with open(path, "rb") as f:
        while True:
            chunk = f.read(1 << 20)
            if not chunk:
                break
            try:
                buf += d.decompress(chunk)
            except zlib.error:
                break
            *lines, buf = buf.split(b"\n")
            for ln in lines:
                yield ln
    # last partial line is dropped on purpose (truncated prefix)


def text_of(v):
    if isinstance(v, dict):
        return v.get("value", "")
    return v or ""


def compact(rec: dict) -> dict | None:
    title = (rec.get("title") or "").strip()
    if not title:
        return None
    langs = [l.get("key", "").rsplit("/", 1)[-1] for l in rec.get("languages", []) if isinstance(l, dict)]
    series = rec.get("series") or []
    if isinstance(series, list):
        series = series[0] if series else ""
    isbns = (rec.get("isbn_13") or []) + (rec.get("isbn_10") or [])
    return {
        "olid": rec.get("key", "").rsplit("/", 1)[-1],
        "title": title,
        "subtitle": rec.get("subtitle", ""),
        "author_keys": [a.get("key") for a in rec.get("authors", []) if isinstance(a, dict) and a.get("key")],
        "by_statement": rec.get("by_statement", ""),
        "publishers": rec.get("publishers", [])[:2],
        "pubdate": rec.get("publish_date", ""),
        "isbns": isbns[:2],
        "oclc": (rec.get("oclc_numbers") or [""])[0],
        "languages": langs,
        "subjects": [s for s in rec.get("subjects", []) if isinstance(s, str)][:6],
        "series": series if isinstance(series, str) else "",
        "pages": rec.get("number_of_pages") or 0,
        "description": text_of(rec.get("description")) or text_of(rec.get("notes")),
    }


def main() -> int:
    ap = argparse.ArgumentParser()
    ap.add_argument("--editions", required=True)
    ap.add_argument("--authors", required=True)
    ap.add_argument("--count", type=int, default=100_000)
    ap.add_argument("--seed", type=int, default=42)
    ap.add_argument("--out", required=True)
    args = ap.parse_args()
    rng = random.Random(args.seed)

    # Reservoir sample of editions; CJK-language editions are kept in a separate reservoir
    # so the sample keeps them even though they are rare in the dump.
    res, cjk = [], []
    seen = seen_cjk = 0
    for ln in iter_gz_lines(args.editions):
        parts = ln.split(b"\t", 4)
        if len(parts) < 5 or parts[0] != b"/type/edition":
            continue
        try:
            rec = compact(json.loads(parts[4]))
        except (json.JSONDecodeError, UnicodeDecodeError):
            continue
        if rec is None:
            continue
        if CJK_LANGS & set(rec["languages"]):
            seen_cjk += 1
            if len(cjk) < args.count // 10:
                cjk.append(rec)
            else:
                j = rng.randrange(seen_cjk)
                if j < len(cjk):
                    cjk[j] = rec
            continue
        seen += 1
        if len(res) < args.count:
            res.append(rec)
        else:
            j = rng.randrange(seen)
            if j < args.count:
                res[j] = rec
    print(f"editions scanned: {seen + seen_cjk:,} (cjk {seen_cjk:,})", file=sys.stderr)
    sample = cjk + res[: args.count - len(cjk)]
    rng.shuffle(sample)

    need = {k for r in sample for k in r["author_keys"]}
    names: dict[str, str] = {}
    for ln in iter_gz_lines(args.authors):
        parts = ln.split(b"\t", 4)
        if len(parts) < 5:
            continue
        key = parts[1].decode()
        if key in need:
            try:
                names[key] = (json.loads(parts[4]).get("name") or "").strip()
            except json.JSONDecodeError:
                pass
    print(f"authors resolved: {len(names):,}/{len(need):,}", file=sys.stderr)

    with open(args.out, "w", encoding="utf-8") as f:
        for r in sample:
            authors = [names[k] for k in r.pop("author_keys") if names.get(k)]
            r["authors"] = authors
            f.write(json.dumps(r, ensure_ascii=False) + "\n")
    print(f"wrote {len(sample):,} records to {args.out}", file=sys.stderr)
    return 0


if __name__ == "__main__":
    sys.exit(main())
