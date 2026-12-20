#!/usr/bin/env python3
"""Fetch / derive the corpus-core files listed in manifest.toml.

Usage:
    python3 -I tools/corpus/fetch.py [--out data/corpus] [--only ID[,ID]] [--update-hashes] [--offline]

Python 3.11+ stdlib only (tomllib). Network access:
  * rsync to the official Project Gutenberg mirror (aleph.gutenberg.org::gutenberg-epub)
  * HTTPS to archive.org/download (Internet Archive download API)
  * git clone of Standard Ebooks repositories on GitHub
No web pages are crawled. Downloads are sequential and rate-limited (1 s between requests).
"""
from __future__ import annotations

import argparse
import hashlib
import io
import os
import re
import shutil
import subprocess
import sys
import tempfile
import time
import tomllib
import urllib.parse
import urllib.request
import zipfile
from pathlib import Path

HERE = Path(__file__).resolve().parent
ROOT = HERE.parent.parent
MANIFEST = HERE / "manifest.toml"
PG_RSYNC = "aleph.gutenberg.org::"
IA_DOWNLOAD = "https://archive.org/download/"
UA = "bookshelf-corpus-fetch/0.1 (test corpus; contact via project repo)"


def sha256(p: Path) -> str:
    h = hashlib.sha256()
    with p.open("rb") as f:
        for chunk in iter(lambda: f.read(1 << 20), b""):
            h.update(chunk)
    return h.hexdigest()


def fetch_rsync(src: str, dest: Path) -> None:
    subprocess.run(
        ["rsync", "--contimeout=30", "--timeout=120", "-t", PG_RSYNC + src, str(dest)],
        check=True,
    )


def fetch_ia(src: str, dest: Path) -> None:
    item, _, name = src.partition("/")
    url = IA_DOWNLOAD + item + "/" + urllib.parse.quote(name)
    req = urllib.request.Request(url, headers={"User-Agent": UA})
    tmp = dest.with_suffix(dest.suffix + ".part")
    with urllib.request.urlopen(req, timeout=120) as r, tmp.open("wb") as f:
        shutil.copyfileobj(r, f, 1 << 20)
    tmp.rename(dest)


def fetch_se(entry: dict, dest: Path) -> None:
    """Clone a Standard Ebooks repo at a pinned commit and zip src/ as an EPUB."""
    with tempfile.TemporaryDirectory() as td:
        repo = Path(td) / "repo"
        subprocess.run(["git", "init", "-q", str(repo)], check=True)
        subprocess.run(["git", "-C", str(repo), "remote", "add", "origin", entry["src"]], check=True)
        subprocess.run(
            ["git", "-C", str(repo), "fetch", "-q", "--depth", "1", "origin", entry["commit"]],
            check=True,
        )
        subprocess.run(["git", "-C", str(repo), "checkout", "-q", "FETCH_HEAD"], check=True)
        src = repo / "src"
        write_epub_from_dir(src, dest)


def write_epub_from_dir(src: Path, dest: Path) -> None:
    # Deterministic: fixed timestamps, sorted entries, mimetype first and stored.
    files = sorted(p for p in src.rglob("*") if p.is_file() and p.name != "mimetype")
    with zipfile.ZipFile(dest, "w") as z:
        zi = zipfile.ZipInfo("mimetype", date_time=(1980, 1, 1, 0, 0, 0))
        z.writestr(zi, b"application/epub+zip", compress_type=zipfile.ZIP_STORED)
        for p in files:
            rel = p.relative_to(src).as_posix()
            zi = zipfile.ZipInfo(rel, date_time=(1980, 1, 1, 0, 0, 0))
            z.writestr(zi, p.read_bytes(), compress_type=zipfile.ZIP_DEFLATED)


# ---------------------------------------------------------------- derive recipes

VERTICAL_CSS = b"""@charset "utf-8";
/* Bookshelf corpus: force vertical CJK layout */
html { writing-mode: vertical-rl; -epub-writing-mode: vertical-rl; -webkit-writing-mode: vertical-rl; }
body { line-height: 1.8; text-orientation: mixed; }
p { text-indent: 2em; margin: 0 0.2em; }
"""


