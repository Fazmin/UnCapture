// UnCapture UI. All work happens in Rust; this file wires the page to the
// commands and keeps the views in sync.

const { invoke } = window.__TAURI__.core;
const { listen } = window.__TAURI__.event;

const $ = (id) => document.getElementById(id);
const fmt = new Intl.NumberFormat();
const MAX_CHARS = 100_000;
const reducedMotion = matchMedia("(prefers-reduced-motion: reduce)");
const systemDark = matchMedia("(prefers-color-scheme: dark)");

const state = {
  settings: null,
  keys: [],
  view: "social",
  social: null,
  web: null,
  webFace: null,
  doc: null,
  docBusy: false,
  history: { items: [], selected: null, mode: "", query: "" },
};

// ---------- helpers ----------

async function call(command, args = {}) {
  try {
    return await invoke(command, args);
  } catch (error) {
    toast(String(error), true);
    throw error;
  }
}

function toast(message, isError = false) {
  const el = document.createElement("div");
  el.className = isError ? "toast error" : "toast";
  el.textContent = message;
  $("toasts").append(el);
  setTimeout(() => el.remove(), isError ? 6500 : 3200);
}

function debounce(fn, ms) {
  let timer;
  return (...args) => {
    clearTimeout(timer);
    timer = setTimeout(() => fn(...args), ms);
  };
}

function setSetting(key, value) {
  return call("set_setting", { key, value: typeof value === "boolean" ? (value ? "1" : "0") : String(value) }).catch(() => {});
}

function countChars(text) {
  let n = 0;
  for (const _ of text) n++;
  return n;
}

function updateCount(textarea, label) {
  const n = countChars(textarea.value);
  label.textContent = n === 1 ? "1 character" : `${fmt.format(n)} characters`;
  label.classList.toggle("over", n > MAX_CHARS);
}

function confirmAction(text, okLabel = "Delete") {
  const dialog = $("confirm");
  $("confirm-text").textContent = text;
  $("confirm-ok").textContent = okLabel;
  dialog.returnValue = "";
  dialog.showModal();
  return new Promise((resolve) => dialog.addEventListener("close", () => resolve(dialog.returnValue === "ok"), { once: true }));
}

function relativeDate(seconds) {
  const diff = Date.now() / 1000 - seconds;
  if (diff < 60) return "Just now";
  if (diff < 3600) return `${Math.floor(diff / 60)} min ago`;
  if (diff < 86400) return `${Math.floor(diff / 3600)} h ago`;
  return new Date(seconds * 1000).toLocaleDateString(undefined, { day: "numeric", month: "short", year: "numeric" });
}

function plural(n, one, many = `${one}s`) {
  return `${fmt.format(n)} ${n === 1 ? one : many}`;
}

/** End with a full stop, unless the text already does (times like "4:05 p.m."). */
function sentence(text) {
  return /[.!?]$/.test(text) ? text : `${text}.`;
}

/** The one moment of motion: the capture scrambles into place. */
function scrambleInto(el, text) {
  if (reducedMotion.matches || text.length > 3000 || !text) {
    el.textContent = text;
    return;
  }
  const chars = [...text];
  const pool = chars.filter((c) => c.trim());
  const frames = 18;
  let frame = 0;
  const tick = () => {
    frame++;
    const settled = Math.floor((frame / frames) * chars.length);
    let out = chars.slice(0, settled).join("");
    for (let i = settled; i < chars.length; i++) {
      const c = chars[i];
      out += c.trim() && pool.length ? pool[(Math.random() * pool.length) | 0] : c;
    }
    el.textContent = out;
    if (frame < frames) requestAnimationFrame(tick);
    else el.textContent = text;
  };
  requestAnimationFrame(tick);
}

// ---------- info buttons ----------
// Each .info button carries its explanation in data-info. One pop-up shows it
// under the button; a second press, Escape, a click elsewhere, moving focus,
// scrolling or resizing closes it.

const infoPop = $("info-pop");
let infoOpen = null;

function closeInfo({ focus = false } = {}) {
  if (!infoOpen) return;
  const button = infoOpen;
  infoOpen = null;
  button.setAttribute("aria-expanded", "false");
  infoPop.hidden = true;
  infoPop.textContent = "";
  if (focus) button.focus();
}

function openInfo(button) {
  closeInfo();
  infoOpen = button;
  button.setAttribute("aria-expanded", "true");
  infoPop.hidden = false;
  infoPop.textContent = button.dataset.info;
  const r = button.getBoundingClientRect();
  const gap = 6, edge = 8;
  const { offsetWidth: w, offsetHeight: h } = infoPop;
  const left = Math.max(edge, Math.min(r.left, innerWidth - w - edge));
  let top = r.bottom + gap;
  if (top + h > innerHeight - edge && r.top - gap - h >= edge) top = r.top - gap - h;
  infoPop.style.left = `${left}px`;
  infoPop.style.top = `${top}px`;
}

