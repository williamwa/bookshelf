"""Tiny generated reader fixtures (the corpus has no FB2, and no CBZ small enough for a quick check).

Everything here is generated text/pixels written for this repo (CC0) -- no third-party content.
Used by bench/run.py step `app-reader-adapter`; output goes to bench/tmp only, never into data/.
"""
import struct
import zipfile
import zlib
from pathlib import Path

WORDS = ("the keeper climbed the stairs of the lighthouse every evening and counted each step "
         "while the sea below changed colour with the wind and the boats returned to the harbour "
         "one by one before the lamp was lit").split()


def _prose(seed, n_sentences):
    out = []
    for i in range(n_sentences):
        k = (seed * 31 + i * 7) % len(WORDS)
        words = [WORDS[(k + j * 3) % len(WORDS)] for j in range(12 + (i % 6))]
        out.append(" ".join(words).capitalize() + ".")
    return out


def fb2(path: Path):
    """Three chapters (~6 KB each), one footnote (FB2 `type="note"`), a notes body."""
    secs = []
    for c, title in enumerate(("Chapter One: The Stairs", "Chapter Two: The Lamp", "Chapter Three: The Harbour"), 1):
        paras = []
        sents = _prose(c, 90)
        for p in range(0, len(sents), 6):
            paras.append("<p>" + " ".join(sents[p:p + 6]) + "</p>")
        if c == 2:
            paras.insert(3, '<p>There were exactly one hundred and seven steps<a l:href="#n1" type="note">[1]</a> '
                            'and the keeper never once lost count of them.</p>')
        secs.append(f"<section><title><p>{title}</p></title>{''.join(paras)}</section>")
    doc = f"""<?xml version="1.0" encoding="utf-8"?>
<FictionBook xmlns="http://www.gribuser.ru/xml/fictionbook/2.0" xmlns:l="http://www.w3.org/1999/xlink">
<description><title-info><genre>prose</genre><author><first-name>Bench</first-name><last-name>Fixture</last-name></author>
<book-title>The Lighthouse Keeper (fixture)</book-title><lang>en</lang></title-info>
<document-info><author><nickname>bookshelf</nickname></author><date>2026</date><id>bookshelf-reader-fixture-1</id><version>1.0</version></document-info>
</description>
<body><title><p>The Lighthouse Keeper</p></title>{''.join(secs)}</body>
<body name="notes"><title><p>Notes</p></title>
<section id="n1"><title><p>1</p></title><p>The fixture footnote: the stairs were rebuilt in 1907 after the storm.</p></section>
</body>
</FictionBook>
"""
    path.write_text(doc, encoding="utf-8")


def _png(w, h, rgb, stripe):
    rows = b""
    for y in range(h):
        row = bytearray()
        for x in range(w):
            on = ((x // 20) + (y // 20)) % stripe == 0
            row += bytes(rgb if not on else (255 - rgb[0], 255 - rgb[1], 255 - rgb[2]))
        rows += b"\x00" + bytes(row)

    def chunk(t, d):
        return struct.pack(">I", len(d)) + t + d + struct.pack(">I", zlib.crc32(t + d) & 0xFFFFFFFF)
    return (b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", struct.pack(">IIBBBBB", w, h, 8, 2, 0, 0, 0))
            + chunk(b"IDAT", zlib.compress(rows, 9)) + chunk(b"IEND", b""))


def cbz(path: Path):
    """Three 300x420 pages."""
    with zipfile.ZipFile(path, "w", zipfile.ZIP_STORED) as z:
        for i, rgb in enumerate(((200, 60, 40), (40, 120, 200), (60, 160, 80)), 1):
            z.writestr(f"page{i:02d}.png", _png(300, 420, rgb, 3 + i))
        z.writestr("ComicInfo.xml", '<?xml version="1.0"?><ComicInfo><Title>Bench fixture comic</Title><PageCount>3</PageCount></ComicInfo>')


def build(out: Path):
    out.mkdir(parents=True, exist_ok=True)
    fb2(out / "fixture-lighthouse.fb2")
    cbz(out / "fixture-tiny.cbz")
    return ["fixture-lighthouse.fb2", "fixture-tiny.cbz"]


if __name__ == "__main__":
    import sys
    print(build(Path(sys.argv[1])))
