# Shelfmere

**A fast, modern, local-first ebook manager and reader. It opens your existing Calibre library in under half a second.**

**Website:** [www.shelfmere.com](https://www.shelfmere.com) · [中文](https://www.shelfmere.com/zh/)

![Shelfmere library view: a cover wall with a library overview panel](docs/images/en-wall.png)

> Shelfmere (书屿 in Chinese) was called **Bookshelf** until December 2026. Existing libraries, settings and `bookshelf://` links keep working.

> **Status: early alpha (M1).** The library browser and the reader work every day on macOS. Importing into Shelfmere's own library, devices and conversion are still being built. See the [roadmap](#roadmap).

---

## Why Shelfmere?

[Calibre](https://calibre-ebook.com) is a remarkable piece of software. Millions of people use it, and it has organised ebooks for nearly two decades. But using it every day shows its age:

- **It gets slow on big libraries.** Start-up, scrolling and searching all slow down once you have tens of thousands of books.
- **The interface is from another era.** It is dense, modal and full of dialogs, and it looks out of place on a modern desktop.
- **Reading is an afterthought.** The viewer is a separate window, and your highlights and notes don't feel like part of your library.
- **It is weak with CJK text.** Searching 红楼梦 does not find 紅樓夢, and you can't type `hlm` to find it.

Shelfmere keeps what makes Calibre great: your files stay on your disk in plain folders, nothing is locked in, and nothing goes to the cloud. Around that it builds a faster, calmer app that is pleasant to read in.

**You don't have to migrate.** Point Shelfmere at your existing Calibre library and it opens it **read-only**. It never writes to `metadata.db` or touches your files, so you can try it alongside Calibre with zero risk.

## Highlights

| | |
|---|---|
| ⚡ **Fast at any size** | Warm start to a full cover wall in **~0.4 s on a 50,000-book library**. Search-as-you-type answers in **≤ 30 ms**. |
| 📚 **Works with Calibre today** | Attaches to an existing Calibre library with zero writes. Plain folders of EPUB/PDF files work too, and you can switch between several libraries. |
| 📖 **A real reader built in** | Paginated or scrolling EPUB, plus PDF, with good typography. Opens a typical EPUB in about a quarter of a second. |
| 🖍 **Highlights, notes, bookmarks** | Colour highlights with notes, all gathered on one Notes page across every book. Reading progress and status (reading / want to read / finished) are tracked for you. |
| ⌘ **Keyboard-first** | A ⌘K command palette, arrow-key navigation on the cover wall, Space to read and type-to-search. |
| 🀄 **Great with Chinese** | Simplified and Traditional Chinese match each other, and pinyin works (`hlm` finds 红楼梦). The UI ships in English, 简体中文 and 繁體中文, and more languages are on the way. |
| 🔒 **Local-first and private** | No account and no telemetry by default. Your data lives in SQLite files next to your library. |
| 🆓 **Free software** | GPL-3.0-or-later. No DRM removal, ever. |

## Screenshots

<table>
<tr>
<td width="50%"><img src="docs/images/en-reader-hl.png" alt="Reader with two highlights"><br><sub><b>Reader.</b> Highlight in several colours and attach notes. The controls fade away while you read.</sub></td>
<td width="50%"><img src="docs/images/reader-chrome.png" alt="Reader with toolbar and progress bar"><br><sub><b>Reader controls.</b> Table of contents, typography, in-book search, highlights and bookmarks. Location and time left in the chapter appear at the bottom.</sub></td>
</tr>
<tr>
<td><img src="docs/images/en-book.png" alt="Book detail page"><br><sub><b>Book page.</b> Metadata, formats, your progress and your notes in one place.</sub></td>
<td><img src="docs/images/en-notes.png" alt="Notes page listing highlights from all books"><br><sub><b>Notes.</b> Every highlight and note from every book, searchable, with a jump back into the text.</sub></td>
</tr>
<tr>
<td><img src="docs/images/en-palette.png" alt="Command palette"><br><sub><b>⌘K palette.</b> Jump to any book or action, or search the full text of the library.</sub></td>
<td><img src="docs/images/zh-search.png" alt="Chinese UI with instant search"><br><sub><b>中文界面.</b> Instant search: 3 results in 1 ms.</sub></td>
</tr>
</table>

## Performance

Measured on an Apple M2 Pro with a synthetic 50,000-book Calibre library. The benchmark harness is in [`bench/`](bench), and the full numbers are in [docs/M1-PROGRESS.md](docs/M1-PROGRESS.md) and [docs/M0-REPORT.md](docs/M0-REPORT.md).

| What | Target | Measured |
|---|---|---|
| Warm start → first screen of covers (50k books) | ≤ 400 ms | p95 ≈ 384–417 ms (depends on machine load) |
| Search-as-you-type over 50k books | ≤ 30 ms | ≈ 15 ms (50k), ≈ 26 ms (100k) |
| Open an EPUB to the first page | ≤ 500 ms | ≈ 260 ms |

The ~350 ms floor on start-up is the system WebView launching, not the library. The first screen is served from a fast path that does not get slower as the library grows. Numbers on a 16 GB M1 and on mid-range Windows hardware are still to be measured.

## Roadmap

Shelfmere 1.0 is planned as three milestones. See [docs/roadmap.md](docs/roadmap.md) for the details.

- **M1: Alpha (macOS), in progress.** A fast Calibre library browser plus the reader: instant search, highlights and notes, multiple libraries, i18n.
- **M2: public Beta (macOS + Windows).** Shelfmere's own library (import, dedupe, trash and undo), migration from Calibre, metadata editing and online lookup, smart shelves, full-text search.
- **M3: 1.0 (+ Linux).** Devices (Kobo, Kindle, Send to Kindle), format conversion, and exporting highlights to your notes tools.

Sync and mobile come after 1.0.

What Shelfmere will **not** do: run Calibre plugins, remove DRM, or require an account.

## Building from source

You need [Rust](https://rustup.rs) (the version pinned in `rust-toolchain.toml`), Node.js 22+ with [pnpm](https://pnpm.io), and the [Tauri 2 prerequisites](https://v2.tauri.app/start/prerequisites/) for your platform.

```sh
git clone https://github.com/williamwa/shelfmere.git
cd shelfmere/app
pnpm install
pnpm tauri dev                  # run in development
pnpm tauri build --no-bundle    # release binary → target/release/shelfmere
```

Run the Rust tests from the repo root with `cargo test --workspace`. The UI can also run in a plain browser with demo data (`pnpm dev`), which is handy for working on the design.

### Project layout

```
app/              Tauri 2 app: React 19 UI (app/src) + Rust commands (app/src-tauri)
crates/
  bs-calibre/     Read-only access to Calibre's metadata.db, fast first-screen snapshot
  bs-search/      In-memory instant search (CJK folding, prefix/substring matching)
  bs-pdf/         PDF rendering and covers via PDFium
tools/            Synthetic library generator for benchmarks
bench/            Start-up / search / reader benchmarks and the screenshot harness
docs/             Vision, requirements, architecture, ADRs, roadmap
website/          Official website: bilingual static pages and their generator
```

## Documentation

- [Vision and positioning](docs/vision.md)
- [Requirements](docs/requirements.md) and [features](docs/FEATURES.md)
- [Architecture](docs/architecture.md) and [decision records](docs/adr)
- [Roadmap](docs/roadmap.md) and [risks](docs/risks.md)
- [Docs index](docs/README.md)

## Acknowledgements

Shelfmere stands on the shoulders of [Calibre](https://calibre-ebook.com) by Kovid Goyal and its contributors, [foliate-js](https://github.com/johnfactotum/foliate-js) (the reader engine), [Tauri](https://tauri.app), [PDF.js](https://mozilla.github.io/pdf.js/) and [PDFium](https://pdfium.googlesource.com/pdfium/). The screenshots use public-domain books from [Project Gutenberg](https://www.gutenberg.org) and [Standard Ebooks](https://standardebooks.org).

Shelfmere is an independent project and is not affiliated with Calibre.

## License

[GPL-3.0-or-later](https://www.gnu.org/licenses/gpl-3.0.html). Contributions require agreeing to a CLA (see [ADR-0015](docs/adr/0015-license-gpl3-cla.md)).