for (const button of document.querySelectorAll(".info")) {
  button.setAttribute("aria-expanded", "false");
  button.setAttribute("aria-controls", "info-pop");
  button.addEventListener("click", () => (infoOpen === button ? closeInfo() : openInfo(button)));
}
document.addEventListener("pointerdown", (e) => {
  if (infoOpen && !infoOpen.contains(e.target) && !infoPop.contains(e.target)) closeInfo();
});
document.addEventListener("focusin", (e) => {
  if (infoOpen && e.target !== infoOpen) closeInfo();
});
document.addEventListener("keydown", (e) => {
  if (e.key === "Escape" && infoOpen) {
    e.preventDefault();
    closeInfo({ focus: true });
  }
});
document.addEventListener("scroll", () => closeInfo(), true);
addEventListener("resize", () => closeInfo());

// ---------- navigation ----------

const VIEWS = ["social", "web", "document", "site", "history", "keys", "settings"];

function showView(view, { save = true } = {}) {
  if (!VIEWS.includes(view)) view = "social";
  closeInfo();
  state.view = view;
  for (const name of VIEWS) $(`view-${name}`).hidden = name !== view;
  for (const button of document.querySelectorAll(".nav")) {
    button.setAttribute("aria-selected", String(button.dataset.view === view));
  }
  if (view === "history") loadHistory();
  if (view === "social" || view === "web") loadRecent(view);
  if (save) setSetting("last_view", view);
  document.querySelector(".stage").scrollTop = 0;
}

for (const button of document.querySelectorAll(".nav")) {
  button.addEventListener("click", () => showView(button.dataset.view));
}
for (const link of document.querySelectorAll("[data-goto]")) {
  link.addEventListener("click", () => showView(link.dataset.goto));
}

// ---------- theme ----------

function effectiveTheme() {
  const t = state.settings?.theme ?? "system";
  return t === "system" ? (systemDark.matches ? "dark" : "light") : t;
}

function paintTheme() {
  const current = effectiveTheme();
  document.documentElement.dataset.theme = current;
  const next = current === "dark" ? "light" : "dark";
  $("theme-label").textContent = next === "dark" ? "Dark theme" : "Light theme";
  $("theme-toggle").setAttribute("aria-label", `Switch to ${next} theme`);
  for (const b of document.querySelectorAll("[data-theme-choice]")) {
    b.setAttribute("aria-checked", String(b.dataset.themeChoice === state.settings.theme));
  }
}

async function setTheme(theme) {
  state.settings.theme = theme;
  paintTheme();
  await call("set_theme", { theme }).catch(() => {});
}

$("theme-toggle").addEventListener("click", () => setTheme(effectiveTheme() === "dark" ? "light" : "dark"));
for (const b of document.querySelectorAll("[data-theme-choice]")) {
  b.addEventListener("click", () => setTheme(b.dataset.themeChoice));
}
systemDark.addEventListener("change", () => state.settings && paintTheme());

// ---------- text size ----------

// Percentages, matching TEXT_SIZES in src-tauri/src/db.rs. The stylesheet sizes
// everything in rem, so one variable on the root scales text and spacing.
const TEXT_SIZES = [80, 90, 100, 110, 120, 135, 150];

function paintTextSize() {
  const n = state.settings.textSize;
  const i = TEXT_SIZES.indexOf(n);
  document.documentElement.style.setProperty("--text-scale", String(n / 100));
  for (const b of document.querySelectorAll("[data-text-reset]")) {
    b.textContent = `${n}%`;
    b.setAttribute("aria-label", `Text size ${n}%. Back to 100%`);
  }
  for (const b of document.querySelectorAll("[data-text-step]")) {
    b.disabled = b.dataset.textStep === "1" ? i >= TEXT_SIZES.length - 1 : i <= 0;
  }
}

function setTextSize(n) {
  if (!TEXT_SIZES.includes(n) || n === state.settings.textSize) return;
  state.settings.textSize = n;
  paintTextSize();
  $("text-size-live").textContent = `Text size ${n}%`;
  setSetting("text_size", n);
}

function stepTextSize(by) {
  const i = TEXT_SIZES.indexOf(state.settings.textSize);
  setTextSize(TEXT_SIZES[Math.min(TEXT_SIZES.length - 1, Math.max(0, i + by))]);
}

for (const b of document.querySelectorAll("[data-text-step]")) {
  b.addEventListener("click", () => stepTextSize(Number(b.dataset.textStep)));
}
for (const b of document.querySelectorAll("[data-text-reset]")) {
  b.addEventListener("click", () => setTextSize(100));
}
document.addEventListener("keydown", (e) => {
  if (!(e.ctrlKey || e.metaKey) || e.altKey || !state.settings) return;
  if (e.key === "=" || e.key === "+") stepTextSize(1);
  else if (e.key === "-" || e.key === "_") stepTextSize(-1);
  else if (e.key === "0") setTextSize(100);
  else return;
  e.preventDefault();
});

// ---------- social ----------

