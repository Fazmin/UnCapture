// Time split in a real browser. Headless Chrome shows each sample embed exactly as the app writes
// it, then:
//   - takes live screenshots while the embed's own script runs the frames,
//   - captures every frame on its own and all frames together (the embed's script stopped),
//   - counts frame changes per second,
//   - checks the fallbacks: with scripts disabled and under reduced motion every frame shows.
// tests/timesplit_eval.py scores the screenshots (OCR, render + match, perceived contrast).
//   node tests/timesplit-check.mjs [--dark] [text-file]   (from the UnCapture folder; needs cargo and Chrome or Edge)
// --dark renders light text on a dark page (written to target/timesplit-dark).
import { execFileSync, spawn } from "node:child_process";
import { existsSync, mkdirSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { join, resolve } from "node:path";
import { pathToFileURL } from "node:url";

const DARK = process.argv.includes("--dark");
const ARGS = process.argv.slice(2).filter((a) => a !== "--dark");
const OUT = resolve("target", DARK ? "timesplit-dark" : "timesplit");
const SHOTS = join(OUT, "shots");
rmSync(SHOTS, { recursive: true, force: true });
mkdirSync(SHOTS, { recursive: true });
const CHROME = ["C:/Program Files/Google/Chrome/Application/chrome.exe", "C:/Program Files (x86)/Microsoft/Edge/Application/msedge.exe", "/usr/bin/google-chrome", "/Applications/Google Chrome.app/Contents/MacOS/Google Chrome"].find(existsSync);
if (!CHROME) throw new Error("Chrome or Edge is needed");
const SAMPLE = ARGS[0] ?? join("tests", "sample.txt");
const LIVE_SHOTS = 12;

execFileSync("cargo", ["run", "-q", "--release", "-p", "uncapture-core", "--example", "timesplit_samples", "--", SAMPLE, OUT], { stdio: ["ignore", "ignore", "inherit"] });
const index = JSON.parse(readFileSync(join(OUT, "timesplit-samples.json"), "utf8"));
const plain = readFileSync(join(OUT, "plain.txt"), "utf8");
const esc = (s) => s.replace(/[&<>]/g, (c) => ({ "&": "&amp;", "<": "&lt;", ">": "&gt;" })[c]);
const ref = readFileSync(join("crates", "uncapture-core", "fonts", "LiberationSans-Regular.ttf")).toString("base64");
const page = (body) =>
  `<!doctype html><html lang="en"><meta charset="utf-8"><style>@font-face{font-family:Ref;src:url(data:font/ttf;base64,${ref})}` +
  `body{margin:0;background:${DARK ? "#000" : "#fff"};color:${DARK ? "#fff" : "#000"}}#box{width:880px;padding:16px;font-size:22px;line-height:1.5}</style><div id="box">${body}</div></html>`;

const pages = { ref: join(OUT, "page-ref.html") };
writeFileSync(pages.ref, page(`<div style="font-family:Ref;white-space:pre-wrap">${esc(plain)}</div>`));
for (const s of index.samples) {
  pages[s.name] = join(OUT, `page-${s.name}.html`);
  writeFileSync(pages[s.name], page(readFileSync(join(OUT, `${s.name}.html`), "utf8")));
}

// ---- a minimal DevTools client ----
const port = 9300 + Math.floor(Math.random() * 500);
const profile = join(OUT, "chrome-profile");
rmSync(profile, { recursive: true, force: true });
const chrome = spawn(CHROME, ["--headless=new", `--remote-debugging-port=${port}`, `--user-data-dir=${profile}`, "--hide-scrollbars", "--force-device-scale-factor=1", "--window-size=960,1400", "about:blank"], { stdio: "ignore" });
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
let ws, nextId = 0;
const pending = new Map();
const events = [];
for (let i = 0; i < 100 && !ws; i++) {
  try {
    const list = await (await fetch(`http://127.0.0.1:${port}/json/list`)).json();
    const target = list.find((t) => t.type === "page");
    if (target) {
      ws = new WebSocket(target.webSocketDebuggerUrl);
      await new Promise((ok, fail) => ((ws.onopen = ok), (ws.onerror = fail)));
    }
  } catch {
    ws = undefined;
  }
  if (!ws) await sleep(150);
}
if (!ws) throw new Error("Couldn't reach headless Chrome");
ws.onmessage = (m) => {
  const msg = JSON.parse(m.data);
  if (msg.id && pending.has(msg.id)) {
    const { ok, fail } = pending.get(msg.id);
    pending.delete(msg.id);
    msg.error ? fail(new Error(msg.error.message)) : ok(msg.result);
  } else if (msg.method) events.push(msg.method);
};
const send = (method, params = {}) =>
  new Promise((ok, fail) => {
    const id = ++nextId;
    pending.set(id, { ok, fail });
    ws.send(JSON.stringify({ id, method, params }));
  });
const evaluate = async (expression) => (await send("Runtime.evaluate", { expression, awaitPromise: true, returnByValue: true })).result.value;

await send("Page.enable");
await send("Runtime.enable");
await send("Emulation.setDeviceMetricsOverride", { width: 960, height: 1400, deviceScaleFactor: 1, mobile: false });

async function open(file) {
  events.length = 0;
  await send("Page.navigate", { url: pathToFileURL(file).href });
  for (let i = 0; i < 100 && !events.includes("Page.loadEventFired"); i++) await sleep(50);
  await sleep(300); // fonts are inline data URLs; give layout a moment either way
}
async function shot(name) {
  const box = await evaluate("JSON.stringify(document.getElementById('box').getBoundingClientRect())").then(JSON.parse).catch(() => null);
  const clip = box ? { x: box.x, y: box.y, width: box.width, height: box.height, scale: 1 } : { x: 0, y: 0, width: 912, height: 600, scale: 1 };
  const { data } = await send("Page.captureScreenshot", { format: "png", clip, captureBeyondViewport: true });
  const path = join(SHOTS, `${name}.png`);
  writeFileSync(path, Buffer.from(data, "base64"));
  return path;
}

const manifest = { plain: join(OUT, "plain.txt"), ref: null, samples: {} };
await open(pages.ref);
manifest.ref = await shot("ref");

for (const s of index.samples) {
  const entry = { frames: s.frames, family: s.family, font: join(OUT, `${s.name}.ttf`), encoded: join(OUT, `${s.name}.txt`), embedHtml: s.embedHtml, live: [], frame: [], frameText: [] };
  manifest.samples[s.name] = entry;
  await open(pages[s.name]);
  const sel = `document.querySelector('.${s.family}')`;
  if (s.frames >= 2) {
    entry.changesPerSecond = await evaluate(
      `new Promise((r) => { let c = 0; new MutationObserver(() => c++).observe(${sel}, { attributes: true, attributeFilter: ['data-frame'] }); setTimeout(() => r(c), 1000); })`,
    );
    entry.runningAtLoad = await evaluate(`${sel}.hasAttribute('data-frame')`);
    for (let i = 0; i < LIVE_SHOTS; i++) {
      entry.live.push(await shot(`${s.name}-live${i}`));
      await sleep(Math.floor(Math.random() * 45));
    }
    // Stop the embed's loop (it calls requestAnimationFrame by name), then pose each frame.
    await evaluate("window.requestAnimationFrame = () => 0; new Promise((r) => setTimeout(r, 120))");
    for (let k = 0; k < s.frames; k++) {
      await evaluate(`${sel}.setAttribute('data-frame', '${k}'); new Promise((r) => setTimeout(r, 60))`);
      entry.frame.push(await shot(`${s.name}-frame${k}`));
      entry.frameText.push(join(OUT, `${s.name}-frame${k}.txt`));
    }
    await evaluate(`${sel}.removeAttribute('data-frame'); new Promise((r) => setTimeout(r, 60))`);
  }
  entry.all = await shot(`${s.name}-all`);

  if (s.frames >= 2) {
    await send("Emulation.setEmulatedMedia", { features: [{ name: "prefers-reduced-motion", value: "reduce" }] });
    await open(pages[s.name]);
    entry.reducedMotionRuns = await evaluate(`${sel}.hasAttribute('data-frame')`);
    entry.reduced = await shot(`${s.name}-reduced`);
    await send("Emulation.setEmulatedMedia", { features: [] });

    await send("Emulation.setScriptExecutionDisabled", { value: true });
    await open(pages[s.name]);
    entry.noscript = await shot(`${s.name}-noscript`);
    await send("Emulation.setScriptExecutionDisabled", { value: false });
  }
}

ws.close();
chrome.kill();
writeFileSync(join(OUT, "timesplit-shots.json"), JSON.stringify(manifest, null, 2));
for (const [name, e] of Object.entries(manifest.samples)) {
  if (e.frames >= 2) console.log(`${name}: ${e.changesPerSecond} frame changes/s, running at load: ${e.runningAtLoad}, runs under reduced motion: ${e.reducedMotionRuns}, ${e.live.length} live shots`);
}
console.log(`Screenshots in ${SHOTS}. Next: python tests/timesplit_eval.py ${OUT}`);
