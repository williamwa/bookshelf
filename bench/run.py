#!/usr/bin/env python3
"""Bookshelf M0 benchmark harness.

Runs the spike benches, collects their JSON, checks DESIGN.md §5.2 targets and
writes bench/results/<stamp>-<profile>-<os>.{json,md}.

  python3 -I bench/run.py --profile smoke        # CI: tiny generated library, no corpus needed
  python3 -I bench/run.py --profile full         # reference machine: data/synth/lib-2k, corpus, app
  python3 -I bench/run.py --profile full --only calibre,app-startup

Prerequisites (built by CI / by hand):
  cargo build --release -p synth-library -p bs-calibre -p bs-search -p bs-pdf
  (cd app && pnpm install && pnpm tauri build --no-bundle)      # for app-* steps
  tools/pdfium/fetch.sh                                         # for pdf step
  python3 -I tools/corpus/fetch.py                              # for corpus-based steps

Steps whose prerequisites are missing are recorded as skipped, never failed.
Work dirs in bench/tmp are deleted after the run (--keep-tmp keeps them); logs,
app reports and the small generated bench/tmp/ci-lib stay.
Only stdlib; runs on macOS, Linux and Windows.
"""
import argparse
import datetime as dt
import json
import os
import platform
import shutil
import statistics
import subprocess
import sys
import time
from pathlib import Path

# Windows consoles/pipes default to cp1252; -I ignores PYTHONUTF8, so force it here.
for _s in (sys.stdout, sys.stderr):
    if hasattr(_s, "reconfigure"):
        _s.reconfigure(encoding="utf-8", errors="replace")

ROOT = Path(__file__).resolve().parent.parent
TMP = ROOT / "bench" / "tmp"
EXE = ".exe" if os.name == "nt" else ""
BIN = ROOT / "target" / "release"

# DESIGN.md §5.2 (ms unless noted). "key" paths point into the summary dict.
TARGETS = [
    ("cold_start_first_screen", "冷启动至首屏封面 ≤1.0s", 1000, "le"),
    ("warm_start_first_screen", "热启动 ≤0.4s", 400, "le"),
    ("instant_search", "即时搜索 ≤30ms（含 IPC+渲染）", 30, "le"),
    ("sort", "排序/筛选 ≤50ms", 50, "le"),
    ("body_search_top50", "正文全文检索 5000 本 top50 含摘要 ≤200ms", 200, "le"),
    ("cover_wall_fps", "封面墙 60fps（掉帧 <1%）", 58.0, "ge"),
    ("cover_placeholder_p95", "占位→封面 ≤100ms (p95)", 100, "le"),
    ("epub_open", "EPUB 打开 ≤500ms", 500, "le"),
    ("pdf_first_page", "PDF 首页 ≤300ms（PDFium 代测；阅读视图为 pdf.js）", 300, "le"),
    ("highlights_restore", "高亮重开后精确恢复", True, "eq"),
    ("reading_data_persists", "阅读数据跨进程保存、书库间隔离", True, "eq"),
    ("pdf_first_page_pdfjs", "PDF 首页 ≤300ms（阅读视图 pdf.js，新进程首开）", 300, "le"),
    ("reader_adapter_ok", "阅读器适配层回归集通过（EPUB/MOBI/AZW3/FB2/CBZ/PDF）", True, "eq"),
    ("content_security", "书内容不能执行脚本、不能联网（ADR-0020）", True, "eq"),
    ("background_task_slowdown", "后台窗口 60s 后任务减速 <20%（Rust 线程）", 20, "le"),
    ("pdfium_off_startup", "启动路径上无 PDFium 加载（M0 §4.6）", True, "eq"),
]


def log(*a):
    print("[bench]", *a, file=sys.stderr, flush=True)


def run_json(cmd, timeout=1800, env=None):
    log(" ".join(str(c) for c in cmd))
    t = time.time()
    p = subprocess.run([str(c) for c in cmd], cwd=ROOT, capture_output=True, text=True, encoding="utf-8", errors="replace",
                       timeout=timeout, env={**os.environ, **(env or {})})
    if p.returncode != 0:
        raise RuntimeError(f"exit {p.returncode}: {p.stderr[-2000:]}")
    out = p.stdout.strip()
    # some benches print one JSON doc, cold.sh prints JSON lines
    try:
        d = json.loads(out)
    except json.JSONDecodeError:
        d = [json.loads(l) for l in out.splitlines() if l.strip()]
    return d, (time.time() - t) * 1000


def hardware():
    h = {"os": platform.system(), "os_release": platform.release(), "machine": platform.machine(),
         "python": platform.python_version(), "cpu_count": os.cpu_count()}
    def sh(*c):
        try:
            return subprocess.run(c, capture_output=True, text=True, encoding="utf-8", errors="replace", timeout=20).stdout.strip()
        except Exception:
            return None
    if sys.platform == "darwin":
        h["cpu"] = sh("sysctl", "-n", "machdep.cpu.brand_string")
        mem = sh("sysctl", "-n", "hw.memsize")
        h["mem_gb"] = round(int(mem) / 2**30) if mem else None
        h["os_version"] = sh("sw_vers", "-productVersion")
        h["model"] = sh("sysctl", "-n", "hw.model")
    elif sys.platform.startswith("linux"):
        try:
            for l in open("/proc/cpuinfo", encoding="utf-8"):
                if l.startswith("model name"):
                    h["cpu"] = l.split(":", 1)[1].strip(); break
            for l in open("/proc/meminfo", encoding="utf-8"):
                if l.startswith("MemTotal"):
                    h["mem_gb"] = round(int(l.split()[1]) / 2**20); break
        except OSError:
            pass
    elif sys.platform == "win32":
        ps = lambda q: sh("powershell", "-NoProfile", "-Command", q)
        h["cpu"] = ps("(Get-CimInstance Win32_Processor | Select-Object -First 1).Name") or platform.processor()
        mem = ps("(Get-CimInstance Win32_ComputerSystem).TotalPhysicalMemory")
        h["mem_gb"] = round(int(mem) / 2**30) if mem and mem.isdigit() else None
        h["os_version"] = platform.version()
    else:
        h["cpu"] = platform.processor()
    h["rustc"] = sh("rustc", "--version")
    h["git"] = sh("git", "-C", str(ROOT), "rev-parse", "--short", "HEAD")
    h["ci"] = bool(os.environ.get("CI"))
    return h