const socialInput = $("social-input");
const saveSocialDraft = debounce(() => setSetting("draft_social", socialInput.value), 700);
socialInput.addEventListener("input", () => {
  updateCount(socialInput, $("social-count"));
  saveSocialDraft();
});

const layerIds = { lookalikes: "layer-lookalikes", joiners: "layer-joiners", reorder: "layer-reorder" };
for (const [name, id] of Object.entries(layerIds)) {
  $(id).addEventListener("change", (e) => {
    state.settings.social[name] = e.target.checked;
    setSetting(`social_${name}`, e.target.checked);
  });
}

function showSocial(result) {
  state.social = result;
  $("social-reader").textContent = result.text;
  scrambleInto($("social-lens"), result.scraped);
  $("social-copy").disabled = false;
  $("social-line").innerHTML = "";
  const strong = document.createElement("strong");
  strong.textContent = `${fmt.format(result.scrambled)} of ${plural(result.characters, "character")}`;
  $("social-line").append(strong, " scrambled underneath.");
}

$("social-go").addEventListener("click", async () => {
  const text = socialInput.value;
  const options = { ...state.settings.social };
  if (!options.lookalikes && !options.joiners && !options.reorder) {
    toast("Turn on at least one layer to scramble the text.", true);
    return;
  }
  const button = $("social-go");
  button.disabled = true;
  try {
    const result = await call("obscure_social", { text, options });
    showSocial(result);
    loadRecent("social");
    await call("copy_text", { text: result.text });
    toast("Copied. Paste it into your post.");
  } catch {
    /* already shown */
  } finally {
    button.disabled = false;
  }
});

$("social-copy").addEventListener("click", async () => {
  if (!state.social) return;
  try {
    await call("copy_text", { text: state.social.text });
    toast("Copied. Paste it into your post.");
  } catch {
    /* already shown */
  }
});

// ---------- web ----------

const webInput = $("web-input");
const saveWebDraft = debounce(() => setSetting("draft_web", webInput.value), 700);
webInput.addEventListener("input", () => {
  updateCount(webInput, $("web-count"));
  saveWebDraft();
});

function paintWebStyle() {
  for (const b of document.querySelectorAll("#web-style button")) {
    b.setAttribute("aria-checked", String(b.dataset.style === state.settings.webStyle));
  }
}
for (const b of document.querySelectorAll("#web-style button")) {
  b.addEventListener("click", () => {
    state.settings.webStyle = b.dataset.style;
    paintWebStyle();
    setSetting("web_style", b.dataset.style);
  });
}

// Time split: 0 is off, otherwise 2 or 3 frames per letter.
function paintWebSplit() {
  const n = state.settings.webFrames;
  $("web-split").checked = n > 0;
  $("web-frames").hidden = n === 0;
  for (const b of document.querySelectorAll("#web-frames button")) {
    b.setAttribute("aria-checked", String(Number(b.dataset.frames) === n));
  }
}
function setWebFrames(n) {
  state.settings.webFrames = n;
  paintWebSplit();
  setSetting("web_frames", n);
}
$("web-split").addEventListener("change", (e) => setWebFrames(e.target.checked ? 3 : 0));
for (const b of document.querySelectorAll("#web-frames button")) {
  b.addEventListener("click", () => setWebFrames(Number(b.dataset.frames)));
}

$("web-reader-on").addEventListener("change", (e) => {
  state.settings.webReader = e.target.checked;
  setSetting("web_reader", e.target.checked);
});

// The preview shows one frame per screen refresh, like the embed's own script.
// Under reduced motion it shows every frame at once; "Freeze" holds one frame,
// which is what a single screenshot captures.
const preview = { raf: 0, frozen: false };
function stopFrames() {
  cancelAnimationFrame(preview.raf);
  preview.raf = 0;
}
function playFrames(reader) {
  stopFrames();
  const n = reader.children.length;
  let f = Number(reader.dataset.frame ?? 0);
  const tick = () => {
    f = (f + 1) % n;
    reader.dataset.frame = String(f);
    preview.raf = requestAnimationFrame(tick);
  };
  tick();
}
function paintFreeze() {
  const button = $("web-freeze");
  button.textContent = preview.frozen ? (reducedMotion.matches ? "Show full text" : "Play") : "Freeze a frame";
  button.title = preview.frozen ? "" : "Hold one frame: what a single screenshot captures";
}
$("web-freeze").addEventListener("click", () => {
  const reader = $("web-reader");
  preview.frozen = !preview.frozen;
  if (preview.frozen) {
    stopFrames();
    reader.dataset.frame ??= "0";
  } else if (reducedMotion.matches) {
    delete reader.dataset.frame;
  } else {
    playFrames(reader);
  }
  paintFreeze();
});

function paintKeyStatus() {
  const el = $("web-key-status");
  el.textContent = "";
  const s = state.settings;
  const key = s.keysEnabled && state.keys.find((k) => k.id === s.selectedKey);
  if (key) {
    el.append(`Using font key ${key.label ? `“${key.label}” ` : ""}(${key.masked}). `);
  } else {
    el.append("A new font is made for each text. ");
  }
  const link = document.createElement("button");
  link.className = "link";
  link.type = "button";
  link.textContent = key ? "Change key" : "Use a font key";
  link.addEventListener("click", () => showView("keys"));
  el.append(link);
}

