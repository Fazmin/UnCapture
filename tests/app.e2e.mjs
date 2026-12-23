// End-to-end test of the desktop app (Windows, WebView2).
//
// Build an isolated copy first, so the test never touches your real UnCapture data:
//   set TAURI_CONFIG={"identifier":"app.uncapture.e2etest"}
//   set CARGO_TARGET_DIR=target\e2e
//   cargo build -p uncapture
// then:  node tests/app.e2e.mjs [path-to-uncapture.exe]
//
// It launches the app with WebView2 remote debugging, drives the real UI over the DevTools protocol,
// saves and restores your clipboard text (the app copies to the system clipboard), and deletes the
// test app's data folder afterwards.
import assert from "node:assert/strict";
import { spawn, execFileSync } from "node:child_process";
import { existsSync, rmSync, writeFileSync, mkdirSync } from "node:fs";
import { join, resolve } from "node:path";

const EXE = resolve(process.argv[2] ?? join("target", "e2e", "debug", "uncapture.exe"));
const DATA = join(process.env.APPDATA ?? "", "app.uncapture.e2etest");
const OUT = resolve("target", "e2e-shots");
const PORT = 9000 + Math.floor(Math.random() * 900);
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
mkdirSync(OUT, { recursive: true });
if (!existsSync(EXE)) throw new Error(`Build the isolated app first: ${EXE} is missing`);

const ps = (script) => execFileSync("powershell", ["-NoProfile", "-Command", script], { encoding: "utf8" });
let savedClipboard = null;
try {
  savedClipboard = ps("Get-Clipboard -Raw");
} catch {}

rmSync(DATA, { recursive: true, force: true });
const app = spawn(EXE, [], { env: { ...process.env, WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS: `--remote-debugging-port=${PORT}` }, stdio: "ignore" });

const results = [];
const step = async (name, fn) => {
  try {
    await fn();
    results.push(["PASS", name]);
  } catch (error) {
    results.push(["FAIL", name, error.message.split("\n")[0]]);
  }
};

let ws, id = 0;
const pending = new Map(), errors = [], notes = [];
async function connect() {
  for (let i = 0; i < 150; i++) {
    try {
      const list = await (await fetch(`http://127.0.0.1:${PORT}/json/list`)).json();
      const page = list.find((t) => t.type === "page" && /tauri\.localhost|index\.html/.test(t.url));
      if (page) {
        ws = new WebSocket(page.webSocketDebuggerUrl);
        await new Promise((r, j) => ((ws.onopen = r), (ws.onerror = j)));
        ws.onmessage = (m) => {
          const msg = JSON.parse(m.data);
          if (msg.id && pending.has(msg.id)) {
            const { resolve: ok, reject } = pending.get(msg.id);
            pending.delete(msg.id);
            msg.error ? reject(new Error(msg.error.message)) : ok(msg.result);
          } else if (msg.method === "Runtime.exceptionThrown") {
            const d = msg.params.exceptionDetails ?? {};
            const text = `${d.exception?.description ?? d.text ?? "exception"}${d.url ? ` (${d.url.split("/").pop()}:${d.lineNumber})` : " (no script url)"}`;
            // Errors from the app's own UI scripts fail the test; others (e.g. the window's
            // initialization script, which runs before the page exists) are reported as notes.
            (/app\.js|index\.html/.test(d.url ?? "") || /app\.js/.test(text) ? errors : notes).push(text);
          }
        };
        return;
      }
    } catch {}
    await sleep(200);
  }
  throw new Error("The app's WebView2 did not open a debugging port");
}
const send = (method, params = {}) => new Promise((ok, reject) => {
  const n = ++id;
  pending.set(n, { resolve: ok, reject });
  ws.send(JSON.stringify({ id: n, method, params }));
});
async function evaluate(expression) {
  const { result, exceptionDetails } = await send("Runtime.evaluate", { expression, awaitPromise: true, returnByValue: true, userGesture: true });
  if (exceptionDetails) throw new Error(exceptionDetails.exception?.description ?? exceptionDetails.text);
  return result.value;
}
async function waitFor(expression, timeout = 30000) {
  const end = Date.now() + timeout;
  while (Date.now() < end) {
    try {
      const v = await evaluate(expression);
      if (v) return v;
    } catch {}
    await sleep(150);
  }
  throw new Error(`Timed out: ${expression}`);
}
async function shot(name) {
  const { data } = await send("Page.captureScreenshot", { format: "png" });
  writeFileSync(join(OUT, name), Buffer.from(data, "base64"));
}
const invoke = (cmd, args = {}) => evaluate(`window.__TAURI__.core.invoke(${JSON.stringify(cmd)}, ${JSON.stringify(args)})`);

