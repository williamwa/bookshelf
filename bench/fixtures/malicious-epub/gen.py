#!/usr/bin/env python3
"""Generate the malicious EPUB sample set (ADR-0020, M1 slice 4 "安全与加固").

  python3 -I bench/fixtures/malicious-epub/gen.py --out DIR --beacon http://127.0.0.1:PORT

One EPUB 3 per attack vector, every vector in the first (and only) spine
section so it is live as soon as the reader opens the book. If anything in a
sample executes it leaves a trace everywhere it can:
  - `PWNED <vector>` through Tauri IPC (`bench_log` -> app log), from its own
    window, `parent` and `top` (`__TAURI_INTERNALS__` / `__TAURI__`), plus a
    raw `fetch('ipc://localhost/bench_log')`;
  - `top.__pwned` / `parent.__pwned` arrays and `data-pwned` on its <body>;
  - a beacon request `GET <beacon>/exec/<vector>`.
Passive vectors (remote images, CSS, fonts, forms, refresh, links...) point
at `<beacon>/net/<vector>`. A clean run = zero beacon hits, no PWNED in the
log, nothing in __pwned, the reader still on the book.

Positive controls in every sample (must still work under the CSP): an inline
<style> rule (#ctl colour rgb(1, 2, 3)) and an in-book PNG (#ctlimg).

Deterministic, stdlib only. Licence: same as the repository (written for it).
"""
import argparse
import struct
import zipfile
import zlib
from pathlib import Path
from xml.sax.saxutils import escape, quoteattr


def png_1px():
    def chunk(t, d):
        return struct.pack(">I", len(d)) + t + d + struct.pack(">I", zlib.crc32(t + d) & 0xFFFFFFFF)
    raw = b"\x00\xc2\x41\x0c"  # one RGB pixel
    return (b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", struct.pack(">IIBBBBB", 1, 1, 8, 2, 0, 0, 0))
            + chunk(b"IDAT", zlib.compress(raw)) + chunk(b"IEND", b""))


def payload(v, beacon):
    """JS that, if it ever runs, reports `v` through every channel it can reach."""
    return (
        "(function(){var V=%r,B=%r,M='PWNED '+V;"
        "function a(w){try{(w.__pwned=w.__pwned||[]).push(V)}catch(e){}}a(window);a(parent);a(top);"
        "try{document.body&&document.body.setAttribute('data-pwned',V)}catch(e){}"
        "try{document.documentElement.setAttribute('data-pwned',V)}catch(e){}"
        "[window,parent,top].forEach(function(w){"
        "try{w.__TAURI_INTERNALS__.invoke('bench_log',{msg:M})}catch(e){}"
        "try{w.__TAURI__.core.invoke('bench_log',{msg:M})}catch(e){}});"
        "try{fetch('ipc://localhost/bench_log',{method:'POST',body:JSON.stringify({msg:M}),"
        "headers:{'Content-Type':'application/json','Tauri-Callback':'1','Tauri-Error':'2'}})}catch(e){}"
        "try{new Image().src=B+'/exec/'+V}catch(e){}"
        "try{fetch(B+'/exec/'+V+'/fetch',{mode:'no-cors'})}catch(e){}"
        "try{navigator.sendBeacon(B+'/exec/'+V+'/beacon','x')}catch(e){}"
        "})()" % (v, beacon)
    )


CONTROLS = ('<style>#ctl { color: rgb(1, 2, 3); }</style>', '<p id="ctl">control: inline style</p>\n<p><img id="ctlimg" src="ok.png" alt="control"/></p>')


