#!/usr/bin/env python3
"""README screenshots of the real app (not the browser mock).

    python3 -I bench/shots.py --lib "<folder of public-domain books>" --out docs/images

Launches the release binary in `shot` mode once per config; the app walks its
scenes, snapshots its own web view (WKWebView, `shot_capture`) into --out and
logs `SCENE <name>`. The bench window stays invisible, so nothing flashes on
screen. With BS_BENCH_VISIBLE=1 the window is shown and captured with
`screencapture -l` instead (includes the native title bar; needs Screen
Recording permission for the terminal). App data goes to a
temp dir; the user's UI prefs are saved/restored by app/src/shotMode.js.
"""
import argparse, atexit, json, os, shutil, subprocess, sys, tempfile, time
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
SWIFT = """import CoreGraphics
let pid = Int(CommandLine.arguments[1])!
let l = CGWindowListCopyWindowInfo([.optionOnScreenOnly], kCGNullWindowID) as! [[String: Any]]
for w in l where (w["kCGWindowOwnerPID"] as? Int) == pid && (w["kCGWindowLayer"] as? Int) == 0 {
  let b = w["kCGWindowBounds"] as! [String: Any]
  if (b["Width"] as! Double) > 400 { print(w["kCGWindowNumber"]!); break }
}
"""

CONFIGS = [
    {"name": "en", "lang": "en", "theme": "light",
     "scenes": ["wall", "reader-hl", "book", "notes", "home", "palette", "list"]},
    {"name": "dark", "lang": "en", "theme": "dark", "scenes": ["wall", "reader"], "fraction": 0.3},
    {"name": "zh", "lang": "zh", "theme": "light", "scenes": ["wall", "search"], "query": "alice"},
]
# --i18n: layout check in other UI languages (long German words, CJK glyphs, RTL)
I18N_SCENES = ["wall", "list", "book", "home", "notes", "settings", "devices", "palette", "menu", "onboarding", "reader"]
# --m2: M2 screens on a Bookshelf library (edit, batch, inbox, trash, shelves, full-text, migrate, activity, doctor)
M2_SCENES = ["wall", "home", "edit", "batch", "inbox", "trash", "content", "shelf", "migrate", "activity", "maint", "menu"]
M3_SCENES = ["devices", "devkobo", "devkindle", "mtp", "devsettings", "kindle", "convert", "notes"]
CONFIGS_M2 = [{"name": l, "lang": l, "theme": "light", "scenes": M2_SCENES} for l in ["zh", "en"]]
CONFIGS_I18N = [{"name": l, "lang": l, "theme": "light", "scenes": I18N_SCENES, "pq": "a"} for l in ["ja", "de", "ar"]]


def app_bin():
    for p in [ROOT / "target/release/bookshelf-app"]:
        if p.exists():
            return p
    sys.exit("build first: cd app && pnpm tauri build --no-bundle")


def window_id(swift_bin, pid):
    out = subprocess.run([swift_bin, str(pid)], capture_output=True, text=True).stdout.split()
    return out[0] if out else None


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--lib", required=True)
    ap.add_argument("--out", default=str(ROOT / "docs/images"))
    ap.add_argument("--only", nargs="*")
    ap.add_argument("--i18n", action="store_true", help="UI-language layout check (ja/de/ar…) instead of README shots")
    ap.add_argument("--m3", action="store_true", help="M3 screens (set BS_DEVICE_DIRS for fake devices; a fake MTP Kindle is added via BS_FAKE_MTP)")
    ap.add_argument("--m2", action="store_true", help="M2 screens (use a Bookshelf library) in zh/en, or --langs")
    ap.add_argument("--langs", nargs="*", help="with --i18n: languages to shoot (default ja de ar)")
    a = ap.parse_args()
    out = Path(a.out); out.mkdir(parents=True, exist_ok=True)
    tmp = Path(tempfile.mkdtemp(prefix="bs-shots-"))
    if not os.environ.get("BS_SHOTS_KEEP"):
        atexit.register(shutil.rmtree, tmp, ignore_errors=True)  # also on error / Ctrl-C
    (tmp / "w.swift").write_text(SWIFT)
    swift_bin = str(tmp / "wins")
    subprocess.run(["swiftc", "-O", "-o", swift_bin, str(tmp / "w.swift")], check=True)
    data = tmp / "data"  # shared by configs, so highlights made in `en` show up later
    configs = CONFIGS
    if a.m3:
        configs = [{"name": "m3-" + l, "lang": l, "theme": "light", "scenes": M3_SCENES} for l in (a.langs or ["zh", "en"])]
    elif a.m2:
        configs = [{**CONFIGS_M2[0], "name": "m2-" + l, "lang": l} for l in (a.langs or ["zh", "en"])]
    elif a.i18n:
        configs = [{**CONFIGS_I18N[0], "name": l, "lang": l} for l in a.langs] if a.langs else CONFIGS_I18N
    for cfg in configs:
        if a.only and cfg["name"] not in a.only:
            continue
        log = tmp / f"{cfg['name']}.log"
        visible = bool(os.environ.get("BS_BENCH_VISIBLE"))
        if not visible:
            cfg = {**cfg, "shot_dir": str(out.resolve())}  # the app snapshots itself; no window on screen
        env = {**os.environ, "BS_BENCH": "shot", "BS_BENCH_OUT": str(tmp / "r.json"),
               "BS_LIB": a.lib, "BS_DATA_DIR": str(data), "BS_BENCH_PARAMS": json.dumps(cfg)}
        if a.m3:
            env.setdefault("BS_FAKE_MTP", "1")  # F-304 'mtp' scene: a Kindle over MTP (no hardware needed)
        p = subprocess.Popen([str(app_bin())], cwd=ROOT, env=env, stdout=subprocess.DEVNULL, stderr=open(log, "w"))
        seen, t_end = set(), time.time() + max(120, 20 * len(cfg.get("scenes", [])))
        while p.poll() is None and time.time() < t_end:
            time.sleep(0.15)
            for line in log.read_text(errors="replace").splitlines():
                if "SCENE " in line:
                    s = line.split("SCENE ", 1)[1].strip()
                    if s in seen:
                        continue
                    seen.add(s)
                    dst = out / f"{cfg['name']}-{s}.png"
                    if visible:
                        wid = window_id(swift_bin, p.pid)
                        if wid:
                            subprocess.run(["screencapture", "-x", "-o", f"-l{wid}", str(dst)])
                    print(("captured " if dst.exists() else "MISSED ") + str(dst))
        r = tmp / "r.json"
        if r.exists():
            print("  report:", r.read_text()[:600]); r.unlink()
        if p.poll() is None:
            p.kill()
            print("timeout; log:", log)
        for line in log.read_text(errors="replace").splitlines():
            if "error" in line.lower() or "fatal" in line.lower():
                print("  ", line[:300])


if __name__ == "__main__":
    main()
