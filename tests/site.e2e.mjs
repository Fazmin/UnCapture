// End-to-end test of the browser demo (site/), in headless Chrome or Edge.
//
// Build the demo first (site/build.sh), then:
//   node tests/site.e2e.mjs [site-dir]          default: target/site
// Set CHROME to the browser's path if it isn't found. Screenshots and the
// downloaded PDF go to target/site-e2e.
//
// It serves the site on localhost, drives the real page over the DevTools
// protocol and runs every mode: Social, Web (with time split and a font key),
// Document (a real PDF, then a damaged one, which must not break the engine),
// Your site, history, and a reload to check that settings and history persist.
import assert from "node:assert/strict";
import { spawn } from "node:child_process";
import { createServer } from "node:http";
import { existsSync, mkdirSync, readFileSync, readdirSync, rmSync, writeFileSync } from "node:fs";
import { extname, join, resolve } from "node:path";
import { tmpdir } from "node:os";

const SITE = resolve(process.argv[2] ?? join("target", "site"));
const OUT = resolve("target", "site-e2e");
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
if (!existsSync(join(SITE, "pkg"))) throw new Error(`Build the demo first (site/build.sh): ${SITE}/pkg is missing`);
rmSync(OUT, { recursive: true, force: true });
mkdirSync(join(OUT, "downloads"), { recursive: true });

const browserPath = [
  process.env.CHROME,
  "C:/Program Files/Google/Chrome/Application/chrome.exe",
  "C:/Program Files (x86)/Microsoft/Edge/Application/msedge.exe",
  "/Applications/Google Chrome.app/Contents/MacOS/Google Chrome",
  "/usr/bin/google-chrome",
  "/usr/bin/chromium",
].find((p) => p && existsSync(p));
if (!browserPath) throw new Error("No Chrome or Edge found. Set CHROME to its path.");

// ---------- static server ----------

const TYPES = { ".html": "text/html", ".js": "text/javascript", ".css": "text/css", ".wasm": "application/wasm", ".svg": "image/svg+xml", ".png": "image/png", ".txt": "text/plain" };
const server = createServer((req, res) => {
  const path = decodeURIComponent(new URL(req.url, "http://x").pathname);
  const file = join(SITE, path.endsWith("/") ? `${path}index.html` : path);
  if (!file.startsWith(SITE) || !existsSync(file)) return res.writeHead(404).end();
  res.writeHead(200, { "content-type": TYPES[extname(file)] ?? "application/octet-stream" }).end(readFileSync(file));
});
await new Promise((r) => server.listen(0, "127.0.0.1", r));
const URL_ = `http://127.0.0.1:${server.address().port}/`;

// ---------- browser ----------

const PORT = 9300 + Math.floor(Math.random() * 600);
const profile = join(tmpdir(), `uncapture-site-e2e-${PORT}`);
const browser = spawn(browserPath, [`--remote-debugging-port=${PORT}`, `--user-data-dir=${profile}`, "--headless=new", "--no-first-run", "--window-size=1440,900", "about:blank"], { stdio: "ignore" });

async function json(path, method = "GET") {
  for (let i = 0; i < 100; i++) {
    try {
      return await (await fetch(`http://127.0.0.1:${PORT}${path}`, { method })).json();
    } catch {
      await sleep(100);
    }
  }
  throw new Error("The browser didn't start");
}

function connect(wsUrl) {
  const ws = new WebSocket(wsUrl);
  let seq = 0;
  const pending = new Map();
  const handlers = [];
  ws.onmessage = ({ data }) => {
    const msg = JSON.parse(data);
    if (msg.id && pending.has(msg.id)) {
      const { resolve, reject } = pending.get(msg.id);
      pending.delete(msg.id);
      msg.error ? reject(new Error(msg.error.message)) : resolve(msg.result);
    } else if (msg.method) for (const h of handlers) h(msg);
  };
  return new Promise((ready) => {
    ws.onopen = () =>
      ready({
        send: (method, params = {}) =>
          new Promise((resolve, reject) => {
            const id = ++seq;
            pending.set(id, { resolve, reject });
            ws.send(JSON.stringify({ id, method, params }));
          }),
        on: (h) => handlers.push(h),
        close: () => ws.close(),
      });
  });
}

