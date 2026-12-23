# Contributing to UnCapture

Thanks for wanting to help. UnCapture is still a work in progress, so there's plenty to do. This page covers the ground rules, how to get set up, and what to check before you send a change.

New here? Read the [README](README.md) to see what the app does, then [DEVELOPERS.md](DEVELOPERS.md) for how it works under the hood. For anything bigger than a small fix, check with the maintainer, Fazmin Nizam, before you start, so you don't build something that clashes with work already under way.

## Ground rules

These shape every decision in the project, so please keep to them:

1. **Everything stays on the user's computer.** No network calls, analytics, accounts or uploads. The Gate runs on the user's own Cloudflare account; the app only writes its code.
2. **Be honest about limits.** If a protection can be beaten, the app and the docs say so. A new or changed protection needs measured results (see [Tests](#tests)), not just a claim that it works.
3. **Readers come first.** Anything that makes protected text harder to read, slower to load or worse for accessibility is opt-in and clearly explained in the app.
4. **Experimental means off by default.** New techniques start switched off and are labelled "Experimental" in the app and the README until they've proved themselves.
5. **No hidden text.** Notices meant for machines are either visible (the rights line) or standard machine-readable files (Mark). Don't hide instructions in pages or files.
6. **Plain words.** Interface text and error messages are short, plain sentences. Commands return errors the interface can show as they are.

## Getting set up

You'll need Rust (stable; on Windows, the MSVC toolchain), the [Tauri prerequisites](https://tauri.app/start/prerequisites/) for your system, and the Tauri CLI:

```sh
cargo install tauri-cli --version "^2"
cargo tauri dev      # run the app; edits to ui/ reload straight away
```

Some tests also need Node.js 22 and Python 3 with Pillow, numpy and fontTools. The time split tests need `rapidocr_onnxruntime` as well.

## Where changes go

- **The engine** (`crates/uncapture-core`) does all the obscuring: Social, Web, Document, Your site, and font building. It doesn't depend on Tauri, and it should stay that way.
- **The desktop app** (`src-tauri`) holds the commands the interface calls, plus settings and history:
  - A new setting needs a validator in `valid_setting` (`commands.rs`) and a default in `Db::settings` (`db.rs`).
  - Database schema changes go through the numbered migrations in `db.rs`.
- **The interface** (`ui/`) is plain HTML, CSS and JavaScript, with no build step and no frameworks. The page has no file system access: dialogs, saving and the clipboard go through Rust commands.

## Tests

Always run `cargo test`. Depending on what you've changed, also run:

| If you changed... | Run |
|---|---|
| The Gate or the Mark files (`mark.rs`, `gate/`) | `node --test tests/gate.test.mjs` |
| Fonts, shards or how text is drawn | `node tests/render-check.mjs` |
| How text is obscured | `cargo run --release -p uncapture-core --example samples -- tests/sample.txt target/redteam`, then `python tests/redteam.py target/redteam`. Include the before and after numbers with your change. |
| The plain text button (`reader.rs`) | `node tests/reader-check.mjs` |
| Time split | `node tests/timesplit-check.mjs` (and `--dark`), then `python tests/timesplit_eval.py target/timesplit` |
| The interface or the commands | `node tests/app.e2e.mjs`. See the top of that file for building the isolated test copy, so you never touch your real data. |

Add tests for new behaviour, and make sure the build has no new warnings.

## Style

- Follow the style of the code around you. There's no formatter config yet, so please don't reformat whole files: it hides the real change.
- Comments explain *why*, not *what*.
- In the interface, keep to its look: square corners, thin lines rather than cards and shadows, and one accent colour for what's selected or switched on. Size text, spacing and controls in `rem` so the text size setting scales them; keep `px` for hairlines, outlines and similar fine details.
- Keep dependencies few. Ask before adding a new crate or package, especially anything that could reach the network.
- Update the docs with your change: the [README](README.md) in plain words for anything users will notice, and [DEVELOPERS.md](DEVELOPERS.md) for technical details and new test results.

## Sending a change

Keep each change small and focused on one thing. Say what it does and why, and include your test results. If it affects how well text is protected, include the red-team numbers from before and after.

## Reporting bugs

Tell us:
- what you did
- what you expected to happen
- what actually happened
- the app version (Settings, About)
- your operating system

A sample text helps, but please don't send private writing; a made-up paragraph that shows the problem is perfect.

If you find a cheap way to recover protected text, or a way past the Gate, report it privately to the maintainer rather than in public, so it can be fixed first.

## Licence

UnCapture is licensed under the [Apache License 2.0](LICENSE). By contributing, you agree that your contributions are licensed under the same terms, as described in section 5 of the License.

Only contribute code, fonts or other material you have the right to share. Anything from a third party needs a compatible licence and an entry in [NOTICE](NOTICE).