function base64ToBytes(b64) {
  const bin = atob(b64);
  const bytes = new Uint8Array(bin.length);
  for (let i = 0; i < bin.length; i++) bytes[i] = bin.charCodeAt(i);
  return bytes;
}

async function showWeb(result) {
  state.web = result;
  const reader = $("web-reader");
  try {
    const face = new FontFace(result.family, base64ToBytes(result.fontBase64));
    await face.load();
    document.fonts.add(face);
    if (state.webFace && state.webFace !== face) document.fonts.delete(state.webFace);
    state.webFace = face;
    reader.style.fontFamily = `"${result.family}", var(--font-read)`;
  } catch (error) {
    reader.style.fontFamily = "";
    toast(`The preview font didn't load (${error}). The embed code is unaffected.`, true);
  }
  stopFrames();
  preview.frozen = false;
  delete reader.dataset.frame;
  const frames = result.frames ?? [];
  reader.classList.toggle("timesplit", frames.length > 1);
  $("web-freeze").hidden = frames.length < 2;
  if (frames.length > 1) {
    reader.replaceChildren(
      ...frames.map((text) => {
        const layer = document.createElement("div");
        layer.textContent = text;
        return layer;
      }),
    );
    if (!reducedMotion.matches) playFrames(reader);
    paintFreeze();
  } else {
    reader.textContent = result.encoded;
  }
  scrambleInto($("web-lens"), result.scraped);
  $("web-codes").textContent = result.codes;
  $("web-outputs").hidden = false;
  $("web-copy").disabled = false;

  const line = $("web-line");
  line.textContent = "";
  const strong = document.createElement("strong");
  strong.textContent = `${plural(result.substituted, "character")} obscured`;
  line.append(strong, ` with a font of ${plural(result.glyphs, "glyph")}.`);
  if (result.unscrambled) {
    line.append(" This text had already been scrambled by Social post, so UnCapture restored the original letters first.");
  }
  const n = result.unsupported;
  if (n > 0) {
    const [is, stays] = n === 1 ? ["isn't", "stays"] : ["aren't", "stay"];
    line.append(` ${plural(n, "character")} ${is} in the font (emoji or other scripts, for example) and ${stays} readable to scrapers.`);
    if (result.keyLabel) line.append(" A font key covers Western European letters only. Turn the key off to protect more alphabets.");
  }
}

$("web-go").addEventListener("click", async () => {
  const button = $("web-go");
  button.disabled = true;
  try {
    const result = await call("obscure_web", { text: webInput.value, style: state.settings.webStyle });
    await showWeb(result);
    loadRecent("web");
    await call("copy_text", { text: result.html });
    toast("Embed code copied. Paste it into an HTML block.");
  } catch {
    /* already shown */
  } finally {
    button.disabled = false;
  }
});

async function webOutput(kind, result) {
  if (!result) return;
  if (kind === "html") {
    await call("copy_text", { text: result.html });
    toast("Embed code copied.");
  } else if (kind === "text") {
    await call("copy_text", { text: result.encoded });
    toast("Text copied. It only displays properly where the font is loaded.");
  } else if (kind === "css") {
    await call("copy_text", { text: result.css });
    toast(`CSS copied. Upload ${result.filename} next to your stylesheet.`);
  } else if (kind === "font") {
    const path = await call("save_font", { fileName: result.filename, fontBase64: result.fontBase64 });
    if (path) toast(`Saved ${result.filename}.`);
  } else if (kind === "page") {
    const path = await call("save_text", { fileName: "protected-text.html", content: result.document });
    if (path) toast("Saved the web page.");
  }
}

for (const b of document.querySelectorAll("[data-web-out]")) {
  b.addEventListener("click", () => webOutput(b.dataset.webOut, state.web).catch(() => {}));
}

// ---------- document ----------

function paintDocOptions() {
  $("doc-rights").checked = state.settings.document.rightsLine;
  $("doc-decoys").checked = state.settings.document.decoys;
  $("doc-shuffle").checked = state.settings.document.shuffle;
}
$("doc-rights").addEventListener("change", (e) => {
  state.settings.document.rightsLine = e.target.checked;
  setSetting("document_rights", e.target.checked);
});
$("doc-decoys").addEventListener("change", (e) => {
  state.settings.document.decoys = e.target.checked;
  setSetting("document_decoys", e.target.checked);
});
$("doc-shuffle").addEventListener("change", (e) => {
  state.settings.document.shuffle = e.target.checked;
  setSetting("document_shuffle", e.target.checked);
});

function fileName(path) {
  return path.split(/[\\/]/).pop();
}