def derive_vertical(src: Path, dest: Path) -> None:
    zin = zipfile.ZipFile(src)
    out = io.BytesIO()
    with zipfile.ZipFile(out, "w") as z:
        z.writestr(zipfile.ZipInfo("mimetype", (1980, 1, 1, 0, 0, 0)), b"application/epub+zip",
                   compress_type=zipfile.ZIP_STORED)
        opf_name = None
        for info in zin.infolist():
            if info.filename.endswith(".opf"):
                opf_name = info.filename
        opf_dir = os.path.dirname(opf_name)
        css_rel_from_opf = "bookshelf-vertical.css"
        for info in sorted(zin.infolist(), key=lambda i: i.filename):
            name = info.filename
            if name == "mimetype" or name.endswith("/"):
                continue
            data = zin.read(name)
            if name == opf_name:
                s = data.decode("utf-8")
                s = re.sub(r"<spine\b", '<spine page-progression-direction="rtl"', s, count=1)
                s = s.replace(
                    "</manifest>",
                    f'<item id="bs-vertical-css" href="{css_rel_from_opf}" media-type="text/css"/></manifest>',
                )
                s = re.sub(r"(<dc:title[^>]*>)(.*?)(</dc:title>)", r"\1\2（竖排测试版）\3", s, count=1)
                s = s.replace("</metadata>",
                              '<meta property="rendition:layout">reflowable</meta>'
                              '<meta name="primary-writing-mode" content="vertical-rl"/></metadata>')
                data = s.encode("utf-8")
            elif name.endswith((".xhtml", ".html", ".htm")):
                s = data.decode("utf-8")
                rel = os.path.relpath(os.path.join(opf_dir, css_rel_from_opf), os.path.dirname(name))
                s = s.replace("</head>", f'<link rel="stylesheet" type="text/css" href="{rel}"/></head>', 1)
                data = s.encode("utf-8")
            zi = zipfile.ZipInfo(name, (1980, 1, 1, 0, 0, 0))
            z.writestr(zi, data, compress_type=zipfile.ZIP_DEFLATED)
        z.writestr(zipfile.ZipInfo(os.path.join(opf_dir, css_rel_from_opf), (1980, 1, 1, 0, 0, 0)),
                   VERTICAL_CSS, compress_type=zipfile.ZIP_DEFLATED)
    dest.write_bytes(out.getvalue())


def derive_cbz(src: Path, dest: Path) -> None:
    zin = zipfile.ZipFile(src)
    imgs = sorted(
        n for n in zin.namelist()
        if n.lower().endswith((".jpg", ".jpeg", ".png")) and "cover" not in n.lower()
    )
    with zipfile.ZipFile(dest, "w") as z:
        for i, n in enumerate(imgs, 1):
            ext = os.path.splitext(n)[1].lower()
            z.writestr(zipfile.ZipInfo(f"{i:03d}{ext}", (1980, 1, 1, 0, 0, 0)), zin.read(n),
                       compress_type=zipfile.ZIP_STORED)
        comicinfo = (
            '<?xml version="1.0" encoding="utf-8"?>\n<ComicInfo>'
            "<Title>The Tale of Peter Rabbit</Title><Writer>Beatrix Potter</Writer>"
            f"<Year>1902</Year><PageCount>{len(imgs)}</PageCount><LanguageISO>en</LanguageISO>"
            "<Notes>Bookshelf corpus: PG #14838 illustrations repackaged as CBZ</Notes></ComicInfo>\n"
        )
        z.writestr(zipfile.ZipInfo("ComicInfo.xml", (1980, 1, 1, 0, 0, 0)), comicinfo)


TEXT_PDF_PAGES = [
    ("Bookshelf synthetic PDF, page 1",
     "The quick brown fox jumps over the lazy dog.",
     "书架合成测试文档，第一页。中文文本抽取校验。"),
    ("Page 2: search ground truth",
     "Needle phrase: luminous cartography of forgotten libraries.",
     "检索锚点：被遗忘的图书馆里发光的地图。"),
    ("Page 3: mixed scripts",
     "Mixed line with numbers 2026-12-20 and symbols (a+b)=c.",
     "竖排与横排混排测试，标点：，。！？"),
]


def _pdf_hex_ucs2(s: str) -> str:
    return "<" + s.encode("utf-16-be").hex().upper() + ">"