def stat(v):
    v = sorted(v)
    if not v:
        return None
    q = lambda p: v[min(len(v) - 1, round((len(v) - 1) * p))]
    return {"n": len(v), "min": v[0], "p50": q(0.5), "p95": q(0.95), "max": v[-1], "mean": statistics.fmean(v)}


# ----------------------------------------------------------------- steps

def ensure_lib(args):
    lib = Path(args.lib)
    if (lib / "metadata.db").exists():
        return lib
    if args.profile != "smoke":
        raise RuntimeError(f"{lib} missing; generate with tools/synth-library (see docs/testing.md §4)")
    synth = BIN / f"synth-library{EXE}"
    cmd = [synth, "--out", lib, "--count", args.count, "--force"]
    ol = ROOT / "data" / "ol" / "sample-100k.jsonl"
    if ol.exists():
        cmd += ["--ol-sample", ol]
    log("generating", lib)
    subprocess.run([str(c) for c in cmd], cwd=ROOT, check=True)
    return lib


def step_calibre(args, R):
    lib = ensure_lib(args)
    runs = []
    for _ in range(args.runs):
        d, wall = run_json([BIN / f"calibre-bench{EXE}", "--lib", lib, "--search-iters", 10, "--sorts"])
        d["wall_incl_exec_ms"] = wall
        runs.append(d)
    R["calibre"] = {"lib": str(lib), "runs": runs}
    if args.big_lib and Path(args.big_lib, "metadata.db").exists():
        d, wall = run_json([BIN / f"calibre-bench{EXE}", "--lib", args.big_lib, "--search-iters", 5, "--sorts"])
        d["wall_incl_exec_ms"] = wall
        R["calibre_big"] = d


def step_cold(args, R):
    if sys.platform != "darwin":
        R["cold"] = {"skipped": "disk-image cold method is macOS-only (no sudo drop_caches in harness)"}
        return
    out = {}
    for lib in filter(None, [args.lib, args.big_lib]):
        if Path(lib, "metadata.db").exists():
            d, _ = run_json(["sh", "bench/cold.sh", lib, args.runs], timeout=3600)
            out[Path(lib).name] = d
    R["cold"] = out


def step_search(args, R):
    lib = ensure_lib(args)
    corpus = ROOT / "data" / "corpus"
    body = args.body_books if corpus.is_dir() else 0
    d, _ = run_json([BIN / f"search-bench{EXE}", "--lib", lib, "--corpus", corpus, "--work", TMP / "search",
                     "--body-books", body, "--fts-body-books", min(body, 1000), "--iters", 20, *(["--keep"] if args.keep_tmp else [])], timeout=7200)
    R["search"] = d


def step_pdf(args, R):
    corpus = ROOT / "data" / "corpus"
    pdfs = sorted(corpus.glob("*.pdf")) if corpus.is_dir() else []
    plat = {"darwin": "mac-arm64" if platform.machine() == "arm64" else "mac-x64",
            "win32": "win-x64"}.get(sys.platform, "linux-x64")
    if not pdfs or not (Path(os.environ.get("PDFIUM_DIR", ROOT / "data" / "pdfium" / plat))).exists():
        R["pdf"] = {"skipped": "no corpus PDFs or PDFium not fetched (tools/pdfium/fetch.sh)"}
        return
    d, _ = run_json([BIN / f"pdf-bench{EXE}", "--out-dir", TMP / "pdf", *pdfs])
    R["pdf"] = d


def app_bin():
    p = BIN / f"bookshelf-app{EXE}"
    return p if p.exists() else None


def run_app(mode, env, timeout=180):
    out = TMP / f"app-{mode}.json"
    out.unlink(missing_ok=True)
    e = {**os.environ, "BS_BENCH": mode, "BS_BENCH_OUT": str(out),
         "BS_T0_MS": str(int(time.time() * 1000)), **{k: str(v) for k, v in env.items()}}
    try:
        subprocess.run([str(app_bin())], cwd=ROOT, env=e, timeout=timeout,
                       stdout=subprocess.DEVNULL, stderr=open(TMP / f"app-{mode}.log", "a", encoding="utf-8"))
    except subprocess.TimeoutExpired:
        return {"error": f"timeout after {timeout}s (see bench/tmp/app-{mode}.log)"}
    if not out.exists():
        return {"error": f"no report (see bench/tmp/app-{mode}.log)"}
    return json.loads(out.read_text(encoding="utf-8"))