async function protect(path) {
  if (state.docBusy) return;
  state.docBusy = true;
  $("doc-drop").hidden = true;
  $("doc-result").hidden = true;
  $("doc-busy").hidden = false;
  $("doc-busy-text").textContent = `Protecting ${fileName(path)}…`;
  try {
    const result = await call("protect_document", { path, options: state.settings.document });
    if (!result.outputPath) {
      toast("Not saved. The protected copy was discarded.");
      $("doc-drop").hidden = false;
      return;
    }
    state.doc = result;
    const s = result.summary;
    $("doc-name").textContent = fileName(result.outputPath);
    const line = $("doc-line");
    line.textContent = "";
    const strong = document.createElement("strong");
    strong.textContent = `${plural(s.pages, "page")}, ${plural(s.obscured, "character")} redrawn`;
    line.append(strong, ` from ${result.sourceName}.`);
    if (s.dropped > 0) line.append(` ${plural(s.dropped, "character")} the template font can't draw were left out.`);
    $("doc-result").hidden = false;
    toast("Protected PDF saved.");
  } catch {
    $("doc-drop").hidden = false;
  } finally {
    state.docBusy = false;
    $("doc-busy").hidden = true;
  }
}

$("doc-drop").addEventListener("click", async () => {
  const path = await call("pick_document").catch(() => null);
  if (path) protect(path);
});
$("doc-open").addEventListener("click", () => state.doc && call("open_path", { path: state.doc.outputPath }).catch(() => {}));
$("doc-reveal").addEventListener("click", () => state.doc && call("reveal_path", { path: state.doc.outputPath }).catch(() => {}));
$("doc-again").addEventListener("click", () => {
  $("doc-result").hidden = true;
  $("doc-drop").hidden = false;
  $("doc-drop").focus();
});

const isDocument = (p) => /\.(pdf|docx)$/i.test(p);
listen("file-drag", ({ payload }) => {
  const veil = $("drag-veil");
  if (payload.kind === "enter") {
    veil.hidden = !payload.paths.some(isDocument);
    $("doc-drop").classList.toggle("over", !veil.hidden);
  } else {
    veil.hidden = true;
    $("doc-drop").classList.remove("over");
  }
  if (payload.kind === "drop") {
    const path = payload.paths.find(isDocument);
    if (path) {
      showView("document");
      protect(path);
    } else if (payload.paths.length) {
      toast("Drop a PDF or a Word document (.docx).", true);
    }
  }
});

// ---------- your site (Mark + Gate) ----------

const siteBoxes = { blockTraining: "site-training", blockAssistants: "site-assistants", allowSearch: "site-search", challenge: "site-challenge", previews: "site-previews" };

function paintSite(site) {
  $("site-url").value = site.site ?? "";
  $("site-holder").value = site.holder ?? "";
  $("site-open").value = (site.openPaths ?? []).join(" ");
  for (const [name, id] of Object.entries(siteBoxes)) $(id).checked = Boolean(site[name]);
}

function readSite() {
  const site = { site: $("site-url").value.trim(), holder: $("site-holder").value.trim(), openPaths: [$("site-open").value] };
  for (const [name, id] of Object.entries(siteBoxes)) site[name] = $(id).checked;
  return site;
}

function siteFile(file) {
  const card = document.createElement("article");
  card.className = "site-file";
  card.dataset.file = file.name;
  const head = document.createElement("div");
  head.className = "file-head";
  const name = document.createElement("span");
  name.className = "file-name";
  name.textContent = file.name;
  const tag = document.createElement("span");
  tag.className = `layer-tag ${file.layer.toLowerCase()}`;
  tag.textContent = file.layer;
  head.append(name, tag);
  const where = document.createElement("p");
  where.className = "file-where";
  where.textContent = file.location;
  const body = document.createElement("pre");
  body.className = "file-body";
  body.textContent = file.body;
  const buttons = document.createElement("div");
  buttons.className = "output-buttons";
  buttons.append(
    button("Copy", async () => {
      await call("copy_text", { text: file.body });
      toast(`Copied ${file.name}.`);
    }),
    button("Save file", async () => {
      const path = await call("save_text", { fileName: file.name, content: file.body }).catch(() => null);
      if (path) toast(`Saved ${fileName(path)}.`);
    }),
  );
  card.append(head, where, body, buttons);
  return card;
}

function showSiteFiles(view) {
  state.settings.site = view.settings;
  paintSite(view.settings);
  $("site-files").replaceChildren(...view.files.map(siteFile));
  $("site-files").hidden = false;
  $("site-checks").textContent = view.checks;
  $("site-checks-wrap").hidden = false;
  $("site-rotate").hidden = false;
  const line = $("site-line");
  line.textContent = "";
  const strong = document.createElement("strong");
  strong.textContent = `${plural(view.files.length, "file")} for ${view.origin}.`;
  line.append(strong, " Add the Mark files first, then the Gate.");
}

