// Behaviour test for the Gate worker exactly as UnCapture writes it.
// Generates the site files with the Rust engine, then drives the worker with mocked origin and DNS.
//   node --test tests/gate.test.mjs        (from the UnCapture folder; needs cargo)
import { test } from "node:test";
import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import { mkdtempSync, readFileSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { pathToFileURL } from "node:url";

const dir = mkdtempSync(join(tmpdir(), "uncapture-site-"));
execFileSync("cargo", ["run", "-q", "--offline", "-p", "uncapture-core", "--example", "site_files", "--", "https://writer.example", dir], { stdio: "pipe" });
const workerPath = join(dir, "uncapture-gate-worker.js");
const source = readFileSync(workerPath, "utf8");
const CONFIG = JSON.parse(source.slice(source.indexOf("/*UNCAPTURE_CONFIG_START*/") + 26, source.indexOf("/*UNCAPTURE_CONFIG_END*/")));
const { createGate, reverseName, leadingZeroBits } = await import(pathToFileURL(workerPath).href);
const robots = readFileSync(join(dir, "robots.txt"), "utf8");
const tdmrep = JSON.parse(readFileSync(join(dir, ".well-known", "tdmrep.json"), "utf8"));
rmSync(dir, { recursive: true, force: true });

const BROWSER = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/143.0 Safari/537.36";
const PAGE = "<!doctype html><html><head><title>Story</title><meta property=\"og:title\" content=\"Story\"></head><body><p>The secret body text.</p></body></html>";

function setup(clock = { t: 1_800_000_000_000 }) {
  const dns = {
    [reverseName("66.249.66.1")]: ["crawl-66-249-66-1.googlebot.com"],
    "crawl-66-249-66-1.googlebot.com|A": ["66.249.66.1"],
    [reverseName("203.0.113.9")]: ["crawl-fake.googlebot.com"],
    "crawl-fake.googlebot.com|A": ["198.51.100.1"],
  };
  const gate = createGate({ ...CONFIG, difficulty: 8 }, {
    now: () => clock.t,
    fetch: async () => new Response(PAGE, { headers: { "content-type": "text/html; charset=utf-8" } }),
    dns: async (name, type) => (type === "PTR" ? dns[name] ?? [] : dns[`${name}|${type}`] ?? []),
  });
  return { gate, clock };
}
const get = (path, ua, headers = {}) => new Request(`https://writer.example${path}`, { headers: { "user-agent": ua, ...headers } });

test("the generated files are consistent", () => {
  assert.equal(CONFIG.origin, "https://writer.example");
  assert.equal(CONFIG.secret.length, 43);
  assert.match(robots, /^User-agent: GPTBot$/m);
  assert.match(robots, /^License: https:\/\/writer\.example\/license\.xml$/m);
  assert.deepEqual(tdmrep, [{ location: "/", "tdm-reservation": 1 }]);
});

test("AI crawlers are refused with the Mark headers", async () => {
  const { gate } = setup();
  const res = await gate(get("/story", "Mozilla/5.0 (compatible; GPTBot/1.2; +https://openai.com/gptbot)"));
  assert.equal(res.status, 403);
  assert.equal(res.headers.get("tdm-reservation"), "1");
  assert.equal(res.headers.get("content-usage"), "train-ai=n, ai-use=n, search=y");
  assert.match(res.headers.get("link"), /license\.xml>; rel="license"/);
  assert.equal((await gate(get("/", "ChatGPT-User/1.0"))).status, 403);
});

test("verified Googlebot gets the page, a fake one doesn't", async () => {
  const { gate } = setup();
  const g = "Mozilla/5.0 (compatible; Googlebot/2.1; +http://www.google.com/bot.html)";
  const real = await gate(get("/story", g, { "cf-connecting-ip": "66.249.66.1" }));
  assert.equal(real.status, 200);
  assert.match(await real.text(), /secret body/);
  assert.equal((await gate(get("/story", g, { "cf-connecting-ip": "203.0.113.9" }))).status, 403);
});

test("browsers solve the check once and then read normally", async () => {
  const { gate, clock } = setup();
  const challenge = await gate(get("/story", BROWSER));
  assert.equal(challenge.status, 403);
  const html = await challenge.text();
  assert.doesNotMatch(html, /secret body/);
  assert.match(html, /action="\/\.uncapture\/verify"/);
  const token = html.match(/name="c" value="([^"]+)"/)[1];
  let nonce = 0;
  while (leadingZeroBits(new Uint8Array(await crypto.subtle.digest("SHA-256", new TextEncoder().encode(`${token}:${nonce}`)))) < 8) nonce++;
  const verified = await gate(new Request("https://writer.example/.uncapture/verify", { method: "POST", headers: { "user-agent": BROWSER, "content-type": "application/x-www-form-urlencoded" }, body: new URLSearchParams({ c: token, n: String(nonce), r: "/story" }).toString() }));
  assert.equal(verified.status, 303);
  const cookie = verified.headers.get("set-cookie").split(";")[0];
  assert.match(cookie, /^uncapture_gate=\d+\.[\w-]+$/);
  const page = await gate(get("/story", BROWSER, { cookie }));
  assert.equal(page.status, 200);
  assert.match(await page.text(), /secret body/);
  clock.t += 8 * 86400000;
  assert.equal((await gate(get("/story", BROWSER, { cookie }))).status, 403, "pass expires");
});

test("link previews get the head only; opt-out files are always open", async () => {
  const { gate } = setup();
  const preview = await (await gate(get("/story", "Slackbot-LinkExpanding 1.0"))).text();
  assert.match(preview, /og:title/);
  assert.doesNotMatch(preview, /secret body/);
  for (const path of ["/robots.txt", "/.well-known/tdmrep.json", "/license.xml"]) assert.equal((await gate(get(path, "curl/8"))).status, 200, path);
});
