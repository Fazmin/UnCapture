// The plain text button in a real browser: what a page downloader, a screen reader and
// a person each get, and what opening one costs.
//   node tests/reader-check.mjs        (from the UnCapture folder; needs cargo and Chrome or Edge)
import assert from "node:assert/strict";
import { execFileSync, spawn } from "node:child_process";
import { pbkdf2Sync } from "node:crypto";
import { existsSync, mkdirSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { createServer } from "node:http";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";

const OUT = resolve("target", "reader-check");
mkdirSync(OUT, { recursive: true });
const CHROME = [process.env.CHROME, "C:/Program Files/Google/Chrome/Application/chrome.exe", "C:/Program Files (x86)/Microsoft/Edge/Application/msedge.exe", "/usr/bin/google-chrome", "/Applications/Google Chrome.app/Contents/MacOS/Google Chrome"].find((p) => p && existsSync(p));
execFileSync("cargo", ["run", "-q", "--offline", "--release", "-p", "uncapture-core", "--example", "reader_samples", "--", join("tests", "sample.txt"), OUT], { stdio: "inherit" });
const samples = JSON.parse(readFileSync(join(OUT, "reader-samples.json"), "utf8"));
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
const squash = (s) => s.replace(/\s+/g, " ").trim();

const server = createServer((req, res) => {
  const html = samples[req.url.slice(1)];
  res.writeHead(html ? 200 : 404, { "content-type": "text/html; charset=utf-8" }).end(html);
});
await new Promise((r) => server.listen(0, r));
const port = server.address().port;

const debug = 9300 + Math.floor(Math.random() * 600);
const profile = join(tmpdir(), `uncapture-reader-${debug}`);
// plain.test is an ordinary http site: not a secure context, so it has no WebCrypto.
const browser = spawn(CHROME, [`--remote-debugging-port=${debug}`, `--user-data-dir=${profile}`, "--headless=new", "--no-first-run", "--window-size=1000,900", "--host-resolver-rules=MAP plain.test 127.0.0.1", "about:blank"], { stdio: "ignore" });
let ws;
try {
  let target;
  for (let i = 0; i < 100 && !target; i++) {
    target = await fetch(`http://127.0.0.1:${debug}/json`).then((r) => r.json()).then((t) => t.find((x) => x.type === "page"), () => sleep(100));
  }
  ws = new WebSocket(target.webSocketDebuggerUrl);
  await new Promise((r) => (ws.onopen = r));
  let seq = 0;
  const pending = new Map();
  ws.onmessage = ({ data }) => {
    const m = JSON.parse(data);
    pending.get(m.id)?.(m);
    pending.delete(m.id);
  };
  const send = (method, params = {}) => new Promise((ok, bad) => {
    pending.set(++seq, (m) => (m.error ? bad(new Error(m.error.message)) : ok(m.result)));
    ws.send(JSON.stringify({ id: seq, method, params }));
  });
  const js = async (expression) => {
    const r = await send("Runtime.evaluate", { expression, awaitPromise: true, returnByValue: true });
    if (r.exceptionDetails) throw new Error(r.exceptionDetails.exception?.description ?? r.exceptionDetails.text);
    return r.result.value;
  };
  const open = async (name, host = "127.0.0.1") => {
    await send("Page.navigate", { url: `http://${host}:${port}/${name}` });
    for (let i = 0; i < 100 && !(await js(`document.readyState === "complete" && location.pathname === "/${name}"`).catch(() => false)); i++) await sleep(50);
  };
  // Everything a screen reader is offered, in reading order.
  const spoken = async () => (await send("Accessibility.getFullAXTree")).nodes.filter((n) => !n.ignored && ["StaticText", "button"].includes(n.role?.value)).map((n) => n.name?.value ?? "");
  const press = async (key) => {
    for (const type of ["keyDown", "keyUp"]) await send("Input.dispatchKeyEvent", { type, key, code: key, windowsVirtualKeyCode: key === "Tab" ? 9 : 13, text: key === "Enter" && type === "keyDown" ? "\r" : undefined });
  };
  await send("Page.enable");
  await send("Accessibility.enable");

  for (const name of ["static", "split"]) {
    assert.ok(!/lighthouse|notebook/i.test(samples[name]), "the words aren't in the page source");
    await open(name);
    const before = await spoken();
    assert.equal(before[0], "Read as plain text", "a screen reader meets the button first");
    assert.ok(!before.some((t) => /[\uE000-\uF8FF]/u.test(t)), "and never the private-use codes");
    writeFileSync(join(OUT, `${name}-before.png`), Buffer.from((await send("Page.captureScreenshot")).data, "base64"));
    // Keyboard only, as a screen reader user would.
    await press("Tab");
    assert.equal(await js(`document.activeElement.tagName`), "BUTTON");
    await press("Enter");
    for (let i = 0; i < 300 && (await js(`!!document.querySelector("button")`)); i++) await sleep(100);
    assert.equal(squash(await js(`document.activeElement.innerText`)), squash(samples.text), "the exact words, with focus on them");
    assert.ok(squash((await spoken()).join(" ")).includes("The lighthouse keeper wrote every evening"));
    writeFileSync(join(OUT, `${name}-after.png`), Buffer.from((await send("Page.captureScreenshot")).data, "base64"));
    console.log(`ok - ${name}: button first, keyboard opens the exact text`);
  }

  await open("pair");
  await js(`document.querySelectorAll("button")[1].click()`);
  for (let i = 0; i < 300 && (await js(`document.querySelectorAll("button").length`)) > 1; i++) await sleep(100);
  assert.equal(await js(`[...document.querySelectorAll("p")].filter((p) => p.dir === "auto").map((p) => p.textContent).join("\\n\\n")`), samples.second);
  assert.equal(await js(`[...document.querySelectorAll("div[id^=uc-]")].filter((d) => d.style.display === "none").length`), 1, "only its own block is replaced");
  console.log("ok - two embeds sharing a font key open separately");

  await open("pair", "plain.test");
  assert.equal(await js(`window.isSecureContext`), false);
  assert.equal(await js(`[...document.querySelectorAll("button")].filter((b) => b.offsetParent).length`), 0, "no dead button, even if the theme styles buttons");
  assert.equal(await js(`document.querySelectorAll("[aria-hidden]").length`), 0);
  await send("Emulation.setScriptExecutionDisabled", { value: true });
  await send("Page.navigate", { url: `http://127.0.0.1:${port}/static` });
  await sleep(1000);
  const silent = await spoken();
  assert.ok(silent.length > 0 && !silent.includes("Read as plain text"), "no dead button without script");
  await send("Emulation.setScriptExecutionDisabled", { value: false });
  console.log("ok - without https or script the embed is as it was before");

  // The cost of a full search, which bounds every opening; the average is half of it.
  await open("static");
  const full = await js(`(async () => {
    const S = crypto.subtle, [n, salt] = document.querySelector("button").dataset.uncapture.split("."), s = Uint8Array.from(atob(salt), (c) => c.charCodeAt(0)), t = performance.now();
    for (let g = 0; g < 256; g++) await S.deriveBits({ name: "PBKDF2", hash: "SHA-256", salt: s, iterations: +n }, await S.importKey("raw", Uint8Array.of(g), "PBKDF2", false, ["deriveBits"]), 256);
    return performance.now() - t;
  })()`);
  const [iterations, salt] = samples.static.match(/data-uncapture="([^"]+)"/)[1].split(".");
  const start = process.cpuUsage();
  for (let g = 0; g < 256; g++) pbkdf2Sync(Uint8Array.of(g), Buffer.from(salt, "base64"), +iterations, 32, "sha256");
  const cpu = process.cpuUsage(start);
  const native = (cpu.user + cpu.system) / 1000;
  const cost = { browserAverageMs: Math.round(full / 2), browserWorstMs: Math.round(full), nativeCpuAverageMs: Math.round(native / 2), cpuHoursPerMillionTexts: Math.round((native / 2 / 3.6e6) * 1e6) };
  writeFileSync(join(OUT, "reader-check.json"), JSON.stringify(cost, null, 2));
  console.log(cost);
} finally {
  ws?.close();
  browser.kill();
  server.close();
  await sleep(300);
  try {
    rmSync(profile, { recursive: true, force: true, maxRetries: 5, retryDelay: 200 });
  } catch {
    // The browser can hold a file for a moment; that mustn't hide a failed check.
  }
}