async function makeSiteFiles(rotateSecret = false) {
  const go = $("site-go");
  go.disabled = true;
  try {
    const view = await call("make_site_files", { settings: readSite(), rotateSecret });
    showSiteFiles(view);
    return view;
  } catch {
    $("site-url").focus();
    return null;
  } finally {
    go.disabled = false;
  }
}

$("site-form").addEventListener("submit", async (e) => {
  e.preventDefault();
  if (await makeSiteFiles()) toast("Files ready.");
});
$("site-rotate").addEventListener("click", async () => {
  if (!(await confirmAction("Make a new gate secret? Everyone's 7-day pass stops working, and you'll need to redeploy the gate worker.", "New secret"))) return;
  if (await makeSiteFiles(true)) toast("New secret made. Redeploy the gate worker.");
});

// ---------- history ----------

const MODE_LABEL = { social: "Social", web: "Web", document: "Document" };

function paintHistoryFilter() {
  for (const b of document.querySelectorAll("#history-filter button")) {
    b.setAttribute("aria-checked", String(b.dataset.mode === state.history.mode));
  }
}

async function loadHistory() {
  paintHistoryFilter();
  const list = $("history-list");
  list.dataset.empty = state.settings.keepHistory
    ? state.history.query
      ? "Nothing matches that search."
      : "Nothing here yet. Texts you obscure and documents you protect will appear here."
    : "History is off. Turn it on in Settings to keep what you obscure.";
  const items = await call("list_history", { query: state.history.query, mode: state.history.mode || null }).catch(() => []);
  state.history.items = items;
  list.textContent = "";
  for (const item of items) {
    const li = document.createElement("li");
    const button = document.createElement("button");
    button.type = "button";
    button.className = "history-item";
    button.setAttribute("aria-current", String(item.id === state.history.selected));
    const title = document.createElement("span");
    title.className = "h-title";
    title.textContent = item.title;
    const meta = document.createElement("span");
    meta.className = "h-meta";
    const tag = document.createElement("span");
    tag.className = `tag ${item.mode}`;
    tag.textContent = MODE_LABEL[item.mode];
    meta.append(tag, relativeDate(item.createdAt));
    button.append(title, meta);
    button.addEventListener("click", () => openHistory(item.id));
    li.append(button);
    list.append(li);
  }
  if (state.history.selected && !items.some((i) => i.id === state.history.selected)) {
    state.history.selected = null;
    $("history-detail").textContent = "";
  }
}

function button(label, onClick, className = "quiet") {
  const b = document.createElement("button");
  b.type = "button";
  b.className = className;
  b.textContent = label;
  b.addEventListener("click", onClick);
  return b;
}

async function openHistory(id) {
  const detail = await call("get_history", { id }).catch(() => null);
  if (!detail) return;
  state.history.selected = id;
  for (const el of document.querySelectorAll(".history-item")) el.setAttribute("aria-current", "false");
  const index = state.history.items.findIndex((i) => i.id === id);
  document.querySelectorAll(".history-item")[index]?.setAttribute("aria-current", "true");

  const root = $("history-detail");
  root.textContent = "";
  const h = document.createElement("h2");
  h.textContent = detail.title;
  const meta = document.createElement("p");
  meta.className = "meta";
  const when = new Date(detail.createdAt * 1000).toLocaleString();
  const buttons = document.createElement("div");
  buttons.className = "output-buttons";

  if (detail.mode === "social") {
    meta.textContent = `${sentence(`Social post, ${when}`)} ${fmt.format(detail.stats?.scrambled ?? 0)} of ${plural(detail.stats?.characters ?? 0, "character")} scrambled.`;
    buttons.append(
      button("Copy obscured text", async () => {
        await call("copy_text", { text: detail.output });
        toast("Copied.");
      }),
      button("Edit again", () => {
        socialInput.value = detail.input;
        updateCount(socialInput, $("social-count"));
        saveSocialDraft();
        showView("social");
        socialInput.focus();
      }),
    );
  } else if (detail.mode === "web") {
    meta.textContent = `${sentence(`Web page, ${when}`)}${detail.keyLabel ? ` Font key ${detail.keyLabel}.` : " One-off font."}`;
    buttons.append(
      button("Copy embed code", () => webOutput("html", detail.web)),
      button("Save font file", () => webOutput("font", detail.web)),
      button("Save as web page", () => webOutput("page", detail.web)),
      button("Edit again", () => {
        webInput.value = detail.input;
        updateCount(webInput, $("web-count"));
        saveWebDraft();
        showView("web");
        webInput.focus();
      }),
    );
  } else {
    const s = detail.stats ?? {};
    meta.textContent = `${sentence(`Document, ${when}`)} ${plural(s.pages ?? 0, "page")}, ${plural(s.obscured ?? 0, "character")} redrawn. Saved to ${detail.output}`;
    if (detail.exists) {
      buttons.append(
        button("Open PDF", () => call("open_path", { path: detail.output }).catch(() => {})),
        button("Show in folder", () => call("reveal_path", { path: detail.output }).catch(() => {})),
      );
    } else {
      meta.append(" (the file has since been moved or deleted).");
    }
  }
  buttons.append(
    button(
      "Delete",
      async () => {
        if (!(await confirmAction("Delete this entry from your history?"))) return;
        await call("delete_history", { id });
        state.history.selected = null;
        root.textContent = "";
        loadHistory();
      },
      "quiet danger-text",
    ),
  );

  root.append(h, meta);
  if (detail.mode !== "document") {
    const original = document.createElement("p");
    original.className = "original";
    original.textContent = detail.input;
    root.append(original);
  }
  root.append(buttons);
}