def step_app(args, R, which):
    if not app_bin():
        R[f"app_{which}"] = {"skipped": "app not built (cd app && pnpm tauri build --no-bundle)"}
        return
    lib = ensure_lib(args)
    thumbs = TMP / "thumbs-bench"
    # BS_DATA_DIR keeps attach sidecars (snapshots) out of the real app-data dir
    env = {"BS_LIB": lib, "BS_CORPUS": ROOT / "data" / "corpus", "BS_THUMBS": thumbs, "BS_DATA_DIR": TMP / "data"}
    if which == "startup":
        shutil.rmtree(thumbs, ignore_errors=True)
        run_app("startup", env)  # first exec after build pays OS binary checks; also fills thumbs
        R["app_startup"] = [run_app("startup", env) for _ in range(args.runs)]
        # Index held back 600ms (≈ a slow machine / 200k books): the first
        # screen must come from the attach fast path, not wait for the index.
        R["app_startup_slow_index"] = [run_app("startup", {**env, "BS_BENCH_SLOW_INDEX_MS": "600"}) for _ in range(args.runs)]
    elif which == "search":
        # gap 0 keeps the run short: hidden pages (locked screen / CI) throttle over time
        R["app_search"] = run_app("search", {**env, "BS_BENCH_PARAMS": json.dumps({"gap_ms": 120})})
    elif which == "scroll":
        # one speed per fresh process: hidden pages get throttled the longer they run
        runs = [run_app("scroll", {**env, "BS_BENCH_PARAMS": json.dumps({"speeds": [sp]})}, timeout=300) for sp in (1500, 6000)]
        ok = [r for r in runs if "scroll" in r]
        R["app_scroll"] = {"scroll": {**ok[0]["scroll"], "runs": [x for r in ok for x in r["scroll"]["runs"]]}} if ok else runs[0]
    elif which == "hl":
        corpus = ROOT / "data" / "corpus"
        if not corpus.is_dir():
            R["app_hl"] = {"skipped": "no corpus"}
            return
        books = sorted(p.name for p in corpus.iterdir() if p.suffix in (".epub", ".mobi", ".azw3"))
        ann = TMP / "ann-bench.json"
        ann.unlink(missing_ok=True)
        e = {**env, "BS_ANN": ann, "BS_BOOKS": ",".join(books)}
        w = run_app("hl-write", e, timeout=600)
        v = run_app("hl-verify", e, timeout=600)
        # per-book open time in a fresh process each (long runs get throttled when hidden)
        opens = {}
        for b in books:
            r = run_app("hl-write", {**env, "BS_ANN": TMP / "ann-open.json", "BS_BOOKS": b})
            if r.get("results"):
                opens[b] = r["results"][0].get("open_ms")
        R["app_hl"] = {"write": w, "verify": v, "open_ms_fresh_process": opens}


def calibre_insert(db, title, wal):
    """Write a book the way Calibre does (its SQL functions stubbed)."""
    import sqlite3
    import uuid
    c = sqlite3.connect(db)
    c.create_function("title_sort", 1, lambda s: s)
    c.create_function("uuid4", 0, lambda: str(uuid.uuid4()))
    c.create_function("books_list_filter", 1, lambda x: 1)
    if wal:
        c.execute("PRAGMA journal_mode=WAL")
    c.execute("INSERT INTO books(title, timestamp, path, has_cover) VALUES (?, '2099-01-01 00:00:00+00:00', 'x/y', 0)", (title,))
    c.commit()
    c.close()


def step_reload(args, R):
    """Calibre writes while the app is open → app reloads → wall shows the book.
    Runs on a throwaway copy of the small CI library (never the user's)."""
    if not app_bin():
        R["app_reload"] = {"skipped": "app not built"}
        return
    src = Path(ensure_lib(argparse.Namespace(**{**vars(args), "profile": "smoke", "lib": str(TMP / "ci-lib")})))
    out = {}
    for wal in (False, True):
        work = TMP / "reload"
        shutil.rmtree(work, ignore_errors=True)
        shutil.copytree(src, work / "lib")
        title = f"Reload probe {'WAL' if wal else 'rollback'}"
        res = TMP / "app-reload.json"
        res.unlink(missing_ok=True)
        log = TMP / "app-reload.log"
        e = {**os.environ, "BS_BENCH": "reload", "BS_BENCH_OUT": str(res), "BS_T0_MS": str(int(time.time() * 1000)),
             "BS_LIB": str(work / "lib"), "BS_DATA_DIR": str(work / "data"), "BS_CORPUS": str(ROOT / "data" / "corpus"),
             "BS_BENCH_PARAMS": json.dumps({"expect": title})}
        with open(log, "w", encoding="utf-8") as lf:
            p = subprocess.Popen([str(app_bin())], cwd=ROOT, env=e, stdout=subprocess.DEVNULL, stderr=lf)
        t = time.time()
        while "ready-for-write" not in log.read_text(encoding="utf-8", errors="replace"):
            if time.time() - t > 60 or p.poll() is not None:
                break
            time.sleep(0.05)
        t_write = time.time()
        calibre_insert(work / "lib" / "metadata.db", title, wal)
        try:
            p.wait(timeout=60)
        except subprocess.TimeoutExpired:
            p.kill()
        r = json.loads(res.read_text(encoding="utf-8")).get("reload") if res.exists() else {"ok": False, "error": "no report"}
        r["write_to_report_s"] = round(time.time() - t_write, 2)
        r["log"] = [l for l in log.read_text(encoding="utf-8", errors="replace").splitlines() if l.startswith("[lib]")]
        out["wal" if wal else "rollback"] = r
    R["app_reload"] = out


