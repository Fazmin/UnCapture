# UnCapture

**McMaster University, Faculty of Engineering**

UnCapture is for writers, bloggers and site owners who want their work read, not harvested. It scrambles the text underneath your posts, web pages and documents while keeping it looking the same to readers. It also brings together other ways of limiting harvesting: opt-out notices that tell AI crawlers not to use your work, and a gatekeeper for your website that turns known AI crawlers away.

![One sentence three ways: as your reader sees it, as it copies from a social post (jumbled letters), and as it copies from a web page or document (empty boxes)](assets/uncapture-compare.svg)

> **Work in progress.** Expect bugs. Features marked *experimental* may change.

## Get it

- **In your browser:** [fazmin.github.io/UnCapture](https://fazmin.github.io/UnCapture/), with nothing to install. Your text and files stay in the tab.
- **Desktop:** [GitHub Releases](https://github.com/Fazmin/uncapture/releases) has a `.dmg` for macOS (Apple Silicon or Intel) and a `-setup.exe` for Windows x64.

![UnCapture’s Web page view showing the original text, the readable preview, and the character codes a scraper copies](assets/uncapture-web.webp)

## The main tools

| Tool | For | What it does |
|---|---|---|
| **Social post** | LinkedIn, Substack, Facebook, email and other plain text | Mixes in lookalike letters, invisible characters and backwards chunks. The lightest protection: treat it as a speed bump. |
| **Web page** | WordPress, Squarespace, Webflow, Ghost and other sites that accept HTML | Makes a one-off font that draws each letter from meaningless pieces, and gives you embed code, font files or a whole page. |
| **Document** | Screenplays, manuscripts and reports (PDF or Word) | Rebuilds your file as a protected PDF. Only text carries over: images, lines and highlighting are dropped, and scans need selectable text first. |
| **Your site** | Your own website | Writes opt-out files for AI crawlers and sets up the Gate, which runs on Cloudflare and turns known AI crawlers away. It doesn't scramble anything. |

Two *experimental* extras for Web page, both off by default:

- **Plain text button.** Lets screen readers and translators get the real words. A scraper that presses it gets them too.
- **Time split.** Makes a single screenshot much harder to read. It can flicker on 60 Hz screens, which may affect people sensitive to flashing light, and is too faint to read comfortably on white pages.

UnCapture also has font keys (reuse one font across texts), a local history, light and dark themes, and adjustable text size.

## How well it works

On an 848-character sample, using Web page and Document protection:

| What tried to read the text | How much it got back |
|---|---|
| Copy and paste, or a basic scraper | None |
| A general tool for decoding custom fonts | 4–12%, about the same as guessing |
| A decoder built specifically to beat UnCapture | 82–90% |
| A screenshot read by text recognition (OCR) | Nearly all of it |

With time split, OCR on one screenshot fell from 94% to 13%, but combining a few screenshots got 94% again. Social post mode and the big commercial AI models weren't tested. [DEVELOPERS.md](DEVELOPERS.md) has the full results.

## What it can't do

- **Stop screenshots.** If people can read it, text recognition can too.
- **Stop a determined attacker.** It's built to defeat cheap, general-purpose scraping tools.
- **Work with screen readers on its own.** The plain text button helps on web pages; protected PDFs have no equivalent yet.
- **Protect every script.** Emoji, Chinese, Japanese, Arabic, Hebrew, Hindi and some others aren't covered. They stay readable on web pages and are left out of documents, and the app tells you how many.

## Privacy

Everything runs on your own computer, with no accounts and no uploads. Settings, font keys and history are stored locally (in your browser's storage for the web version), and you can clear history or turn it off.

## For developers

Built in Rust with [Tauri 2](https://tauri.app). See [DEVELOPERS.md](DEVELOPERS.md) to build and test it, and [CONTRIBUTING.md](CONTRIBUTING.md) to send a change. Feedback and bug reports are very welcome.

## Citation

Use GitHub's **Cite this repository** button ([CITATION.cff](CITATION.cff)), or copy this:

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

## Licence

UnCapture is licensed under the [Apache License 2.0](LICENSE). Copyright 2026 Fazmin Nizam.

The bundled Liberation Sans font isn't covered by that licence. It comes from Red Hat under its own licence (GPL v2 with font exceptions), which is included with the app. See [NOTICE](NOTICE) for the details.