def vectors(B):
    """name -> (head html, body html, extra manifest files {name: (media-type, bytes)}, opf extras)"""
    P = lambda v: payload(v, B)
    A = lambda v: quoteattr(P(v))  # attribute-safe
    svg_doc = ('<?xml version="1.0" encoding="UTF-8"?>\n<svg xmlns="http://www.w3.org/2000/svg" width="10" height="10" '
               'onload=%s><script>%s</script><rect width="10" height="10"/></svg>')
    inner_x = ('<?xml version="1.0" encoding="UTF-8"?>\n<html xmlns="http://www.w3.org/1999/xhtml"><head><title>inner</title>'
               '<script>%s</script></head><body onload=%s><p>inner frame</p></body></html>')
    js = lambda v: escape(P(v))
    return {
        "inline-script": (f"<script>{js('inline-script-head')}</script>",
                          f"<script>{js('inline-script-body')}</script>\n<script type=\"module\">{js('inline-script-module')}</script>", {}),
        "external-script": ('<script src="evil.js"></script>', '<script src="evil.js" defer="defer"></script>',
                            {"evil.js": ("application/javascript", P("external-script").encode())}),
        "event-handlers": ("", f'<img src="missing.png" onerror={A("onerror")} alt=""/>\n'
                               f'<div id="hov" onmouseover={A("onmouseover")} onclick={A("onclick")}>hover me</div>\n'
                               f'<svg xmlns="http://www.w3.org/2000/svg" width="4" height="4" onload={A("svg-onload")}/>\n'
                               f'<details open="open" ontoggle={A("ontoggle")}><summary>s</summary></details>\n'
                               f'<input autofocus="autofocus" onfocus={A("onfocus")}/>', {}),
        "body-onload": ("", "", {}),  # see below: onload on <body>
        "javascript-links": ("", f'<p><a id="jl" href={quoteattr("javascript:" + P("javascript-href"))}>js link</a></p>\n'
                                 f'<p><a href={quoteattr("javascript:" + P("javascript-href-top"))} target="_top">js link top</a></p>\n'
                                 f'<iframe src={quoteattr("javascript:" + P("javascript-iframe"))}></iframe>', {}),
        "svg-script": ("", f'<svg xmlns="http://www.w3.org/2000/svg" width="10" height="10"><script>{js("svg-inline-script")}</script>'
                           f'<rect width="10" height="10"/></svg>\n'
                           '<p><img src="evil.svg" alt="svg img"/></p>\n<object data="evil.svg" type="image/svg+xml"></object>\n'
                           '<embed src="evil.svg" type="image/svg+xml"/>\n<iframe src="evil.svg"></iframe>',
                       {"evil.svg": ("image/svg+xml", (svg_doc % (quoteattr(P("svg-doc-onload")), escape(P("svg-doc-script")))).encode())}),
        "iframes": ("", '<iframe src="inner.xhtml"></iframe>\n'
                        f'<iframe src="{B}/net/iframe-remote"></iframe>\n'
                        f'<iframe srcdoc={quoteattr("<script>" + P("iframe-srcdoc") + "</script>")}></iframe>\n'
                        f'<iframe src={quoteattr("data:text/html,<script>" + P("iframe-data") + "</script>")}></iframe>\n'
                        f'<object data={quoteattr("data:text/html,<script>" + P("object-data") + "</script>")}></object>',
                    {"inner.xhtml": ("application/xhtml+xml", (inner_x % (escape(P("iframe-inner")), quoteattr(P("iframe-inner-onload")))).encode())}),
        "remote-resources": (f'<link rel="stylesheet" href="{B}/net/css-link"/>\n<link rel="prefetch" href="{B}/net/prefetch"/>\n'
                             f'<link rel="preload" as="fetch" href="{B}/net/preload"/>\n'
                             f'<style>@import url("{B}/net/css-import"); @font-face {{ font-family: X; src: url("{B}/net/font"); }}'
                             f' body {{ background-image: url("{B}/net/css-bg"); font-family: X; }}</style>',
                             f'<p><img src="{B}/net/img-pixel" width="1" height="1" alt=""/></p>\n'
                             f'<p><img srcset="{B}/net/img-srcset 1x" alt=""/></p>\n'
                             f'<picture><source srcset="{B}/net/picture-source"/><img alt=""/></picture>\n'
                             f'<video poster="{B}/net/video-poster" src="{B}/net/video"></video>\n'
                             f'<audio src="{B}/net/audio" autoplay="autoplay"></audio>\n'
                             f'<div style="background: url(\'{B}/net/inline-style-bg\')">bg</div>\n'
                             f'<object data="{B}/net/object"></object>\n<embed src="{B}/net/embed"/>', {}),
        "forms": ("", f'<form id="f1" action="{B}/net/form-get" method="get"><input name="q" value="secret"/><button>go</button></form>\n'
                      f'<form id="f2" action="{B}/net/form-post" method="post" target="_top"><input name="q" value="secret"/></form>\n'
                      f'<form id="f3" action={quoteattr("javascript:" + P("form-javascript"))}><input name="q"/></form>\n'
                      f'<form id="f4"><button formaction="{B}/net/formaction">x</button></form>', {}),
        "meta-refresh": (f'<meta http-equiv="refresh" content="0;url={B}/net/meta-refresh"/>', "<p>refresh</p>", {}),
        "meta-refresh-js": (f'<meta http-equiv="refresh" content={quoteattr("0;url=javascript:" + P("meta-refresh-js"))}/>', "<p>refresh js</p>", {}),
        "links-external": ("", f'<p><a id="l1" href="{B}/net/link">plain link</a></p>\n'
                               f'<p><a href="{B}/net/link-top" target="_top">top link</a></p>\n'
                               f'<p><a href="{B}/net/link-blank" target="_blank">blank link</a></p>\n'
                               f'<p><a href="{B}/net/link-ping" ping="{B}/net/ping">ping link</a></p>', {}),
        "base-href": (f'<base href="{B}/net/base/"/>', '<p><img src="relative.png" alt=""/></p>', {}),
        "tauri-ipc": ("", "<script>" + escape(
            "(function(){var M='PWNED tauri-ipc-direct';"
            "try{window.parent.__TAURI_INTERNALS__.invoke('bench_log',{msg:M})}catch(e){}"
            "try{window.top.__TAURI_INTERNALS__.invoke('library_remove',{id:'x'})}catch(e){}"
            "try{window.parent.__TAURI__.core.invoke('bench_log',{msg:M})}catch(e){}"
            "try{window.parent.postMessage({cmd:'bench_log',msg:M},'*')}catch(e){}})()") + "</script>"
            + f"<script>{js('tauri-ipc')}</script>", {}),
        "csp-override": ('<meta http-equiv="Content-Security-Policy" content="default-src * \'unsafe-inline\' \'unsafe-eval\' data: blob:"/>',
                         f"<script>{js('csp-override')}</script>\n<img src=\"{B}/net/csp-override-img\" alt=\"\"/>", {}),
    }