def step_userdata(args, R):
    """Reading data end to end in the real app: write (process 1) → verify
    (process 2), plus isolation between two libraries with the same ids."""
    if not app_bin():
        R["app_userdata"] = {"skipped": "app not built"}
        return
    lib = Path(ensure_lib(argparse.Namespace(**{**vars(args), "profile": "smoke", "lib": str(TMP / "ci-lib")})))
    data = TMP / "ud-data"
    shutil.rmtree(data, ignore_errors=True)
    # second library: a plain folder of books (corpus), opened read-only
    lib2 = ROOT / "data" / "corpus"
    env = {"BS_LIB": lib, "BS_DATA_DIR": data, "BS_CORPUS": lib2}
    par = lambda ph: json.dumps({"phase": ph, **({"lib2": str(lib2)} if lib2.is_dir() else {})})
    w = run_app("userdata", {**env, "BS_BENCH_PARAMS": par("write")})
    v = run_app("userdata", {**env, "BS_BENCH_PARAMS": par("verify")})
    R["app_userdata"] = {"write": w, "verify": v, "ok": bool(w.get("ok") and v.get("ok"))}


def step_reader_ui(args, R):
    """The real reader screen (foliate-js) on a corpus EPUB: highlight, note,
    bookmark and position survive a restart; opening at a highlight lands on it."""
    if not app_bin():
        R["app_reader_ui"] = {"skipped": "app not built"}
        return
    corpus = ROOT / "data" / "corpus"
    if not corpus.is_dir():
        R["app_reader_ui"] = {"skipped": "no corpus"}
        return
    data = TMP / "ui-reader-data"
    shutil.rmtree(data, ignore_errors=True)
    env = {"BS_LIB": corpus, "BS_DATA_DIR": data, "BS_CORPUS": corpus}
    w = run_app("ui-reader", {**env, "BS_BENCH_PARAMS": json.dumps({"phase": "write"})})
    v = run_app("ui-reader", {**env, "BS_BENCH_PARAMS": json.dumps({"phase": "verify"})})
    R["app_reader_ui"] = {"write": w, "verify": v, "ok": bool(w.get("ok") and v.get("ok"))}


def step_reader_adapter(args, R):
    """ADR-0007 regression set: the reader adapter (foliateEngine.js) on every reader format --
    open/TOC/CFI round trip/highlight add+restore/search/footnote (text formats), page navigation (PDF/CBZ),
    plus fresh-process open timings for PDFs (N-8, PDF 首页 via pdf.js)."""
    if not app_bin():
        R["app_reader_adapter"] = {"skipped": "app not built"}
        return
    corpus = ROOT / "data" / "corpus"
    if not corpus.is_dir():
        R["app_reader_adapter"] = {"skipped": "no corpus"}
        return
    import importlib.util  # bench/reader_fixtures.py (generated CC0 fixtures); run.py runs with -I, so load by path
    spec = importlib.util.spec_from_file_location("reader_fixtures", Path(__file__).with_name("reader_fixtures.py"))
    reader_fixtures = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(reader_fixtures)
    lib = TMP / "reader-adapter-corpus"
    shutil.rmtree(lib, ignore_errors=True)
    lib.mkdir(parents=True)
    # symlinks into the read-only corpus (+ one KF8 file under .azw3 to cover the extension)
    picks = {"se-frankenstein.epub": None, "pg2701-images.epub": None, "derived-xiyouji-vertical.epub": None,
             "pg24264-images-3.epub": None, "pg25297-images-kf8.mobi": "pg25297-images-kf8.azw3", "pg11.mobi": None,
             "derived-peter-rabbit.cbz": None, "synth-bilingual-text.pdf": None, "alicesadventures88carr.pdf": None,
             "nlc-jingdian-shiwen-v9-text.pdf": None, "little-nemo-1905-1914.pdf": None}
    books = []
    for src, alias in picks.items():
        if (corpus / src).exists():
            (lib / (alias or src)).symlink_to((corpus / src).resolve())
            books.append(alias or src)
    books += reader_fixtures.build(lib)
    pdfs = [b for b in books if b.endswith(".pdf")]
    ann = TMP / "ann-reader-adapter.json"
    ann.unlink(missing_ok=True)
    env = {"BS_CORPUS": lib, "BS_ANN": ann, "BS_DATA_DIR": TMP / "reader-adapter-data"}
    par = {"books": books, "footnotes": ["se-frankenstein.epub", "fixture-lighthouse.fb2"]}
    w = run_app("reader-adapter", {**env, "BS_BENCH_PARAMS": json.dumps({**par, "phase": "write"})}, timeout=420)
    v = run_app("reader-adapter", {**env, "BS_BENCH_PARAMS": json.dumps({**par, "phase": "verify"})}, timeout=300)
    # PDF first page: one fresh process per file and run (cold: pdf.js loaded + first page painted), 3 opens each
    pdf_open = {}
    for b in pdfs:
        pdf_open[b] = [run_app("reader-adapter", {**env, "BS_BENCH_PARAMS": json.dumps({"books": [b], "phase": "open", "repeat": 3})})
                       for _ in range(args.runs)]
    R["app_reader_adapter"] = {"write": w, "verify": v, "pdf_open": pdf_open,
                               "ok": bool(w.get("ok") and v.get("ok"))}