const version = await json("/json/version");
const top = await connect(version.webSocketDebuggerUrl);
await top.send("Browser.setDownloadBehavior", { behavior: "allow", downloadPath: join(OUT, "downloads") });
await top.send("Browser.grantPermissions", { origin: URL_.slice(0, -1), permissions: ["clipboardReadWrite", "clipboardSanitizedWrite"] });
const target = await json(`/json/new?about:blank`, "PUT");
const page = await connect(target.webSocketDebuggerUrl);

const problems = [];
page.on((m) => {
  if (m.method === "Runtime.exceptionThrown") problems.push(m.params.exceptionDetails.exception?.description ?? m.params.exceptionDetails.text);
  if (m.method === "Runtime.consoleAPICalled" && m.params.type === "error") problems.push(m.params.args.map((a) => a.value ?? a.description).join(" "));
});
await page.send("Runtime.enable");
await page.send("Page.enable");
await page.send("Emulation.setFocusEmulationEnabled", { enabled: true });
await page.send("Emulation.setDeviceMetricsOverride", { width: 1440, height: 900, deviceScaleFactor: 1, mobile: false });

async function js(expression, ms = 15000) {
  let timer;
  const late = new Promise((_, reject) => (timer = setTimeout(() => reject(new Error(`The page didn't answer within ${ms} ms: ${expression}`)), ms)));
  const r = await Promise.race([page.send("Runtime.evaluate", { expression, awaitPromise: true, returnByValue: true }), late]).finally(() => clearTimeout(timer));
  if (r.exceptionDetails) throw new Error(`${expression}\n→ ${r.exceptionDetails.exception?.description ?? r.exceptionDetails.text}`);
  return r.result.value;
}

async function until(expression, what, ms = 30000) {
  const end = Date.now() + ms;
  while (Date.now() < end) {
    if (await js(expression).catch(() => false)) return;
    await sleep(100);
  }
  throw new Error(`Timed out waiting for ${what}`);
}

async function shot(name) {
  const { data } = await page.send("Page.captureScreenshot", { format: "png" });
  writeFileSync(join(OUT, `${name}.png`), Buffer.from(data, "base64"));
}

const toasts = () => js(`[...document.querySelectorAll(".toast")].map(t => (t.classList.contains("error") ? "ERROR: " : "") + t.textContent)`);
const type = (id, text) => js(`(() => { const el = document.getElementById(${JSON.stringify(id)}); el.value = ${JSON.stringify(text)}; el.dispatchEvent(new Event("input", { bubbles: true })); })()`);
const click = (selector) => js(`document.querySelector(${JSON.stringify(selector)}).click()`);
const view = (name) => click(`.nav[data-view="${name}"]`);

/** A real mouse click: file pickers only open with user activation, which el.click() lacks. */
async function mouseClick(selector) {
  const { x, y } = await js(`(() => { const r = document.querySelector(${JSON.stringify(selector)}).getBoundingClientRect(); return { x: r.x + r.width / 2, y: r.y + r.height / 2 }; })()`);
  for (const type of ["mousePressed", "mouseReleased"]) await page.send("Input.dispatchMouseEvent", { type, x, y, button: "left", clickCount: 1 });
}

let chooserWaiter = null;
page.on((m) => m.method === "Page.fileChooserOpened" && chooserWaiter?.(m.params));

async function chooseFile(path, trigger) {
  await page.send("Page.setInterceptFileChooserDialog", { enabled: true });
  const opened = new Promise((resolve, reject) => {
    chooserWaiter = resolve;
    setTimeout(() => reject(new Error("The file chooser didn't open")), 10000);
  });
  await mouseClick(trigger);
  const { backendNodeId } = await opened;
  await page.send("DOM.setFileInputFiles", { files: [path], backendNodeId });
}