try {
  await connect();
  await send("Runtime.enable");
  await send("Page.enable");
  await send("Emulation.setDeviceMetricsOverride", { width: 1280, height: 900, deviceScaleFactor: 1, mobile: false });

  await step("app starts with the new Your site view in the rail", async () => {
    await waitFor(`document.querySelector('.nav[data-view="site"]') && window.__TAURI__ && document.getElementById('app-version')?.textContent.startsWith('Version ')`);
  });

  await step("Web: obscures with Shards, preview renders, embed is WOFF + visible rights line", async () => {
    await evaluate(`document.querySelector('.nav[data-view="web"]').click()`);
    await evaluate(`(() => { const i = document.getElementById("web-input"); i.value = "The lighthouse keeper wrote every evening, long after the last ferry had gone."; i.dispatchEvent(new Event("input")); document.getElementById("web-go").click(); })()`);
    await waitFor(`!document.getElementById("web-outputs").hidden && document.getElementById("web-reader").textContent.length > 0`);
    const reader = await evaluate(`document.getElementById("web-reader").textContent`);
    assert.match(reader, /^[- ,.]+$/u);
    const family = await evaluate(`getComputedStyle(document.getElementById("web-reader")).fontFamily.split(",")[0].replace(/"/g, "")`);
    assert.ok(await evaluate(`[...document.fonts].some((f) => f.family.replace(/"/g, "") === ${JSON.stringify(family)} && f.status === "loaded")`), "preview font loaded");
    const [latest] = await invoke("list_history", { query: "", mode: "web" });
    const detail = await invoke("get_history", { id: latest.id });
    assert.match(detail.web.html, /data:font\/woff;base64,/);
    assert.match(detail.web.html, /class="uncapture-rights"/);
    assert.doesNotMatch(detail.web.html, /aria-hidden/);
    assert.ok(detail.web.glyphs > 30);
    await shot("web.png");
  });

  await step("Web: time split is off by default, runs frames in the preview, freezes, and lands in history", async () => {
    assert.equal(await evaluate(`document.getElementById("web-split").checked`), false);
    assert.equal(await evaluate(`document.getElementById("web-frames").hidden`), true);
    assert.equal(await evaluate(`document.getElementById("web-freeze").hidden`), true, "no freeze button for plain Shards");
    await evaluate(`(() => { const b = document.getElementById("web-split"); b.checked = true; b.dispatchEvent(new Event("change")); })()`);
    await sleep(300);
    assert.equal((await invoke("bootstrap")).settings.webFrames, 3, "3 frames by default: 2 barely beats OCR");
    await evaluate(`document.querySelector('#web-frames button[data-frames="2"]').click()`);
    await sleep(300);
    assert.equal((await invoke("bootstrap")).settings.webFrames, 2);
    await evaluate(`document.querySelector('#web-frames button[data-frames="3"]').click()`);
    await sleep(300);
    assert.equal((await invoke("bootstrap")).settings.webFrames, 3);

    await evaluate(`document.getElementById("web-go").click()`);
    await waitFor(`document.getElementById("web-reader").classList.contains("timesplit") && document.getElementById("web-reader").children.length === 3`);
    const changes = await evaluate(`new Promise((r) => { let c = 0; new MutationObserver(() => c++).observe(document.getElementById("web-reader"), { attributes: true, attributeFilter: ["data-frame"] }); setTimeout(() => r(c), 1000); })`);
    assert.ok(changes > 20, `preview frames change ${changes} times a second`);
    await shot("web-timesplit-live.png");

    await evaluate(`document.getElementById("web-freeze").click()`);
    const a = await evaluate(`document.getElementById("web-reader").dataset.frame`);
    await sleep(300);
    assert.equal(await evaluate(`document.getElementById("web-reader").dataset.frame`), a, "frozen on one frame");
    assert.equal(await evaluate(`document.getElementById("web-freeze").textContent`), "Play");
    await shot("web-timesplit-frozen.png");
    await evaluate(`document.getElementById("web-freeze").click()`);
    await sleep(200);
    assert.equal(await evaluate(`document.getElementById("web-freeze").textContent`), "Freeze a frame");

    const [latest] = await invoke("list_history", { query: "", mode: "web" });
    assert.equal(latest.stats.frames, 3);
    const detail = await invoke("get_history", { id: latest.id });
    assert.equal(detail.web.frames.length, 3, "history rebuilds the frames from the font");
    assert.equal(detail.web.html.match(/<div>/g).length, 3);
    assert.match(detail.web.html, /requestAnimationFrame/);
    assert.match(detail.web.html, /prefers-reduced-motion/);
  });

  await step("Web: time split refuses a font key with a clear message", async () => {
    await invoke("create_key", { label: "e2e" });
    // Commands reject with a plain string, so catch it in the page.
    const message = await evaluate(`window.__TAURI__.core.invoke("obscure_web", { text: "Keyed text", style: "regular" }).then(() => "no error", (e) => String(e))`);
    assert.match(message, /one-off font/);
    await invoke("set_keys_enabled", { enabled: false });
    const ok = await invoke("obscure_web", { text: "One-off text", style: "regular" });
    assert.equal(ok.frames.length, 3);
    await evaluate(`(() => { const b = document.getElementById("web-split"); b.checked = false; b.dispatchEvent(new Event("change")); })()`);
    await sleep(300);
    assert.equal((await invoke("bootstrap")).settings.webFrames, 0);
    assert.equal((await invoke("obscure_web", { text: "Plain again", style: "regular" })).frames.length, 0);
  });

  await step("Web: the plain text button is off by default, persists, and is rebuilt from history", async () => {
    assert.equal(await evaluate(`document.getElementById("web-reader-on").checked`), false);
    await evaluate(`document.getElementById("web-reader-on").click()`);
    await sleep(300);
    assert.equal((await invoke("bootstrap")).settings.webReader, true);
    const made = await invoke("obscure_web", { text: "Кожен вечір the keeper wrote.", style: "regular" });
    assert.equal(made.unsupported, 0, "Cyrillic is in the font");
    assert.match(made.html, /<button[^>]+data-uncapture="[^"]+"[^>]*>Read as plain text<\/button>/);
    assert.match((await invoke("get_history", { id: made.historyId })).web.html, /data-uncapture/);
    await evaluate(`document.getElementById("web-reader-on").click()`);
    await sleep(300);
    assert.doesNotMatch((await invoke("obscure_web", { text: "Off again", style: "regular" })).html, /data-uncapture/);
  });

  await step("Document: rights line on, decoys and shuffle off by default; toggles persist", async () => {
    await evaluate(`document.querySelector('.nav[data-view="document"]').click()`);
    const state = await evaluate(`[document.getElementById("doc-rights").checked, document.getElementById("doc-decoys").checked, document.getElementById("doc-shuffle").checked]`);
    assert.deepEqual(state, [true, false, false]);
    await evaluate(`(() => { const b = document.getElementById("doc-rights"); b.checked = false; b.dispatchEvent(new Event("change")); })()`);
    await sleep(300);
    assert.equal((await invoke("bootstrap")).settings.document.rightsLine, false);
    await evaluate(`(() => { const b = document.getElementById("doc-rights"); b.checked = true; b.dispatchEvent(new Event("change")); })()`);
    await shot("document.png");
  });

  let firstSecret;
  await step("Your site: validates the address, makes six files, saves the settings", async () => {
    await evaluate(`document.querySelector('.nav[data-view="site"]').click()`);
    await evaluate(`(() => { document.getElementById("site-url").value = "not a site"; document.getElementById("site-go").click(); })()`);
    await waitFor(`[...document.querySelectorAll(".toast.error")].some((t) => /site address/.test(t.textContent))`);
    await evaluate(`(() => { document.getElementById("site-url").value = "writer.example"; document.getElementById("site-holder").value = "A. Writer"; document.getElementById("site-go").click(); })()`);
    await waitFor(`!document.getElementById("site-files").hidden && document.querySelectorAll(".site-file").length === 6`);
    const names = await evaluate(`[...document.querySelectorAll(".site-file")].map((f) => f.dataset.file)`);
    assert.deepEqual(names, ["robots.txt", ".well-known/tdmrep.json", "license.xml", "head-tags.html", "_headers", "uncapture-gate-worker.js"]);
    const worker = await evaluate(`document.querySelector('[data-file="uncapture-gate-worker.js"] pre').textContent`);
    assert.match(worker, /"origin": "https:\/\/writer\.example"/);
    firstSecret = worker.match(/"secret": "([\w-]{43})"/)[1];
    assert.equal(await evaluate(`document.getElementById("site-url").value`), "https://writer.example");
    assert.equal((await invoke("bootstrap")).settings.site.site, "https://writer.example");
    await shot("site.png");
  });

  await step("Your site: the gate secret is stable, and rotating it asks first", async () => {
    await evaluate(`document.getElementById("site-go").click()`);
    await sleep(500);
    const again = await evaluate(`document.querySelector('[data-file="uncapture-gate-worker.js"] pre').textContent.match(/"secret": "([\\w-]{43})"/)[1]`);
    assert.equal(again, firstSecret, "secret kept between runs");
    await evaluate(`document.getElementById("site-rotate").click()`);
    await waitFor(`document.getElementById("confirm").open`);
    await evaluate(`document.getElementById("confirm-ok").click()`);
    const rotated = await waitFor(`(() => { const m = document.querySelector('[data-file="uncapture-gate-worker.js"] pre').textContent.match(/"secret": "([\\w-]{43})"/); return m && m[1] !== ${JSON.stringify(firstSecret)} ? m[1] : ""; })()`);
    assert.ok(rotated);
  });

  await step("Text size: buttons and Ctrl shortcuts scale the page, stop at the ends, and are saved", async () => {
    const rootPx = () => evaluate(`parseFloat(getComputedStyle(document.documentElement).fontSize)`);
    const saved = async () => (await invoke("bootstrap")).settings.textSize;
    const ctrl = (key) => evaluate(`document.dispatchEvent(new KeyboardEvent("keydown", { key: ${JSON.stringify(key)}, ctrlKey: true }))`);
    assert.equal(await saved(), 100);
    const base = await rootPx();
    await evaluate(`document.querySelector('.rail [data-text-step="1"]').click()`);
    await sleep(300);
    assert.equal(await saved(), 110);
    assert.ok(Math.abs((await rootPx()) - base * 1.1) < 0.05, "root font size follows the setting");
    assert.equal(await evaluate(`[...document.querySelectorAll("[data-text-reset]")].map((b) => b.textContent).join(" ")`), "110% 110%");
    for (let i = 0; i < 5; i++) await ctrl("-");
    await sleep(300);
    assert.equal(await saved(), 80, "Ctrl - steps down and stops at 80%");
    assert.equal(await evaluate(`document.querySelector('.rail [data-text-step="-1"]').disabled`), true);
    await ctrl("0");
    await sleep(300);
    assert.equal(await saved(), 100, "Ctrl 0 goes back to 100%");
    assert.equal(await rootPx(), base);
    const refused = await evaluate(`window.__TAURI__.core.invoke("set_setting", { key: "text_size", value: "500" }).then(() => "saved", (e) => String(e))`);
    assert.match(refused, /invalid setting/);
  });

  await step("Settings: the rights line is described as visible", async () => {
    await evaluate(`document.querySelector('.nav[data-view="settings"]').click()`);
    assert.match(await evaluate(`document.querySelector('label:has(#notice-enabled)').textContent`), /visible rights line/);
    await shot("settings.png");
  });

  await step("Settings: About explains UnCapture and links to the repository", async () => {
    await evaluate(`document.querySelector('.nav[data-view="settings"]').click()`);
    const about = await evaluate(`(() => {
      const body = document.getElementById("about-text").closest(".setting-body");
      const link = body.querySelector("a");
      return { description: body.querySelector("p").textContent, href: link.href, target: link.target };
    })()`);
    assert.match(about.description, /UnCapture is an open-source desktop app/);
    assert.equal(about.href, "https://github.com/Fazmin/UnCapture");
    assert.equal(about.target, "_blank");
  });

  await step("no errors from the app's UI scripts", async () => assert.deepEqual(errors, [], JSON.stringify(errors).slice(0, 600)));
} catch (error) {
  results.push(["FAIL", "harness", error.message]);
} finally {
  try {
    ws?.close();
  } catch {}
  try {
    execFileSync("taskkill", ["/PID", String(app.pid), "/T", "/F"], { stdio: "ignore" });
  } catch {}
  await sleep(800);
  rmSync(DATA, { recursive: true, force: true });
  if (savedClipboard !== null) {
    try {
      execFileSync("powershell", ["-NoProfile", "-Command", "Set-Clipboard -Value $input"], { input: savedClipboard.replace(/\r?\n$/, "") });
    } catch {}
  }
}
for (const [status, name, detail] of results) console.log(`${status}  ${name}${detail ? `\n      ${detail}` : ""}`);
const failed = results.filter((r) => r[0] === "FAIL").length;
for (const note of notes) console.log(`NOTE  error outside the app's UI scripts: ${note.split("\n")[0]}`);
console.log(`\n${results.length - failed}/${results.length} passed. Screenshots: ${OUT}`);
process.exit(failed ? 1 : 0);