def step_library(args, R):
    """M2 slice 1 — the Bookshelf library in the real app: refuse import into a
    folder library, create one, preview + import the corpus (job + progress
    events), wall/detail/cover, edit + undo/redo, trash/restore, re-import =
    duplicates; then ~1000 generated EPUBs for throughput (needs target/release/bslib).
    Phase 2 (fresh process) checks persistence. Phase "migrate" (no corpus needed):
    a synthetic Calibre library migrated into a new Bookshelf library (F-202).
    Everything lives under bench/tmp and is deleted afterwards (1.5 GB)."""
    if not app_bin():
        R["app_library"] = {"skipped": "app not built"}
        return
    work = TMP / "library"
    shutil.rmtree(work, ignore_errors=True)
    work.mkdir(parents=True)
    # Calibre → Bookshelf migration (M2 slice 3): synthetic Calibre library (no book files needed)
    mig = {"skipped": "synth-library not built"}
    synth = BIN / f"synth-library{EXE}"
    if synth.exists():
        cal = work / "calibre"
        n_cal = int(os.environ.get("BS_MIGRATE_N", "500"))
        subprocess.run([str(synth), "--out", str(cal), "--count", str(n_cal), "--force"], cwd=ROOT, check=True, stdout=subprocess.DEVNULL)
        mp = {"phase": "migrate", "calibre": str(cal), "newlib": str(work / "migrated")}
        mig = run_app("library", {"BS_LIB": cal, "BS_DATA_DIR": work / "data-migrate", "BS_BENCH_PARAMS": json.dumps(mp)}, timeout=900)
    corpus = ROOT / "data" / "corpus"
    if not corpus.is_dir():
        R["app_library"] = {"skipped": "no corpus", "migrate": mig, "ok": bool(mig.get("ok"))}
        return
    params = {"phase": "import", "src": str(corpus), "newlib": str(work / "lib")}
    bslib = BIN / f"bslib{EXE}"
    n = int(os.environ.get("BS_LIBRARY_N", "1000"))
    if bslib.exists() and n > 0:
        subprocess.run([str(bslib), "gen-corpus", str(corpus), str(work / "gen"), str(n)], check=True, stdout=subprocess.DEVNULL)
        params["big"] = str(work / "gen")
    env = {"BS_LIB": corpus, "BS_DATA_DIR": work / "data", "BS_CORPUS": corpus}
    w = run_app("library", {**env, "BS_BENCH_PARAMS": json.dumps(params)}, timeout=900)
    v = {"skipped": "import phase failed"}
    if w.get("expect_total") is not None:
        vp = {"phase": "verify", "expect_total": w["expect_total"], "row": w["row"]}
        v = run_app("library", {**env, "BS_LIB": work / "lib", "BS_BENCH_PARAMS": json.dumps(vp)})
    R["app_library"] = {"import": w, "verify": v, "migrate": mig, "ok": bool(w.get("ok") and v.get("ok") and mig.get("ok", True))}


def step_csp(args, R):
    """ADR-0020 in the real app: the malicious EPUB samples (generated, pointing at a
    local beacon) open in the reader with nothing executed and no request reaching the
    beacon — with all layers, and with the app CSP alone; then every corpus book still
    renders under the CSP."""
    if not app_bin():
        R["app_csp"] = {"skipped": "app not built"}
        return
    import http.server
    import threading
    hits = []

    class Beacon(http.server.BaseHTTPRequestHandler):
        def _hit(self):
            hits.append(f"{self.command} {self.path}")
            self.send_response(204)
            self.end_headers()
        do_GET = do_POST = do_HEAD = do_OPTIONS = do_PUT = _hit

        def log_message(self, *a):
            pass

    srv = http.server.ThreadingHTTPServer(("127.0.0.1", 0), Beacon)
    threading.Thread(target=srv.serve_forever, daemon=True).start()
    beacon = f"http://127.0.0.1:{srv.server_address[1]}"
    samples = TMP / "csp-samples"
    shutil.rmtree(samples, ignore_errors=True)
    subprocess.run([sys.executable, "-I", ROOT / "bench/fixtures/malicious-epub/gen.py", "--out", samples, "--beacon", beacon],
                   check=True, capture_output=True)
    applog = TMP / "app-csp-probe.log"
    out = {"beacon": beacon}
    runs = [("malicious", samples, {"phase": "malicious", "beacon": beacon}),
            ("malicious_app_csp_only", samples, {"phase": "malicious", "beacon": beacon, "bookCspOff": True})]
    if (ROOT / "data" / "corpus").is_dir():
        runs.append(("corpus", ROOT / "data" / "corpus", {"phase": "corpus", "beacon": beacon}))
    for name, lib, params in runs:
        data = TMP / f"csp-data-{name}"
        shutil.rmtree(data, ignore_errors=True)
        applog.unlink(missing_ok=True)
        hits.clear()
        r = run_app("csp-probe", {"BS_LIB": lib, "BS_DATA_DIR": data, "BS_BENCH_PARAMS": json.dumps(params)}, timeout=600)
        lines = applog.read_text(encoding="utf-8", errors="replace").splitlines() if applog.exists() else []
        r["beacon_hits"] = list(hits)
        r["pwned_in_log"] = [l for l in lines if "PWNED" in l]
        r["nav_blocked"] = [l for l in lines if l.startswith("[nav]")]
        r["ok"] = bool(r.get("ok")) and not hits and not r["pwned_in_log"]
        out[name] = r
    srv.shutdown()
    out["ok"] = all(v.get("ok") for k, v in out.items() if isinstance(v, dict))
    R["app_csp"] = out