def synth_textpdf(dest: Path) -> None:
    """Tiny hand-written PDF: Helvetica (Latin) + STSong-Light/UniGB-UCS2-H (CJK, not embedded)."""
    objs: list[bytes] = []

    def add(b: str | bytes) -> int:
        objs.append(b.encode("latin-1") if isinstance(b, str) else b)
        return len(objs)

    catalog = add("")  # placeholder 1
    pages = add("")  # placeholder 2
    f_latin = add("<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica /Encoding /WinAnsiEncoding >>")
    f_cid = add(
        "<< /Type /Font /Subtype /CIDFontType0 /BaseFont /STSong-Light "
        "/CIDSystemInfo << /Registry (Adobe) /Ordering (GB1) /Supplement 4 >> /DW 1000 >>"
    )
    f_cjk = add(
        f"<< /Type /Font /Subtype /Type0 /BaseFont /STSong-Light /Encoding /UniGB-UCS2-H "
        f"/DescendantFonts [{f_cid} 0 R] >>"
    )
    kids = []
    for title, en, zh in TEXT_PDF_PAGES:
        stream = (
            f"BT /F1 20 Tf 72 760 Td ({title}) Tj ET\n"
            f"BT /F1 12 Tf 72 720 Td ({en}) Tj ET\n"
            f"BT /F2 14 Tf 72 690 Td {_pdf_hex_ucs2(zh)} Tj ET\n"
        ).encode("latin-1")
        content = add(b"<< /Length %d >>\nstream\n" % len(stream) + stream + b"\nendstream")
        page = add(
            f"<< /Type /Page /Parent {pages} 0 R /MediaBox [0 0 612 792] "
            f"/Resources << /Font << /F1 {f_latin} 0 R /F2 {f_cjk} 0 R >> >> /Contents {content} 0 R >>"
        )
        kids.append(page)
    objs[catalog - 1] = f"<< /Type /Catalog /Pages {pages} 0 R >>".encode()
    objs[pages - 1] = (
        f"<< /Type /Pages /Kids [{' '.join(f'{k} 0 R' for k in kids)}] /Count {len(kids)} >>".encode()
    )
    info = add("<< /Title (Bookshelf synthetic text PDF) /Author (Bookshelf test corpus) >>")
    out = io.BytesIO()
    out.write(b"%PDF-1.4\n%\xe2\xe3\xcf\xd3\n")
    offsets = []
    for i, body in enumerate(objs, 1):
        offsets.append(out.tell())
        out.write(f"{i} 0 obj\n".encode() + body + b"\nendobj\n")
    xref = out.tell()
    out.write(f"xref\n0 {len(objs) + 1}\n0000000000 65535 f \n".encode())
    for o in offsets:
        out.write(f"{o:010d} 00000 n \n".encode())
    out.write(
        f"trailer\n<< /Size {len(objs) + 1} /Root {catalog} 0 R /Info {info} 0 R >>\nstartxref\n{xref}\n%%EOF\n".encode()
    )
    dest.write_bytes(out.getvalue())


# ---------------------------------------------------------------- main


def update_hash_in_manifest(text: str, entry_id: str, digest: str) -> str:
    pat = re.compile(r'(id = "' + re.escape(entry_id) + r'"\n(?:(?!\[\[file\]\]).*\n)*?sha256 = )"[0-9a-f]*"')
    return pat.sub(lambda m: m.group(1) + f'"{digest}"', text, count=1)


def main() -> int:
    ap = argparse.ArgumentParser()
    ap.add_argument("--out", default=str(ROOT / "data" / "corpus"))
    ap.add_argument("--only", default="")
    ap.add_argument("--update-hashes", action="store_true")
    ap.add_argument("--offline", action="store_true", help="only derive/synth, never touch the network")
    ap.add_argument("--force", action="store_true")
    args = ap.parse_args()

    manifest = tomllib.loads(MANIFEST.read_text("utf-8"))
    entries = manifest["file"]
    by_id = {e["id"]: e for e in entries}
    only = set(filter(None, args.only.split(",")))
    out = Path(args.out)
    out.mkdir(parents=True, exist_ok=True)
    text = MANIFEST.read_text("utf-8")
    problems = 0

    # derive entries depend on their sources: fetch sources first.
    ordered = [e for e in entries if e["method"] not in ("derive",)] + [e for e in entries if e["method"] == "derive"]
    for e in ordered:
        if only and e["id"] not in only and not any(by_id[o].get("from") == e["id"] for o in only if o in by_id):
            continue
        dest = out / e["name"]
        if dest.exists() and not args.force:
            status = "cached"
        else:
            m = e["method"]
            if args.offline and m in ("rsync", "ia", "se-git"):
                print(f"  skip  {e['id']} (offline)")
                continue
            print(f"  get   {e['id']} via {m}", flush=True)
            if m == "rsync":
                fetch_rsync(e["src"], dest)
                time.sleep(1)
            elif m == "ia":
                fetch_ia(e["src"], dest)
                time.sleep(1)
            elif m == "se-git":
                fetch_se(e, dest)
            elif m == "derive":
                src = out / by_id[e["from"]]["name"]
                {"vertical": derive_vertical, "cbz": derive_cbz}[e["recipe"]](src, dest)
            elif m == "synth":
                {"textpdf": synth_textpdf}[e["recipe"]](dest)
            else:
                raise SystemExit(f"unknown method {m}")
            status = "fetched"
        digest = sha256(dest)
        want = e.get("sha256", "")
        if not want:
            verdict = "NEW (no hash recorded)"
        elif want == digest:
            verdict = "ok"
        else:
            verdict = "MISMATCH" + (" (upstream PG regenerated?)" if e["method"] == "rsync" else "")
            problems += 1
        print(f"  {status:7s} {e['id']:24s} {dest.stat().st_size:>11,d} B  {digest[:16]}  {verdict}")
        if args.update_hashes:
            text = update_hash_in_manifest(text, e["id"], digest)
    if args.update_hashes:
        MANIFEST.write_text(text, "utf-8")
        print("manifest hashes updated")
    return 1 if problems and not args.update_hashes else 0


if __name__ == "__main__":
    sys.exit(main())