for (const b of document.querySelectorAll("#history-filter button")) {
  b.addEventListener("click", () => {
    state.history.mode = b.dataset.mode;
    loadHistory();
  });
}
$("history-search").addEventListener(
  "input",
  debounce((e) => {
    state.history.query = e.target.value;
    loadHistory();
  }, 250),
);
async function clearHistory() {
  if (!(await confirmAction("Clear your whole history? Saved files on disk are not affected.", "Clear history"))) return;
  const n = await call("clear_history").catch(() => null);
  if (n === null) return;
  state.history.selected = null;
  $("history-detail").textContent = "";
  loadHistory();
  loadRecent("social");
  loadRecent("web");
  toast(n ? `Cleared ${plural(n, "entry", "entries")}.` : "History was already empty.");
}
for (const b of document.querySelectorAll("#history-clear, [data-clear-history]")) b.addEventListener("click", clearHistory);

// ---------- recent ----------
// The last few history entries, on the Social and Web screens themselves.

const RECENT_COUNT = 3;
/** What a scraper drops: the same characters as is_invisible in social.rs. */
const INVISIBLE = /[\u034F\u200B-\u200F\u202A-\u202E\u2060-\u2064\u2066-\u2069\uFEFF]/gu;

async function loadRecent(mode) {
  const items = (await call("list_history", { query: "", mode }).catch(() => [])).slice(0, RECENT_COUNT);
  $(`${mode}-recent`).hidden = items.length === 0;
  $(`${mode}-recent-list`).replaceChildren(
    ...items.map((item) => {
      const title = document.createElement("span");
      title.className = "r-title";
      title.textContent = item.title;
      const when = document.createElement("span");
      when.className = "r-when";
      when.textContent = relativeDate(item.createdAt);
      const b = button("", () => reopen(item.id), "recent-item");
      b.append(title, when);
      const li = document.createElement("li");
      li.append(b);
      return li;
    }),
  );
}

/** Puts an entry back on its own screen: the words and the result. */
async function reopen(id) {
  const detail = await call("get_history", { id }).catch(() => null);
  if (!detail) return;
  if (detail.mode === "social") {
    socialInput.value = detail.input;
    updateCount(socialInput, $("social-count"));
    saveSocialDraft();
    showSocial({
      text: detail.output,
      scraped: detail.output.replace(INVISIBLE, ""),
      characters: detail.stats?.characters ?? 0,
      scrambled: detail.stats?.scrambled ?? 0,
    });
  } else if (detail.web) {
    webInput.value = detail.input;
    updateCount(webInput, $("web-count"));
    saveWebDraft();
    await showWeb(detail.web);
  }
}

// ---------- keys ----------

function applyKeys(view) {
  state.keys = view.keys;
  state.settings.selectedKey = view.selectedKey;
  state.settings.keysEnabled = view.keysEnabled;
  paintKeys();
  paintKeyStatus();
}

function paintKeys() {
  $("keys-enabled").checked = state.settings.keysEnabled;
  const list = $("key-list");
  list.textContent = "";
  for (const key of state.keys) {
    const li = document.createElement("li");
    li.className = `key-row${key.id === state.settings.selectedKey ? " selected" : ""}`;
    const radio = document.createElement("input");
    radio.type = "radio";
    radio.name = "selected-key";
    radio.checked = key.id === state.settings.selectedKey;
    radio.setAttribute("aria-label", `Use ${key.label || key.masked}`);
    radio.addEventListener("change", async () => applyKeys(await call("select_key", { id: key.id })));
    const name = document.createElement("div");
    name.className = "key-name";
    const strong = document.createElement("strong");
    strong.textContent = key.label || "Unnamed key";
    const code = document.createElement("code");
    code.textContent = `${key.masked}, made ${relativeDate(key.createdAt).toLowerCase()}`;
    name.append(strong, code);
    const actions = document.createElement("div");
    actions.className = "output-buttons";
    actions.append(
      button("Copy key", async () => {
        await call("copy_key", { id: key.id });
        toast("Key copied. Keep it somewhere private.");
      }),
      button("Rename", () => {
        const input = document.createElement("input");
        input.type = "text";
        input.maxLength = 60;
        input.value = key.label;
        input.setAttribute("aria-label", "Key name");
        let done = false;
        const finish = async (save) => {
          if (done) return;
          done = true;
          if (save && input.value.trim() !== key.label) applyKeys(await call("rename_key", { id: key.id, label: input.value }).catch(() => ({ keys: state.keys, selectedKey: state.settings.selectedKey, keysEnabled: state.settings.keysEnabled })));
          else paintKeys();
        };
        input.addEventListener("keydown", (ev) => {
          if (ev.key === "Enter") finish(true);
          if (ev.key === "Escape") finish(false);
        });
        input.addEventListener("blur", () => finish(true));
        strong.replaceWith(input);
        input.focus();
        input.select();
      }),
      button(
        "Delete",
        async () => {
          if (!(await confirmAction("Delete this key? Texts made with it keep working, but you can't make new ones with the same font unless you saved the key elsewhere."))) return;
          applyKeys(await call("delete_key", { id: key.id }));
        },
        "quiet danger-text",
      ),
    );
    li.append(radio, name, actions);
    list.append(li);
  }
}