def step_bg(args, R):
    """M0 §4.2: background work runs on Rust threads, so hiding the window for
    60s must not slow it (WebKit throttles hidden pages 10-17x; macOS App Nap
    throttles the whole process). One launch: the app idles in the real UI
    while a Rust thread times index-open + sort ranks visible, hidden 60s
    without the App Nap guard, then hidden with it (hardening::busy)."""
    if not app_bin():
        R["app_bg"] = {"skipped": "app not built"}
        return
    lib = ensure_lib(args)
    env = {"BS_LIB": lib, "BS_DATA_DIR": TMP / "bg-data", "BS_THUMBS": TMP / "bg-thumbs",
           "BS_BENCH_PARAMS": json.dumps({"wait_s": 60, "reps": 51})}
    R["app_bg"] = {**run_app("bg-task", env, timeout=400), "lib": str(lib)}



STEPS = {
    "calibre": step_calibre,
    "cold": step_cold,
    "search": step_search,
    "pdf": step_pdf,
    "app-startup": lambda a, R: step_app(a, R, "startup"),
    "app-search": lambda a, R: step_app(a, R, "search"),
    "app-scroll": lambda a, R: step_app(a, R, "scroll"),
    "app-hl": lambda a, R: step_app(a, R, "hl"),
    "app-reload": lambda a, R: step_reload(a, R),
    "app-userdata": lambda a, R: step_userdata(a, R),
    "app-reader-ui": lambda a, R: step_reader_ui(a, R),
    "app-reader-adapter": lambda a, R: step_reader_adapter(a, R),


    "app-library": lambda a, R: step_library(a, R),
    "app-csp": lambda a, R: step_csp(a, R),
    "app-bg": lambda a, R: step_bg(a, R),
}


# Work dirs in bench/tmp per step, deleted right after the step.
SCRATCH = {
    "search": ["search"],
    "app-reload": ["reload"],
    "app-userdata": ["ud-data"],
    "app-reader-ui": ["ui-reader-data"],
    "app-reader-adapter": ["reader-adapter-corpus", "reader-adapter-data"],
    "app-library": ["library"],
    "app-csp": ["csp-samples", "csp-data-malicious", "csp-data-malicious_app_csp_only", "csp-data-corpus"],
    "app-bg": ["bg-data", "bg-thumbs"],
}
# Shared by the app-startup/search/scroll/hl steps (startup fills the thumbnails), deleted at the end.
SCRATCH_SHARED = ["thumbs-bench", "data"]


def clean(args, names):
    if not args.keep_tmp:
        for n in names:
            shutil.rmtree(TMP / n, ignore_errors=True)


# ----------------------------------------------------------------- summary