let step = 0;
async function check(name, fn) {
  step++;
  await fn();
  console.log(`ok ${step} - ${name}`);
}

try {
  // A real PDF with selectable text, printed by the browser itself.
  const sample = join(OUT, "sample.pdf");
  await page.send("Page.navigate", { url: `data:text/html,<h1>Field notes</h1><p>${"The quick brown fox jumps over the lazy dog. ".repeat(12)}</p>` });
  await sleep(500);
  writeFileSync(sample, Buffer.from((await page.send("Page.printToPDF")).data, "base64"));
  const broken = join(OUT, "broken.pdf");
  writeFileSync(broken, "%PDF-1.7\n1 0 obj << /Type /Catalog /Pages 2 0 R >> endobj\nxref\n0 9999999\ntrailer << /Root 1 0 R /Size 3 >>\n%%EOF");

  await check("the page starts with the engine loaded", async () => {
    await page.send("Page.navigate", { url: URL_ });
    await until(`document.getElementById("about-text")?.textContent.includes("browser demo")`, "start-up");
    assert.match(await js(`document.querySelector(".local-note").textContent`), /Browser demo/);
  });

  await check("every info button explains its field", async () => {
    let seen = 0;
    for (const name of ["social", "web", "document", "site", "history", "keys", "settings"]) {
      await view(name);
      // Recent stays hidden until there is history; its button is checked further down.
      const shown = `[...document.querySelectorAll("#view-${name} .info")].filter((b) => b.offsetParent)`;
      const count = await js(`${shown}.length`);
      assert.ok(count > 0, `${name} has info buttons`);
      for (let i = 0; i < count; i++) {
        await js(`${shown}[${i}].setAttribute("data-probe", "")`);
        await mouseClick("[data-probe]");
        const pop = await js(`(() => {
          const b = document.querySelector("[data-probe]"), p = document.getElementById("info-pop"), r = p.getBoundingClientRect();
          return { open: !p.hidden, text: p.textContent, want: b.dataset.info, expanded: b.getAttribute("aria-expanded"), label: b.getAttribute("aria-label"),
                   inside: r.left >= 0 && r.top >= 0 && r.right <= innerWidth && r.bottom <= innerHeight };
        })()`);
        assert.ok(pop.open && pop.text === pop.want && pop.text.length > 20, `${name} #${i}: ${JSON.stringify(pop)}`);
        assert.equal(pop.expanded, "true");
        assert.match(pop.label, /^About /);
        assert.ok(pop.inside, `${name} #${i} pop-up stays on screen`);
        if (name === "social" && i === 1) await shot("0-info-social");
        if (name === "site" && i === 3) await shot("0-info-site");
        await page.send("Input.dispatchKeyEvent", { type: "keyDown", key: "Escape", code: "Escape", windowsVirtualKeyCode: 27 });
        await page.send("Input.dispatchKeyEvent", { type: "keyUp", key: "Escape", code: "Escape", windowsVirtualKeyCode: 27 });
        assert.ok(await js(`document.getElementById("info-pop").hidden && document.activeElement === document.querySelector("[data-probe]")`), `${name} #${i}: Escape closes it`);
        await js(`document.querySelector("[data-probe]").removeAttribute("data-probe")`);
        seen++;
      }
    }
    // A click on a switch's info button must not flip the switch.
    await view("document");
    const before = await js(`document.getElementById("doc-rights").checked`);
    await mouseClick("#view-document .with-info .info");
    assert.equal(await js(`document.getElementById("doc-rights").checked`), before);
    await mouseClick("#view-document .pane-head");
    assert.ok(await js(`document.getElementById("info-pop").hidden`), "a click elsewhere closes it");
    assert.ok(seen >= 30, `${seen} info buttons`);
  });

  const post = "Writing this by hand, for people. Scrapers get nothing useful.";
  await check("Social post scrambles copied text", async () => {
    await view("social");
    await type("social-input", post);
    await click("#social-go");
    await until(`!document.getElementById("social-copy").disabled`, "the social result");
    await sleep(800);
    const scraped = await js(`document.getElementById("social-lens").textContent`);
    assert.notEqual(scraped, post);
    assert.match(await js(`document.getElementById("social-line").textContent`), /scrambled underneath/);
    const shown = await toasts();
    assert.ok(shown.some((t) => t.startsWith("Copied")), `copied to the clipboard: ${JSON.stringify(shown)}`);
    await shot("1-social");
  });

  await check("Web page makes a font and embed code", async () => {
    await view("web");
    await type("web-input", "A paragraph for my blog that people can read and scrapers can't.");
    await click("#web-go");
    await until(`!document.getElementById("web-outputs").hidden`, "the web result");
    assert.match(await js(`document.getElementById("web-codes").textContent`), /^U\+[EF][0-9A-F]{3}/);
    assert.ok(await js(`document.fonts.check('16px "' + document.getElementById("web-reader").style.fontFamily.split('"')[1] + '"')`), "preview font loaded");
    await sleep(800);
    await shot("2-web");
  });

  await check("Copy buttons sit with the preview and copy the result", async () => {
    const clip = () => js(`navigator.clipboard.readText()`);
    await js(`navigator.clipboard.writeText("something else")`);
    await click("#web-copy");
    await until(`navigator.clipboard.readText().then((t) => t.includes("@font-face"))`, "the embed code on the clipboard");
    await view("social");
    await mouseClick("#social-copy");
    await until(`navigator.clipboard.readText().then((t) => t === document.getElementById("social-reader").textContent)`, "the post on the clipboard");
    assert.notEqual(await clip(), post, "the obscured text, not the original");
  });

  await check("the scraper panel follows the theme", async () => {
    const lightness = () => js(`(() => { const [r, g, b] = getComputedStyle(document.querySelector("#view-social .lens")).backgroundColor.match(/\\d+/g).map(Number); return (r + g + b) / 3; })()`);
    const before = await js(`document.documentElement.dataset.theme`);
    await click('[data-theme-choice="light"]');
    assert.ok((await lightness()) > 200, "light in the light theme");
    await shot("1b-social-light");
    await click('[data-theme-choice="dark"]');
    assert.ok((await lightness()) < 60, "dark in the dark theme");
    await click(`[data-theme-choice="${before}"]`);
  });

  await check("Recent brings back earlier work", async () => {
    const result = await js(`document.getElementById("social-reader").textContent`);
    const scraped = await js(`document.getElementById("social-lens").textContent`);
    await type("social-input", "A second post.");
    await click("#social-go");
    await until(`document.querySelectorAll("#social-recent-list li").length === 2`, "two recent posts");
    await mouseClick("#social-recent .info");
    assert.match(await js(`document.getElementById("info-pop").textContent`), /^The last few texts/);
    await click("#social-recent-list li:nth-child(2) button");
    await until(`document.getElementById("social-input").value === ${JSON.stringify(post)}`, "the earlier words");
    await sleep(800);
    assert.equal(await js(`document.getElementById("social-reader").textContent`), result, "the same result");
    assert.equal(await js(`document.getElementById("social-lens").textContent`), scraped, "the same scraper view");
    await view("web");
    await until(`document.querySelectorAll("#web-recent-list li").length === 1`, "web texts only");
    await type("web-input", "");
    await click("#web-recent-list button");
    await until(`document.getElementById("web-input").value.startsWith("A paragraph")`, "the web words");
    await view("social");
  });

  await check("Social post output pasted into Web page is restored first", async () => {
    // Social copies its result to the clipboard, so this is an easy mistake.
    const pasted = await js(`document.getElementById("social-reader").textContent`);
    await type("web-input", `THE CASE AGAINST\n${pasted}`);
    await click("#web-go");
    await until(`document.getElementById("web-line").textContent.includes("already been scrambled by Social post")`, "the restore note");
    const codes = await js(`document.getElementById("web-codes").textContent`);
    assert.ok(codes.split(" ").every((c) => c === "…" || /^U\+[EF][0-9A-F]{3}$/.test(c)), `only private-use codes: ${codes.slice(0, 80)}`);
    assert.doesNotMatch(await js(`document.getElementById("web-line").textContent`), /aren't in the font/);
    await sleep(800);
    await shot("2b-web-from-social");
  });

  await check("Greek and Cyrillic text is protected too", async () => {
    await view("web");
    await type("web-input", "Кожен вечір доглядач маяка писав. Ο φαροφύλακας έγραφε.");
    await click("#web-go");
    await until(`document.getElementById("web-line").textContent.startsWith("48 characters")`, "the Cyrillic and Greek result");
    assert.doesNotMatch(await js(`document.getElementById("web-lens").textContent`), /[\u0370-\u052F]/);
    assert.doesNotMatch(await js(`document.getElementById("web-line").textContent`), /in the font/);
    await sleep(800);
    await shot("2c-web-cyrillic");
  });

  await check("the plain text button is opt-in, uses your wording and is kept in history", async () => {
    const clip = () => js(`navigator.clipboard.readText()`);
    assert.equal(await js(`document.getElementById("web-reader-on").checked`), false);
    assert.doesNotMatch(await clip(), /data-uncapture/);
    await type("reader-label", "Читати як текст");
    await click("#web-reader-on");
    await until(`JSON.parse(localStorage.getItem("uncapture.settings")).reader_label === "Читати як текст"`, "the wording to save");
    await click("#web-go");
    await until(`navigator.clipboard.readText().then((t) => t.includes(">Читати як текст</button>"))`, "the button in the embed code");
    assert.doesNotMatch(await clip(), /доглядач/, "the words aren't in the embed");
    await js(`navigator.clipboard.writeText("something else")`);
    await click("#web-recent-list button");
    await sleep(500);
    await click("#web-copy");
    await until(`navigator.clipboard.readText().then((t) => t.includes(">Читати як текст</button>"))`, "the button after reopening");
    await js(`document.getElementById("web-reader-on").scrollIntoView({ block: "center" })`);
    await shot("2d-plain-text-button");
    await click("#web-reader-on");
  });

  await check("Time split shows three frames", async () => {
    await click("#web-split");
    await click("#web-go");
    await until(`document.getElementById("web-reader").children.length === 3`, "three frames");
    await click("#web-split");
  });

  await check("a font key is created and used", async () => {
    await view("keys");
    await type("key-new-label", "Blog");
    await js(`document.getElementById("key-new").requestSubmit()`);
    await until(`document.querySelectorAll("#key-list li").length === 1`, "the new key");
    await view("web");
    assert.match(await js(`document.getElementById("web-key-status").textContent`), /Using font key “Blog”/);
    await click("#web-go");
    await until(`document.getElementById("web-codes").textContent.length > 0`, "keyed result");
  });

  await check("Document protects a PDF and downloads it", async () => {
    await view("document");
    await chooseFile(sample, "#doc-drop");
    await until(`!document.getElementById("doc-result").hidden`, "the protected PDF", 60000);
    assert.match(await js(`document.getElementById("doc-line").textContent`), /redrawn from sample\.pdf/);
    assert.equal(await js(`document.getElementById("doc-reveal").textContent`), "Download again");
    for (let i = 0; i < 50 && !readdirSync(join(OUT, "downloads")).includes("sample (protected).pdf"); i++) await sleep(100);
    const pdf = readFileSync(join(OUT, "downloads", "sample (protected).pdf"));
    assert.equal(pdf.subarray(0, 5).toString(), "%PDF-");
    await shot("3-document");
  });

  await check("a damaged PDF shows an error and the engine keeps working", async () => {
    await click("#doc-again");
    await chooseFile(broken, "#doc-drop");
    await until(`!document.getElementById("doc-drop").hidden && document.getElementById("doc-busy").hidden`, "the error", 60000);
    await until(`[...document.querySelectorAll(".toast.error")].some(t => /broken\\.pdf|PDF/.test(t.textContent))`, "an error toast");
    await view("social");
    await type("social-input", "Still working after that?");
    await click("#social-go");
    // The reader shows the new result; the stored text differs but displays the same words.
    await until(`document.getElementById("social-lens").textContent.length > 0 && !/ 5d characters/.test(document.getElementById("social-line").textContent)`, "social after the error");
  });

  await check("Your site makes the Mark files and the Gate", async () => {
    await view("site");
    await js(`document.getElementById("site-url").value = "https://example.com"; document.getElementById("site-holder").value = "Example Writer"`);
    await js(`document.getElementById("site-form").requestSubmit()`);
    await until(`document.querySelectorAll("#site-files .site-file").length > 3`, "site files");
    assert.ok(await js(`[...document.querySelectorAll(".file-name")].some(n => n.textContent === "robots.txt")`));
  });

  await check("history lists every run and rebuilds a web entry", async () => {
    await view("history");
    await until(`document.querySelectorAll("#history-list li").length >= 5`, "history entries");
    await js(`[...document.querySelectorAll(".history-item")].find(b => b.textContent.includes("A paragraph for my blog")).click()`);
    await until(`[...document.querySelectorAll("#history-detail button")].some(b => b.textContent === "Copy embed code")`, "the web entry");
    await shot("4-history");
  });

  await check("settings, keys and history survive a reload", async () => {
    await view("settings");
    await click('[data-text-step="1"]');
    // Drafts save 700 ms after typing stops, as in the desktop app.
    await until(`JSON.parse(localStorage.getItem("uncapture.settings")).draft_social === "Still working after that?"`, "the draft to save");
    await page.send("Page.reload");
    await until(`document.getElementById("about-text")?.textContent.includes("browser demo")`, "start-up after reload");
    assert.equal(await js(`document.querySelector("[data-text-reset]").textContent`), "110%");
    assert.equal(await js(`document.getElementById("view-settings").hidden`), false);
    assert.equal(await js(`document.getElementById("social-input").value`), "Still working after that?");
    await view("history");
    await until(`document.querySelectorAll("#history-list li").length >= 5`, "history after reload");
    await view("keys");
    assert.equal(await js(`document.querySelectorAll("#key-list li").length`), 1);
  });

  await check("Clear empties Recent and History, after asking", async () => {
    await view("social");
    await until(`!document.getElementById("social-recent").hidden`, "recent posts after the reload");
    await click("#view-social [data-clear-history]");
    await click('#confirm button[value="cancel"]');
    await sleep(200);
    assert.equal(await js(`document.getElementById("social-recent").hidden`), false, "Cancel keeps it");
    await click("#view-social [data-clear-history]");
    await click("#confirm-ok");
    await until(`document.getElementById("social-recent").hidden && document.getElementById("web-recent").hidden`, "Recent to empty");
    await view("history");
    await until(`document.querySelectorAll("#history-list li").length === 0`, "History to empty");
  });

  const unexpected = problems.filter((p) => !/unreachable|RuntimeError/.test(p));
  assert.deepEqual(unexpected, [], "no errors in the page");
  console.log(`\nAll ${step} checks passed. Screenshots: ${OUT}`);
} finally {
  page.close();
  top.close();
  browser.kill();
  server.close();
  await sleep(300);
  try {
    rmSync(profile, { recursive: true, force: true, maxRetries: 5, retryDelay: 200 });
  } catch {
    // The browser can hold a file for a moment; that mustn't hide a failed check.
  }
}
