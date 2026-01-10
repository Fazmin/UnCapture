// Reader-side fidelity in a real browser: each bundled style's plain text in the template font,
// with its Shards encoding in the generated WOFF drawn underneath, screenshotted by headless
// Chrome and compared pixel by pixel.
//   node tests/render-check.mjs        (from the UnCapture folder; needs cargo, Chrome or Edge, Python + Pillow)
import { execFileSync } from "node:child_process";
import { existsSync, mkdirSync, readFileSync, writeFileSync } from "node:fs";
import { join, resolve } from "node:path";
import { pathToFileURL } from "node:url";

const OUT = resolve("target", "render-check");
mkdirSync(OUT, { recursive: true });
const CHROME = ["C:/Program Files/Google/Chrome/Application/chrome.exe", "C:/Program Files (x86)/Microsoft/Edge/Application/msedge.exe", "/usr/bin/google-chrome", "/Applications/Google Chrome.app/Contents/MacOS/Google Chrome"].find(existsSync);
const SAMPLE = process.argv[2] ?? join("tests", "sample.txt");
execFileSync("cargo", ["run", "-q", "--offline", "-p", "uncapture-core", "--example", "render_samples", "--", SAMPLE, OUT], { stdio: "inherit" });
const samples = JSON.parse(readFileSync(join(OUT, "render-samples.json"), "utf8"));
const FILES = { regular: "LiberationSans-Regular.ttf", bold: "LiberationSans-Bold.ttf", italic: "LiberationSans-Italic.ttf", "bold-italic": "LiberationSans-BoldItalic.ttf" };
const esc = (s) => s.replace(/[&<>]/g, (c) => ({ "&": "&amp;", "<": "&lt;", ">": "&gt;" })[c]);
let css = "", blocks = "", y = 10;
const layout = [];
for (const { style, plain, encoded, woff } of samples) {
  // Generated fonts carry no hinting (v0.1 didn't either), so compare against an unhinted template:
  // that isolates what the shards themselves change.
  const unhinted = join(OUT, `unhinted-${style}.ttf`);
  execFileSync("python", ["-P", join("tests", "unhint.py"), join("crates", "uncapture-core", "fonts", FILES[style]), unhinted]);
  const tpl = readFileSync(unhinted).toString("base64");
  css += `@font-face{font-family:T_${style};src:url(data:font/ttf;base64,${tpl})}@font-face{font-family:S_${style};src:url(data:font/woff;base64,${woff}) format('woff')}`;
  for (const size of [12, 16, 24, 40]) {
    const height = Math.ceil(size * 1.4 * 4) + 8;
    blocks += `<div class="b" style="top:${y}px;font:${size}px/1.4 T_${style};font-kerning:none;font-variant-ligatures:none">${esc(plain)}</div><div class="b" style="top:${y + height + 10}px;font:${size}px/1.4 S_${style}">${esc(encoded)}</div>`;
    layout.push({ style, size, top: y, topB: y + height + 10, height });
    y += 2 * (height + 10);
  }
}
const page = join(OUT, "render-check.html");
writeFileSync(page, `<!doctype html><meta charset="utf-8"><style>${css} body{margin:0;background:#fff;color:#000}.b{position:absolute;left:10px;white-space:pre}</style>${blocks}`);
writeFileSync(join(OUT, "render-check.json"), JSON.stringify({ left: 10, width: 2280, layout }));
const shot = join(OUT, "render-check.png");
execFileSync(CHROME, ["--headless=new", "--disable-gpu", "--hide-scrollbars", "--force-device-scale-factor=1", `--window-size=2300,${y + 20}`, "--virtual-time-budget=5000", `--screenshot=${shot}`, pathToFileURL(page).href], { stdio: "ignore" });
execFileSync("python", ["-P", join("tests", "compare.py"), shot, join(OUT, "render-check.json")], { stdio: "inherit" });