def summarize(R):
    S, notes = {}, {}
    if R.get("cold") and isinstance(R["cold"], dict) and "skipped" not in R["cold"]:
        for name, runs in R["cold"].items():
            S[f"cold_lib_first_screen[{name}]"] = stat([r["first_screen_ms"] for r in runs])
    st = [r for r in R.get("app_startup", []) if isinstance(r, dict) and "startup" in r]
    if st:
        e2e = stat([r["startup"]["ms_since_harness_spawn"] for r in st])
        S["app_first_screen_e2e"] = e2e
        S["warm_start_first_screen"] = e2e["p95"]
        notes["warm_start_first_screen"] = f"app spawn→首屏封面解码 p95 (n={e2e['n']}); painted={st[0]['startup'].get('painted')}"
        pl = [r["startup"].get("pdfium_loaded") for r in st + R.get("app_startup_slow_index", []) if isinstance(r, dict) and "startup" in r]
        if all(x is not None for x in pl):
            S["pdfium_off_startup"] = not any(pl)
            notes["pdfium_off_startup"] = f"bs_pdf::loaded() at first screen, {len(pl)} runs"
    if isinstance(R.get("app_reload"), dict) and "skipped" not in R["app_reload"]:
        S["app_reload_ok"] = all(v.get("ok") for v in R["app_reload"].values())
        S["app_reload_write_to_ui_s"] = max(v.get("write_to_report_s", -1) for v in R["app_reload"].values())
    slow = [r for r in R.get("app_startup_slow_index", []) if isinstance(r, dict) and "startup" in r]
    if slow:
        S["app_first_screen_e2e_slow_index"] = stat([r["startup"]["ms_since_harness_spawn"] for r in slow])
        S["app_first_screen_slow_index_fast_path_used"] = all(r["startup"].get("fast_windows", 0) > 0 for r in slow)
    cold = [v["p95"] for k, v in S.items() if k.startswith("cold_lib_first_screen") and v]
    if cold:
        # index cold-load + measured app overhead on top of the warm index load
        overhead = 0
        if st:
            overhead = statistics.median(r["startup"]["ms_since_harness_spawn"] - r["startup"]["lib_load_ms"] for r in st)
        S["cold_start_first_screen"] = max(cold) + max(0, overhead)
        notes["cold_start_first_screen"] = f"max cold index p95 {max(cold):.0f}ms + app overhead {overhead:.0f}ms"
    elif st:
        S["cold_start_first_screen"] = S["warm_start_first_screen"]
        notes["cold_start_first_screen"] = "no cold run on this OS; = warm e2e"
    bg = R.get("app_bg")
    if isinstance(bg, dict) and bg.get("hidden_after_wait_ms"):
        med = statistics.median
        base = med(bg["visible_ms"])
        S["background_task_slowdown"] = round((med(bg["hidden_after_wait_ms"]) / base - 1) * 100, 1)
        notes["background_task_slowdown"] = (f"index open + sort ranks, median of {bg['reps']}: visible {base:.0f}ms; hidden 60s, "
                                             f"no App Nap guard {med(bg['hidden_no_guard_ms']):.0f}ms; with guard {med(bg['hidden_after_wait_ms']):.0f}ms")
    cal = R.get("calibre")
    if cal:
        # keys as the app sorts them: ICU keys via load-time ranks (TitleIcu/AuthorIcu are the old per-request path)
        app_keys = lambda d: {k: v for k, v in d.items() if k not in ("TitleIcu", "AuthorIcu") and "(load)" not in k} if "TitleIcuRanked" in d else d
        S["sort"] = max((v for r in cal["runs"] for v in app_keys(r["sort_ms"]).values()), default=None)
        notes["sort"] = "Rust-side worst key as the app sorts (ICU via load-time ranks), excl. IPC"
        if not R.get("app_search"):
            S["instant_search"] = max(q["p95_ms"] for r in cal["runs"] for q in r["search"])
            notes["instant_search"] = "Rust-side only (app not run)"
    a = R.get("app_search")
    if a and "search" in a:
        k = a["search"]["keystroke_to_paint_ms"]
        S["instant_search"] = k["p95"]
        vis = a["search"].get("visibility") == "visible"
        notes["instant_search"] = f"keystroke→{'painted' if vis else 'DOM commit'} p95 n={k['n']}; visibility={a['search'].get('visibility')}" + \
            ("" if a["search"].get("visibility") == "visible" else " (paint excluded: +≤1 frame)")
    b = R.get("search", {}).get("body", {})
    if b.get("tantivy"):
        S["body_search_top50"] = b["tantivy"]["worst_p95_ms"]
        notes["body_search_top50"] = f"Tantivy+jieba, {b['tantivy'].get('books')} books, worst query p95"
    sc = R.get("app_scroll", {}).get("scroll")
    if sc and "runs" in sc and sc.get("mode") != "hidden-proxy":
        S["cover_wall_fps"] = min(r["fps"] for r in sc["runs"])
        S["cover_placeholder_p95"] = max((r.get("cover_latency_ms") or {}).get("p95", 0) for r in sc["runs"])
        notes["cover_wall_fps"] = f"refresh {sc.get('refresh_hz', 0):.0f}Hz; dropped% " + ", ".join(f"{r['dropped_pct']:.2f}" for r in sc["runs"])
    elif sc and sc.get("mode") == "hidden-proxy":
        notes["cover_wall_fps"] = "页面不可见（锁屏/CI 无显示），fps 无法测；代理指标=同步主线程每帧工作 p95 " + \
            ", ".join(f"{r['speed_px_s']}px/s:{r['step_work_ms']['p95']:.0f}ms/超16.7ms {r['over_budget_pct']:.1f}%" for r in sc["runs"])
    elif sc:
        notes["cover_wall_fps"] = sc.get("skipped") or sc.get("error")
    hl = R.get("app_hl", {})
    if hl.get("verify", {}).get("results"):
        S["highlights_restore"] = bool(hl["verify"].get("all_ok"))
        notes["highlights_restore"] = f"{sum(1 for r in hl['verify']['results'] if r.get('ok'))}/{len(hl['verify']['results'])} books"
    if hl.get("open_ms_fresh_process"):
        S["epub_open"] = max(v for v in hl["open_ms_fresh_process"].values() if v is not None)
        notes["epub_open"] = "worst book, fetch→parse→first layout, fresh process"
    for key in ("app_userdata", "app_reader_ui"):
        if key not in R:
            continue
        ud = R[key]
        if not isinstance(ud, dict) or "skipped" in ud:
            continue
        prev = S.get("reading_data_persists", True)
        S["reading_data_persists"] = prev and bool(ud.get("ok"))
        failed = [c["name"] for ph in ("write", "verify") for c in (ud.get(ph) or {}).get("checks", []) if not c.get("ok")]
        what = "API: write→restart→verify, 2 libraries" if key == "app_userdata" else "reader UI (foliate): hl+note+bookmark+position→restart"
        notes["reading_data_persists"] = "; ".join(filter(None, [notes.get("reading_data_persists"), what + (f" failed: {failed}" if failed else "") +
            ("" if all("checks" in (ud.get(ph) or {}) for ph in ("write", "verify")) else f" error: {ud}")]))
    ra = R.get("app_reader_adapter")
    if isinstance(ra, dict) and "skipped" not in ra:
        S["reader_adapter_ok"] = bool(ra.get("ok"))
        failed = [f"{r['book']}:{k}" for ph in ("write", "verify") for r in (ra.get(ph) or {}).get("results", [])
                  for k, c in (r.get("checks") or {}).items() if not c.get("ok")]
        notes["reader_adapter_ok"] = f"{len((ra.get('write') or {}).get('results', []))} books" + (f"; failed: {failed}" if failed else "") + \
            ("" if all("results" in (ra.get(ph) or {}) for ph in ("write", "verify")) else f"; error: {str(ra)[:300]}")
        cold, warm = {}, {}
        for b, runs in (ra.get("pdf_open") or {}).items():
            rr = [r["results"][0]["runs"] for r in runs if r.get("results") and r["results"][0].get("runs")]
            if rr:
                cold[b] = statistics.median(x[0]["total_ms"] for x in rr)
                warm[b] = statistics.median(y["total_ms"] for x in rr for y in x[1:]) if any(len(x) > 1 for x in rr) else None
        if cold:
            S["pdf_first_page_pdfjs"] = max(cold.values())
            notes["pdf_first_page_pdfjs"] = "file→first page painted, median of fresh processes; cold/warm ms: " + \
                ", ".join(f"{b} {cold[b]:.0f}/{(warm[b] or 0):.0f}" for b in cold)
    cs = R.get("app_csp")
    if isinstance(cs, dict) and "skipped" not in cs:
        S["content_security"] = bool(cs.get("ok"))
        parts = []
        for k, v in cs.items():
            if isinstance(v, dict):
                bk = v.get("books") or []
                parts.append(f"{k}: {sum(1 for b in bk if b.get('ok'))}/{len(bk)} ok, beacon hits {len(v.get('beacon_hits', []))}, "
                             f"PWNED {len(v.get('pwned_in_log', []))}" + (f", error {v.get('error') or v.get('fatal')}" if v.get('error') or v.get('fatal') else ""))
        notes["content_security"] = "; ".join(parts)
    pdf = R.get("pdf", {}).get("files")
    if pdf:
        S["pdf_first_page"] = max(f.get("first_page_ms", 0) for f in pdf if "error" not in f)
        notes["pdf_first_page"] = "PDFium 1600x2200 render, worst file"
    verdicts = []
    for key, label, target, op in TARGETS:
        v = S.get(key)
        if v is None:
            ok = None
        elif op == "le":
            ok = v <= target
        elif op == "ge":
            ok = v >= target
        else:
            ok = v == target
        verdicts.append({"key": key, "target": label, "value": v, "pass": ok, "note": notes.get(key, "")})
    return S, verdicts