$("keys-enabled").addEventListener("change", async (e) => {
  const view = await call("set_keys_enabled", { enabled: e.target.checked }).catch(() => null);
  if (view) applyKeys(view);
  else e.target.checked = !e.target.checked;
});
$("key-new").addEventListener("submit", async (e) => {
  e.preventDefault();
  const view = await call("create_key", { label: $("key-new-label").value }).catch(() => null);
  if (!view) return;
  $("key-new-label").value = "";
  applyKeys(view);
  toast("Key created and selected.");
});
$("key-import").addEventListener("submit", async (e) => {
  e.preventDefault();
  const view = await call("import_key", { code: $("key-import-code").value, label: $("key-import-label").value }).catch(() => null);
  if (!view) return;
  $("key-import-code").value = "";
  $("key-import-label").value = "";
  applyKeys(view);
  toast("Key added and selected.");
});

// ---------- settings ----------

function paintFont(font) {
  $("font-current").textContent = `${font.label}, ${plural(font.glyphs, "usable character")}`;
  $("font-error").hidden = !font.error;
  $("font-error").textContent = font.error ?? "";
  $("font-bundled").disabled = !font.custom;
}

$("keep-history").addEventListener("change", (e) => {
  state.settings.keepHistory = e.target.checked;
  setSetting("keep_history", e.target.checked);
});
$("notice-enabled").addEventListener("change", (e) => {
  state.settings.noticeEnabled = e.target.checked;
  $("notice-text").disabled = !e.target.checked;
  setSetting("notice_enabled", e.target.checked);
});
const saveNotice = debounce(() => setSetting("notice_text", $("notice-text").value), 500);
$("notice-text").addEventListener("input", saveNotice);
$("notice-reset").addEventListener("click", () => {
  $("notice-text").value = state.defaultNotice;
  setSetting("notice_text", state.defaultNotice);
  toast("Notice reset.");
});
const saveReaderLabel = debounce(() => setSetting("reader_label", $("reader-label").value), 500);
$("reader-label").addEventListener("input", saveReaderLabel);
$("reader-label-reset").addEventListener("click", () => {
  $("reader-label").value = state.defaultReaderLabel;
  setSetting("reader_label", state.defaultReaderLabel);
  toast("Wording reset.");
});
$("font-pick").addEventListener("click", async () => {
  const font = await call("set_template_font", { choice: "pick" }).catch(() => null);
  if (font) {
    paintFont(font);
    if (font.custom) toast(`Now using ${font.label}.`);
  }
});
$("font-bundled").addEventListener("click", async () => {
  const font = await call("set_template_font", { choice: "bundled" }).catch(() => null);
  if (font) {
    paintFont(font);
    toast("Back to the bundled font.");
  }
});

// ---------- start ----------

async function start() {
  const boot = await call("bootstrap");
  state.settings = boot.settings;
  state.keys = boot.keys;
  state.defaultNotice = boot.defaultNotice;
  state.defaultReaderLabel = boot.defaultReaderLabel;

  paintTheme();
  paintTextSize();
  socialInput.value = boot.settings.draftSocial;
  webInput.value = boot.settings.draftWeb;
  updateCount(socialInput, $("social-count"));
  updateCount(webInput, $("web-count"));
  for (const [name, id] of Object.entries(layerIds)) $(id).checked = boot.settings.social[name];
  paintWebStyle();
  paintWebSplit();
  paintKeyStatus();
  paintDocOptions();
  paintSite(boot.settings.site);
  paintKeys();
  paintFont(boot.font);
  $("keep-history").checked = boot.settings.keepHistory;
  $("notice-enabled").checked = boot.settings.noticeEnabled;
  $("notice-text").value = boot.settings.noticeText;
  $("notice-text").disabled = !boot.settings.noticeEnabled;
  $("web-reader-on").checked = boot.settings.webReader;
  $("reader-label").value = boot.settings.readerLabel;
  $("app-version").textContent = `Version ${boot.version}`;
  $("about-text").textContent = `UnCapture ${boot.version}. Your settings, keys and history are stored in ${boot.dataDir}.`;
  if (boot.font.error) toast(boot.font.error, true);
  showView(boot.settings.lastView, { save: false });
}

start();
