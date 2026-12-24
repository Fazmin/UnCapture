# UnCapture

**McMaster University, Faculty of Engineering**

UnCapture is for writers, bloggers and site owners who want their work read, not harvested. It scrambles the text underneath your posts, web pages and documents while keeping it looking the same to readers. It also brings together other ways of limiting harvesting: opt-out notices that tell AI crawlers not to use your work, and a gatekeeper for your website that turns known AI crawlers away.

![One sentence three ways: as your reader sees it, as it copies from a social post (jumbled letters), and as it copies from a web page or document (empty boxes)](assets/uncapture-compare.svg)

Everything runs on your own computer. There are no accounts, nothing is uploaded, and the app doesn't connect to the internet.

> **Heads up: this is a work in progress.** It's not finished, so you'll probably hit a bug or two. Some features are experimental and are marked that way below. Feedback is very welcome.

## Try it in your browser

You can try UnCapture without installing anything at **[fazmin.github.io/UnCapture](https://fazmin.github.io/UnCapture/)**. It's the same app and the same engine, compiled to run in your browser. Your text and files stay in the browser tab and are never uploaded. Settings, font keys and history are kept in your browser's local storage.

## Download

Published installers are available on [GitHub Releases](https://github.com/Fazmin/uncapture/releases). Use the `.dmg` for macOS (Apple Silicon or Intel) or the `-setup.exe` for Windows x64.

![UnCapture’s Web page view showing the original text, the readable preview, and the character codes a scraper copies](assets/uncapture-web.webp)

---

## The main tools

### Social post
For LinkedIn, Substack, Facebook, email, and anywhere else that only keeps plain text.

Paste your post and UnCapture mixes in three tricks, which you can switch on or off:
- **Lookalike letters.** Some letters are swapped for identical-looking letters from other alphabets, like the Russian "а" in place of the English "a".
- **Invisible characters.** Characters that take up no space go between letters, so copied words fall apart.
- **Backwards chunks.** Short runs of letters are stored back to front, with an instruction that makes your screen flip them the right way round.

The post looks the same, but copied text comes out jumbled. This is the lightest protection in the app: anyone who knows the tricks can undo them, so treat it as a speed bump.

![Social post view showing three scrambling options and what readers and scrapers see](assets/uncapture-social.webp)

### Web page
For sites where you can paste HTML, such as WordPress, Squarespace, Webflow or Ghost.

UnCapture makes a font just for your text. Every letter is cut into two or three meaningless pieces, like a jigsaw, and the pieces are drawn on top of each other so you see the whole letter. A scraper copying the page only gets codes for the pieces. Each time a letter appears it's cut differently, so the same code never means the same letter.

You get embed code to paste into an HTML block, with the font included. You can also copy just the text, get the CSS and font file to host yourself, or save a complete web page. Site editors often show the embed as boxes or code, so preview the page to check it.

#### Languages
Web page and Document protect accented Latin, Greek and Cyrillic (Ukrainian, Russian, Bulgarian, Serbian and others). If you pick your own template font in Settings, UnCapture also protects Vietnamese, Armenian and Georgian when that font includes them. Font keys cover Western European letters only.

#### Plain text button *(experimental)*
Protected text is unreadable to screen readers, translators and dyslexia fonts. This option, off by default, puts a **Read as plain text** button above your text that swaps in the real words. You can change its wording in Settings, for example to match the language of your site.

Things to know before you use it:
- It makes copying easier for a scraper that tries. Your words sit in the page encrypted, and opening them takes about a second of computing. Tools that only download pages or decode fonts still get nothing, but one that presses the button gets the exact text.
- It needs JavaScript and an https address. If either is missing, the button stays hidden and the page works as it does without it.

#### Time split *(experimental)*
An extra option for Web page, off by default. It's aimed at screenshots rather than copied text.

The letter pieces take turns on screen, switching every time the screen refreshes. Your eyes blend them into whole letters, but a single screenshot only catches some of the pieces.

Things to know before you use it:
- Text looks lighter. On a white page it's too faint to read comfortably; on a dark page it reads fine.
- It can flicker on normal 60 Hz screens. It only looks steady on 120 Hz or faster screens. Flicker can be uncomfortable and could affect people who are sensitive to flashing light.
- Taking a few screenshots and combining them gets the text back.
- It needs JavaScript on the page and doesn't work with a font key. If a reader's browser blocks scripts or asks for reduced motion, the text simply shows normally.

Use **Freeze a frame** in the preview to see what one screenshot would capture.

### Document
For screenplays, manuscripts and reports, as a PDF or Word file.

UnCapture rebuilds your file as a new PDF that uses the same jigsaw fonts. The page looks the same, but copying or extracting the text gives you nonsense. It can add a small line at the bottom of each page saying text and data mining rights are reserved, and it writes the same notice into the file's metadata.

There are two optional extras: invisible decoy words, and drawing the letters in a random order. They're older tricks that are easy to undo, so they're off by default.

Limits: only the text carries over, so images, lines and highlighting are dropped. Scanned PDFs need selectable text first. Bold and italic survive from Word files; PDFs come back in regular style.

### Your site
For your own website. This doesn't scramble anything. It controls who gets in.

- **Opt-out files.** UnCapture writes the standard files that tell AI crawlers not to use your content: robots.txt rules, a TDMRep file, head tags, a licence file and headers. These matter legally, especially in the EU, but they only work if a crawler chooses to respect them.
- **The Gate.** A small program that runs on Cloudflare in front of your site:
  - It turns away known AI crawlers.
  - It lets real search engines in after checking they're genuine.
  - It shows link-preview bots only the page title and summary.
  - It gives everyone else a quick one-second browser check.

  Readers and search engines see your normal site. It needs your domain to run through Cloudflare, and a real browser driven by software can still get past it.

![Your site view in dark mode showing crawler settings and generated robots.txt and TDMRep files for example.com](assets/uncapture-site.webp)

---

## Other bits

- **Font keys.** Normally every web text gets a brand-new font. A font key rebuilds the same font every time, so your site can host one font file for many texts. Treat the key like a password: anyone who has it can decode those texts. It isn't available with time split.
- **History.** UnCapture keeps a copy of what you've protected so you can copy it again or edit it later. Your last few texts also appear under Recent on the Social post and Web page screens: choose one to bring it back. Clear it any time from there or from the History screen, or turn it off in Settings.
- **Settings.** Change the rights line wording, pick a different font to build from (fonts whose licence forbids embedding are refused), and switch between light and dark themes.
- **Text size.** Make everything on screen bigger or smaller with the A buttons at the bottom of the sidebar, or with Ctrl + and Ctrl −. Ctrl 0 goes back to 100%. The app remembers your choice.

---

## How well it works

We tested this on a sample text of 848 characters, trying the kinds of tools someone might use to pull the text back out.

**Web page and Document protection**

| What tried to read the text | How much it got back | Our older version |
|---|---|---|
| Copy and paste, or a basic scraper | None, only meaningless symbols | None |
| A general tool for decoding custom fonts | 4–12%, about the same as guessing | 100% |
| A decoder built specifically to beat UnCapture | 82–90% | 100% |
| A screenshot read by text recognition (OCR) | Nearly all of it | All of it |

**Time split (experimental), one screenshot**

| What tried to read the text | Without time split | With time split |
|---|---|---|
| Text recognition (OCR) | 94% | 13% |
| A small AI model that reads images (run locally) | 99% | 13–23% |
| A few screenshots combined, then OCR | 94% | 94% |

Readability with time split: fine on a dark page, too faint on a white one.

Greek and Cyrillic are a little weaker: the general font decoder got back 17–43% (25% on average) of a 375-character sample, where guessing gets about 5%. The other results were similar. The two decoder rows are the range over 12 fonts.

With the plain text button on, anything that presses the button gets all of the text.

What this means: UnCapture stops the cheap, general-purpose tools that bulk scrapers rely on. It doesn't stop someone who builds a tool specifically against it, and it doesn't stop screenshots unless you use time split, which has its own trade-offs. We didn't test Social post mode, and we didn't test the big commercial AI models.

All of the app's automated checks pass: 64 engine tests, 5 database tests, 5 Gate tests, and 12 end-to-end steps run in the real app (22 December 2026).

---

## What it can't do

We'd rather say this up front:
- **Screenshots and OCR still work.** If people can read it on screen, a screenshot plus text recognition can too. Time split is our first attempt at this, and it's experimental.
- **Screen readers can't read protected text on their own.** On web pages, the plain text button gives those readers a way in, at some cost in protection. It has been tested with the browser's accessibility information, not yet with people who use screen readers. Protected PDFs have no equivalent yet.
- **Determined attackers can get through.** UnCapture stops the cheap, general-purpose tools. Someone who builds a tool specifically against it can still recover a lot of the text.
- **Emoji and some scripts** (such as Chinese, Japanese, Arabic, Hebrew and Hindi) aren't protected. On web pages they stay readable to scrapers, and in documents they're left out. The app tells you how many characters were affected.

---

## Work in progress

- **Experimental:** Time split and the plain text button.
- **Still being worked on:** making protected PDFs work with screen readers, protecting more scripts, and handling AI tools that read screenshots.
- **Expect rough edges:** things may break or change between builds.

## Where your data lives

Settings, font keys and history (if it's on) are stored on your computer: in `%APPDATA%\app.uncapture.desktop` on Windows and `~/Library/Application Support/app.uncapture.desktop` on macOS. The About section in Settings shows the exact folder. Clearing history really deletes it.

## Feedback

If something breaks, looks wrong, or you have ideas, please let us know. That's exactly what this test build is for.

---

## For developers

UnCapture is built in Rust with [Tauri 2](https://tauri.app). The interface is plain HTML, CSS and JavaScript with no build step. All the scrambling happens in a Rust library, `crates/uncapture-core`, which doesn't depend on Tauri.

You'll need Rust, the [Tauri prerequisites](https://tauri.app/start/prerequisites/) for your system, and the Tauri CLI (`cargo install tauri-cli --version "^2"`). Then, from this folder:

```sh
cargo tauri dev      # run the app, reloading the ui/ folder as you edit
cargo tauri build    # release build plus installers in target/release/bundle
cargo test           # engine and database tests
```

Where things are:

```
crates/uncapture-core/   the engine: Social, Web, Document and Your site modes, font building
src-tauri/               the desktop app: commands, local database, window
ui/                      the interface: index.html, styles.css, app.js
tests/                   browser, app and red-team tests
```

[DEVELOPERS.md](DEVELOPERS.md) has everything else: how each mode works under the hood, every test and measurement script with its latest results, the full code layout, and known limits.

Want to help? See [CONTRIBUTING.md](CONTRIBUTING.md) for the ground rules, which tests to run, and how to send a change.

---

## Citation

If you use UnCapture in research, writing or another project, please cite it. GitHub's **Cite this repository** button (in the sidebar) gives you APA and BibTeX versions from [CITATION.cff](CITATION.cff), or you can copy this:

```bibtex
@software{nizam_uncapture_2026,
  author  = {Nizam, Fazmin},
  title   = {UnCapture},
  version = {0.1.13},
  year    = {2026},
  url     = {https://github.com/Fazmin/UnCapture},
  license = {Apache-2.0}
}
```

> Nizam, F. (2026). *UnCapture* (Version 0.1.13) [Computer software]. https://github.com/Fazmin/UnCapture

---

## Licence

UnCapture is licensed under the [Apache License 2.0](LICENSE). Copyright 2026 Fazmin Nizam.

The bundled Liberation Sans font isn't covered by that licence. It comes from Red Hat under its own licence (GPL v2 with font exceptions), which is included with the app. See [NOTICE](NOTICE) for the details.
