# UnCapture: developer notes

How UnCapture works under the hood, how to build and test it, and where the code
lives. For what the app does in plain words, see [README.md](README.md). Before
sending a change, read [CONTRIBUTING.md](CONTRIBUTING.md).

Licensed under the [Apache License 2.0](LICENSE); copyright 2026 Fazmin Nizam.
Third-party material, including the bundled fonts, is listed in [NOTICE](NOTICE).

UnCapture is a desktop app that keeps writing readable to people but scrambled
for machines. Everything runs locally: no accounts, no network, no uploads.

Built in Rust with [Tauri 2](https://tauri.app). The UI is plain HTML, CSS and
JavaScript with no build step; all the work happens in Rust.

## What it does

| Mode | For | How it works |
| --- | --- | --- |
| **Social post** | LinkedIn, Substack, Facebook, email: anywhere that keeps only plain text | Three optional layers: lookalike letters from other alphabets, invisible zero-width joiners between letters, and short runs of letters stored backwards inside a right-to-left override that your screen flips back. Displays normally in any font. |
| **Web page** | Sites with an HTML/embed block (WordPress, Squarespace, Webflow, Ghost) | Builds a one-off *Shards* font: every letter is cut into two or three overlapping, meaningless fragments, each on its own private-use code point. Each occurrence of a letter uses a random cut, order and code points, so no code point stands for a letter. You get a paste-ready snippet with the font embedded as WOFF and an optional visible rights line, plus CSS, the `.ttf`, or a standalone page. |
| **Document** | Screenplays, manuscripts, reports (PDF or `.docx`) | Rebuilds the file as a PDF drawn with Shards fonts: each character is its shards at the original position, and the ToUnicode map points every shard at its own private-use symbol. Each page gets a small rights line (optional) and the file carries a TDMRep reservation in its XMP metadata. Shuffled drawing order and invisible decoy words remain as optional extras. |
| **Your site** | Your own website | Makes the **Mark** files AI crawlers check and EU law asks for (robots.txt groups plus the IETF `Content-Usage` rule, W3C TDMRep `tdmrep.json` and head tag, an RSL 1.0 licence, a `_headers` file) and the **Gate**: a Cloudflare Worker that refuses AI crawlers, lets search engines in after a DNS check, shows link-preview bots the page head only, and asks other visitors for a one-second proof-of-work check. Readers and search engines see normal text. |

**Time split** (experimental, Web mode, off by default) aims at screenshots
rather than copied text. The embed stacks two or three copies of the text, and a
few lines of script show one copy per screen refresh. Each letter's shards are
spread across the copies, and a shard missing from a copy is replaced by a blank
glyph of the same width, so every copy lays out identically. Your eye merges the
copies; a single screenshot holds only fragments. Without script, or when the
reader asks for reduced motion, every copy shows at once and the text reads
normally. It needs a one-off font (not a font key).

What it achieved, on `tests/sample.txt` (848 characters) in headless Chrome:

| | Plain Shards | 2 frames | 3 frames |
| --- | --- | --- | --- |
| OCR (RapidOCR) on one screenshot | 94% | 75% | 13–14% |
| Render + match on one frame | ~100% | 63–65% | 8–12% |
| Vision model (Gemma 4 E4B, local), first 3 lines of one frame | 99% | 39–50% | 13–23% |
| OCR on a few screenshots merged | n/a | 94% | 94% |
| Perceived contrast, dark text on white (static is 12:1) | 12:1 | 2.4:1 | **1.6:1** |
| Perceived contrast, light text on black (static is 16:1) | 16:1 | 9.4:1 | 6.5:1 |
| Embed size | 26 KB | 31 KB | 35 KB |

Read it as: 3 frames defeats a single screenshot; 2 frames barely helps;
merging screenshots undoes either. Because each fragment is lit only part of
the time, text looks lighter: on light pages 3 frames falls far below the WCAG
4.5:1 minimum, on dark pages it stays above it. Each fragment flickers at the
refresh rate divided by the frame count (20 Hz for 3 frames on a 60 Hz screen),
which is visible and within the range that can affect people with photosensitive
epilepsy; it needs 120 Hz or faster screens to look steady. The perceived figures
assume the eye averages the frames (Talbot-Plateau law); flicker on real screens
wasn't measured. Frontier vision models weren't tested.

**Plain text button** (experimental, Web mode, off by default; `src/reader.rs`) gives
people who can't use drawn letters a way in. The text is encrypted (AES-128-CBC)
under a key derived with PBKDF2-SHA-256 from a one-byte secret that isn't in the
page. The page tries secrets until the check value matches, so making an embed
costs one derivation and opening it costs 128 on average. The script puts
`aria-hidden` on the drawn text, shows the button, and on a press replaces the
block with real paragraphs and moves focus there. Without WebCrypto (http pages)
or script, the button never shows. It prices bulk copying; it doesn't prevent it.
See the results below for the cost.

**Alphabets**: `cipher_charset` lists every script that needs no shaping and runs
left to right; a template offers those it has glyphs for. `keyed_charset` is
frozen, and a test pins the codes and widths of a keyed font, because changing them
would silently break the font files people already host.

**Font keys** rebuild the same Shards font every time from a 24-character key,
so a site can host one font file for many texts (one cut pattern per letter
keeps the file near v0.1 size; shard order, carrier and code points still vary
per occurrence). Keys are treated like passwords: the UI only shows them
masked, and *Copy key* sends the full key straight to the clipboard from Rust.
Keyed fonts got new family names in v0.2, so a site never pairs an old v0.1
font file with new text.

**History** keeps what you obscure in a local SQLite database so you can copy
it again or edit it. It can be turned off and cleared in Settings.

**Light and dark themes**: follow the system or pick one; the toggle sits at
the bottom of the sidebar. **Text size** runs from 80% to 150% (A buttons in the
sidebar and Settings, or Ctrl +, Ctrl − and Ctrl 0). The stylesheet sizes
everything in rem, so one `--text-scale` variable on the root scales text and
spacing together, and container queries switch to the compact sidebar and a
single column sooner at large sizes. The saved theme and text size are applied
before first paint.

## Run it

Prerequisites: Rust (stable, MSVC toolchain on Windows), the
[Tauri prerequisites](https://tauri.app/start/prerequisites/) for your OS
(WebView2 is built into Windows 10/11), and the Tauri CLI:

```sh
cargo install tauri-cli --version "^2"
```

Then, from this folder:

```sh
cargo tauri dev      # run with hot reload of the ui/ folder
cargo tauri build    # release build plus installers in target/release/bundle
cargo test           # engine and database tests
```

`cargo run -p uncapture` also works for a quick debug run.

### Release installers

The [desktop installer workflow](https://github.com/Fazmin/uncapture/actions/workflows/release.yml)
builds a universal macOS `.dmg` (Apple Silicon and Intel) and a Windows x64
`-setup.exe`. To release from a clean checkout of `main` with push access to
`origin`, run:

```sh
cargo app-release
```

The first run pushes `v0.1.13`. Once the current version has a tag on `origin`,
the next run bumps the patch version (for example, `0.1.13` to `0.1.14`),
updates both manifests and `Cargo.lock`, and commits those changes with your
Git identity. The command pushes `main` and the release tag together. If the
push is rejected, fix the cause and rerun to retry the same local tag.

GitHub tests and builds both installers, then attaches them to a draft in
[Releases](https://github.com/Fazmin/uncapture/releases). Check the installers
and release notes, then click **Publish release** to make the downloads visible.

Use `cargo app-release --dry-run` to see which version would be tagged without
committing, tagging, or pushing. To test the builds without creating a release,
use **Run workflow** in GitHub Actions (or `gh workflow run release.yml`)
and download the installers from the run's **Artifacts**.

Manual builds and releases without Apple credentials use an ad-hoc signature
on macOS, so Gatekeeper can still block the first launch. To sign and notarize
tagged releases, add the GitHub Actions secrets `APPLE_CERTIFICATE` (the
base64-encoded Developer ID Application `.p12`), `APPLE_CERTIFICATE_PASSWORD`,
`APPLE_ID`, `APPLE_PASSWORD` (an app-specific password), and `APPLE_TEAM_ID`.
See [Tauri's macOS signing guide](https://v2.tauri.app/distribute/sign/macos/).
The Windows installer is unsigned and may trigger a SmartScreen warning.

### Browser demo

The [browser demo](https://fazmin.github.io/UnCapture/) is the desktop UI running
on GitHub Pages. `ui/` is used unchanged. `site/browser.js` stands in for the
Tauri commands: it keeps settings, font keys and history in the browser's local
storage and turns save dialogs into downloads. The engine is `uncapture-core`
compiled to WebAssembly through `crates/uncapture-wasm`, and it runs in a worker
(`site/worker.js`). WebAssembly can't unwind, so a panic stops that worker's
instance. `browser.js` then starts a fresh worker and shows an error.

To build and test it locally:

```sh
rustup target add wasm32-unknown-unknown
cargo install wasm-bindgen-cli --version <the wasm-bindgen version in Cargo.lock> --locked
site/build.sh                      # writes target/site
python -m http.server -d target/site 8000   # then open http://localhost:8000
node tests/site.e2e.mjs            # every mode, end to end, in headless Chrome or Edge
```

The [Browser demo workflow](https://github.com/Fazmin/UnCapture/actions/workflows/pages.yml)
rebuilds and publishes it whenever `ui/`, `site/`, `crates/` or `assets/` change on
`main`. One-time setup: **Settings → Pages → Source: GitHub Actions**. When you
add a command to `src-tauri/src/commands.rs`, add the same command to
`site/browser.js`. If you don't, the demo shows "The browser demo doesn't support …".

### Tests and measurements

```sh
cargo test                                   # engine, PDF and database tests
node --test tests/gate.test.mjs              # the Gate worker exactly as the engine writes it
cargo run --release -p uncapture-core --example samples -- tests/sample.txt target/redteam
python tests/redteam.py target/redteam       # how much text each decoder recovers
node tests/render-check.mjs                  # pixel fidelity in headless Chrome, four styles
node tests/reader-check.mjs                  # the plain text button: accessibility tree, keyboard, exact text, cost
node tests/timesplit-check.mjs [--dark]      # time split screenshots, live and per frame, in headless Chrome
python tests/timesplit_eval.py target/timesplit [--vlm URL MODEL]   # OCR, render + match, perceived contrast (needs rapidocr_onnxruntime)
node tests/app.e2e.mjs                       # the real app over WebView2 (see the file for the isolated build)
node tests/site.e2e.mjs                      # the browser demo in headless Chrome (build it with site/build.sh first)
cargo run --release -p uncapture-core --example bench_pdf -- 110 out.pdf
cargo run -p uncapture-core --example site_files -- https://example.com out-dir
```

### Latest results

Run on 22 December 2026 unless noted (each run builds new random fonts, so figures move a few points):

| Check | Result |
| --- | --- |
| `cargo test` | 64 engine tests and 5 database tests pass |
| `node --test tests/gate.test.mjs` | 5 of 5 pass |
| `node tests/app.e2e.mjs` | 12 of 12 steps pass |
| `node tests/site.e2e.mjs` | 18 of 18 checks pass |
| `tests/redteam.py`, v0.2 Shards | mean of 12 fonts (range): per-glyph lookup 8.4% (4.3–12.3), shard-aware vote 85.5% (81.7–90.2). One font: render + match 99.3%, normaliser 0%. Chance (the looked-up letters shuffled) is about 7% |
| `tests/redteam.py`, `sample-cyrillic-greek.txt` | mean of 12 fonts (range): per-glyph lookup 25.3% (17.0–42.6), shard-aware vote 81.5% (78.7–84.0). One font: render + match 92.3%, normaliser 0.2%. Chance is about 5%, so per-glyph lookup does recover some letters |
| Cutting without bridges, before and after (12 fonts each) | Latin: per-glyph 7.6% → 8.4%, shard-aware 80.4% → 85.5%. Greek and Cyrillic: 21.8% → 25.3%, 77.2% → 81.5%. Up to v0.1.16, cuts left zero-width lines across the holes of letters like "o", which Windows drew as faint strokes; they also added a little noise against the shard-aware decoder |
| `tests/reader-check.mjs` | 4 of 4 pass; opening takes 0.9 s on average and 1.9 s at worst in desktop Chrome (phones not measured), and about 470 CPU-hours per million texts in native code |
| `tests/redteam.py`, v0.1 font | 100% on every decoder except the normaliser (0%) |
| Time split | see the table above |

`tests/redteam.py` and `tests/timesplit_eval.py` need Pillow, numpy and fontTools; the time split
scorer also needs `rapidocr_onnxruntime`.

## Layout

```
crates/uncapture-core/   the engine, a plain Rust library with no Tauri dependency
  src/social.rs          Social mode: lookalikes, joiners, bidi-reversed chunks
  src/font/              template parsing, cipher font builder, TrueType writer
  src/font/shards.rs     Shards: curve-exact cutting, planning, composite-glyph fonts
  src/font/woff.rs       TrueType to WOFF (zlib) for embeds
  src/mark.rs            Mark files and the Gate worker for "Your site"
  gate/gate-worker.js    the Cloudflare Worker template (filled in by mark.rs)
  src/web.rs             Web mode: encoding, snippet, CSS, standalone page
  src/reader.rs          the plain text button: sealing, and the script that opens it
  src/keys.rs            font keys (Crockford base32, SHA-256 derived families)
  src/document/          PDF and .docx readers, layout, protected PDF writer
  fonts/                 bundled template font (Liberation Sans) and its licence
src-tauri/               the desktop shell
  src/db.rs              SQLite store: settings, font keys, history (migrations via user_version)
  src/commands.rs        commands the UI calls; dialogs and clipboard run in Rust
  src/lib.rs             window setup, theme, drag and drop
crates/uncapture-wasm/   the engine for the browser demo (wasm-bindgen wrappers, same JSON as the commands)
ui/                      index.html, styles.css, app.js
site/                    the browser demo: browser.js (commands in the browser), worker.js, build.sh
assets/icon.svg          source for the app icons (cargo tauri icon assets/icon.svg -o src-tauri/icons)
```

## Where data lives

The database is `uncapture.db` in the app data folder, which Settings > About
shows (on Windows, `%APPDATA%\app.uncapture.desktop`). It holds settings, font
keys and, if history is on, your original texts and their obscured versions.
Clearing history also vacuums the file so deleted text doesn't linger.

## Limits, honestly

* This is a deterrent, not encryption. Measured on a sample text
  (`tests/redteam.py`): generic per-glyph lookup, which beat every v0.1 font
  completely despite its jittered outlines, recovers 4–12% from Shards
  (chance is about 7%), and 17–43% of Greek and Cyrillic (chance is about 5%); a decoder written specifically for Shards still recovers 79–90%;
  rendering the text and matching it recovers all of it. Social mode can be
  reversed by anyone who knows the tricks.
* The Gate stops crawlers that don't run JavaScript and makes the rest pay per
  page; a real browser driven by software can still pass it. Mark files rely on
  crawlers honouring them, except where the Gate enforces them.
* Generated fonts carry no hinting (as in v0.1), so small text can look a
  touch softer than the original font on Windows.
* Screen readers can't read obscured web text without the plain text button, and
  can't read protected PDFs. The button is checked against Chrome's accessibility
  tree, not with real screen readers.
* Time split is experimental: it makes text lighter, it flickers on 60 Hz screens, and merging a few screenshots undoes it (see above).
* Document mode carries text only: images, lines and highlighting are dropped,
  and scanned PDFs need selectable text. Bold and italic survive from Word
  files; PDFs are redrawn in the regular style.
* Scripts that need shaping or run right to left, combining marks, CJK, emoji and
  anything the template font lacks pass through
  unobscured in Web mode and are left out in Document mode; the app reports
  how many.

## Template fonts

The bundled template is **Liberation Sans** (GPL v2 with the font embedding
exception; see `crates/uncapture-core/fonts/LICENSE_LIBERATION.txt`). Generated
cipher fonts get their own `UnCapture…` names. You can choose any other
TrueType/OpenType font in Settings; fonts whose licence forbids embedding are
refused.