def markdown(meta, verdicts):
    h = meta["hardware"]
    lines = [f"# Bench {meta['profile']} — {meta['stamp']}", "",
             f"- Machine: {h.get('cpu')} / {h.get('mem_gb')} GB / {h.get('os')} {h.get('os_version') or h.get('os_release')} / {h.get('machine')}",
             f"- Commit {h.get('git')}, {h.get('rustc')}, CI={h.get('ci')}",
             f"- Library: {meta['lib']}", "",
             "| 目标 | 实测 | 结果 | 说明 |", "|---|---|---|---|"]
    for v in verdicts:
        val = v["value"]
        val = "—" if val is None else (f"{val:.1f}" if isinstance(val, float) else str(val))
        res = {True: "✅ PASS", False: "❌ FAIL", None: "⚪ 未测"}[v["pass"]]
        lines.append(f"| {v['target']} | {val} | {res} | {v['note']} |")
    if meta.get("errors"):
        lines += ["", "## Errors", ""] + [f"- `{k}`: {e}" for k, e in meta["errors"].items()]
    return "\n".join(lines) + "\n"


def main():
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("--profile", choices=["smoke", "full"], default="smoke")
    ap.add_argument("--only", help="comma-separated steps: " + ",".join(STEPS))
    ap.add_argument("--skip", default="")
    ap.add_argument("--runs", type=int)
    ap.add_argument("--lib")
    ap.add_argument("--big-lib", help="also run calibre/cold on this larger library (off by default)")
    ap.add_argument("--keep-tmp", action="store_true", help="keep the steps' work dirs in bench/tmp")
    ap.add_argument("--count", type=int, default=2000, help="smoke: generated library size")
    ap.add_argument("--body-books", type=int)
    ap.add_argument("--out", default=str(ROOT / "bench" / "results"))
    args = ap.parse_args()
    smoke = args.profile == "smoke"
    args.runs = args.runs or (3 if smoke else 5)
    args.lib = args.lib or str(ROOT / ("bench/tmp/ci-lib" if smoke else "data/synth/lib-2k"))
    args.body_books = args.body_books if args.body_books is not None else (200 if smoke else 5000)
    TMP.mkdir(parents=True, exist_ok=True)
    # Spotlight indexing the library copies made here used ~2.5 cores during app runs
    (TMP / ".metadata_never_index").touch()

    steps = args.only.split(",") if args.only else list(STEPS)
    steps = [s for s in steps if s not in args.skip.split(",")]
    R, errors = {}, {}
    try:
        for s in steps:
            try:
                STEPS[s](args, R)
            except Exception as e:  # record and continue: one broken step must not hide the others
                errors[s] = str(e)[:1500]
                log("step failed:", s, e)
            finally:
                clean(args, SCRATCH.get(s, []))
    finally:
        clean(args, SCRATCH_SHARED)
    try:
        S, verdicts = summarize(R)
    except Exception as e:  # never lose the raw results to a summary bug
        S, verdicts = {}, []
        errors["summary"] = repr(e)
    stamp = dt.datetime.now().strftime("%Y%m%d-%H%M%S")
    meta = {"stamp": stamp, "profile": args.profile, "lib": args.lib, "steps": steps,
            "hardware": hardware(), "errors": errors}
    out = Path(args.out)
    out.mkdir(parents=True, exist_ok=True)
    base = out / f"{stamp}-{args.profile}-{platform.system().lower()}"
    base.with_suffix(".json").write_text(json.dumps({"meta": meta, "summary": S, "verdicts": verdicts, "raw": R},
                                                    ensure_ascii=False, indent=1, default=str), encoding="utf-8")
    md = markdown(meta, verdicts)
    base.with_suffix(".md").write_text(md, encoding="utf-8")
    print(md)
    log("wrote", base.with_suffix(".json"), base.with_suffix(".md"))
    sys.exit(1 if errors and os.environ.get("BENCH_STRICT") else 0)


if __name__ == "__main__":
    main()