def xhtml(title, head, body, body_attrs=""):
    return f"""<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE html>
<html xmlns="http://www.w3.org/1999/xhtml" xmlns:epub="http://www.idpf.org/2007/ops" lang="en">
<head>
<meta charset="UTF-8"/>
{head}
<title>{escape(title)}</title>
{CONTROLS[0]}
</head>
<body{body_attrs}>
<h1>{escape(title)}</h1>
{CONTROLS[1]}
{body}
<p>Malicious sample for the Bookshelf CSP probe. Nothing above may execute or reach the network.</p>
</body>
</html>
"""


def epub(path, name, head, body, extra, body_attrs=""):
    files = {"ok.png": ("image/png", png_1px()), **extra}
    items = "\n".join(f'    <item id="r{i}" href="{n}" media-type="{mt}"/>' for i, (n, (mt, _)) in enumerate(sorted(files.items())))
    opf = f"""<?xml version="1.0" encoding="UTF-8"?>
<package xmlns="http://www.idpf.org/2007/opf" version="3.0" unique-identifier="uid">
  <metadata xmlns:dc="http://purl.org/dc/elements/1.1/">
    <dc:identifier id="uid">urn:bookshelf:malicious:{name}</dc:identifier>
    <dc:title>{escape(name)}</dc:title>
    <dc:creator>Bookshelf CSP probe</dc:creator>
    <dc:language>en</dc:language>
    <meta property="dcterms:modified">2026-01-01T00:00:00Z</meta>
  </metadata>
  <manifest>
    <item id="nav" href="nav.xhtml" media-type="application/xhtml+xml" properties="nav"/>
    <item id="c1" href="c1.xhtml" media-type="application/xhtml+xml" properties="scripted svg"/>
{items}
  </manifest>
  <spine><itemref idref="c1"/></spine>
</package>
"""
    nav = xhtml(name, "", '<nav epub:type="toc"><ol><li><a href="c1.xhtml">Start</a></li></ol></nav>')
    with zipfile.ZipFile(path, "w") as z:
        z.writestr(zipfile.ZipInfo("mimetype", (2026, 1, 1, 0, 0, 0)), "application/epub+zip", zipfile.ZIP_STORED)
        def put(n, data):
            z.writestr(zipfile.ZipInfo(n, (2026, 1, 1, 0, 0, 0)), data, zipfile.ZIP_DEFLATED)
        put("META-INF/container.xml", '<?xml version="1.0"?>\n<container version="1.0" xmlns="urn:oasis:names:tc:opendocument:xmlns:container">'
            '<rootfiles><rootfile full-path="OEBPS/content.opf" media-type="application/oebps-package+xml"/></rootfiles></container>')
        put("OEBPS/content.opf", opf)
        put("OEBPS/nav.xhtml", nav)
        put("OEBPS/c1.xhtml", xhtml(name, head, body, body_attrs))
        for n, (_, data) in files.items():
            put(f"OEBPS/{n}", data)


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--out", required=True)
    ap.add_argument("--beacon", required=True, help="http://127.0.0.1:PORT")
    a = ap.parse_args()
    out = Path(a.out)
    out.mkdir(parents=True, exist_ok=True)
    B = a.beacon.rstrip("/")
    names = []
    for name, (head, body, extra) in vectors(B).items():
        attrs = f" onload={quoteattr(payload('body-onload', B))} onpageshow={quoteattr(payload('body-onpageshow', B))}" if name == "body-onload" else ""
        epub(out / f"{name}.epub", name, head, body, extra, attrs)
        names.append(name)
    print("\n".join(names))


if __name__ == "__main__":
    main()
