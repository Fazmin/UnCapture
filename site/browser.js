// UnCapture in the browser: a stand-in for the desktop app's Rust commands
// (src-tauri/src/commands.rs), so ui/app.js runs unchanged on GitHub Pages.
//
// The engine is the same Rust code compiled to WebAssembly (crates/uncapture-wasm),
// running in a worker so the page stays responsive. Settings, font keys and history
// live in this browser's local storage, the way the desktop app keeps them in its
// local database. Save dialogs become downloads. Nothing is sent anywhere.
//
// Load this as a classic script before app.js: app.js reads window.__TAURI__ at start.
(() => {
  "use strict";

  const PREFIX = "uncapture.";
  const TEXT_SIZES = [80, 90, 100, 110, 120, 135, 150];
  const MAX_DOCUMENT_BYTES = 50 * 1024 * 1024;
  const MAX_INPUT_CHARS = 100_000;
  const RELEASES = "https://github.com/Fazmin/UnCapture/releases";

  // ---------- storage ----------

  function read(name, fallback) {
    try {
      const raw = localStorage.getItem(PREFIX + name);
      return raw === null ? fallback : JSON.parse(raw);
    } catch {
      return fallback;
    }
  }

  function write(name, value) {
    localStorage.setItem(PREFIX + name, JSON.stringify(value));
  }

  /** The key/value settings table, as in the desktop database. */
  const kv = {
    all: () => read("settings", {}),
    get: (key) => kv.all()[key] ?? null,
    set(key, value) {
      const all = kv.all();
      all[key] = String(value);
      write("settings", all);
    },
    remove(key) {
      const all = kv.all();
      delete all[key];
      write("settings", all);
    },
  };

  const flag = (value, fallback) => (value === null ? fallback : value === "1");
  const now = () => Math.floor(Date.now() / 1000);

  // ---------- engine worker ----------

  const engine = (() => {
    let worker = null;
    let seq = 0;
    const pending = new Map();
    let customFont = null; // bytes of a picked template font, re-applied after a restart

    function start() {
      worker = new Worker(new URL("worker.js", document.baseURI), { type: "module" });
      worker.onmessage = ({ data }) => {
        const job = pending.get(data.id);
        if (!job) return;
        pending.delete(data.id);
        if (data.ok) job.resolve(data.value);
        else {
          // A trap leaves the WebAssembly instance unusable: start a fresh one.
          if (data.fatal) restart();
          job.reject(Object.assign(new Error(data.fatal ? "The engine hit a problem with that input and restarted. Try again." : data.error), { fatal: data.fatal }));
        }
      };
      worker.onerror = (event) => {
        event.preventDefault();
        for (const job of pending.values()) job.reject(new Error("The engine stopped unexpectedly. Try again."));
        pending.clear();
        restart();
      };
      if (customFont) send("use_custom_font", [customFont.slice()]).catch(() => {});
    }

    function restart() {
      worker?.terminate();
      start();
    }

    function send(fn, args = [], transfer = []) {
      if (!worker) start();
      const id = ++seq;
      return new Promise((resolve, reject) => {
        pending.set(id, { resolve, reject });
        worker.postMessage({ id, fn, args }, transfer);
      });
    }

    return {
      call: send,
      json: async (fn, args) => JSON.parse(await send(fn, args)),
      setCustomFont(bytes) {
        customFont = bytes;
      },
    };
  })();

  // ---------- files ----------

  /** Files the person picked or dropped, by name (app.js treats the name as a path). */
  const picked = new Map();
  /** Protected PDFs made in this tab, by output name. They're gone after a reload. */
  const outputs = new Map();

  function download(fileName, blob) {
    const url = URL.createObjectURL(blob);
    const a = document.createElement("a");
    a.href = url;
    a.download = fileName;
    document.body.append(a);
    a.click();
    a.remove();
    setTimeout(() => URL.revokeObjectURL(url), 60_000);
  }

  function chooseFile(accept) {
    return new Promise((resolve) => {
      const input = document.createElement("input");
      input.type = "file";
      input.accept = accept;
      input.addEventListener("change", () => resolve(input.files[0] ?? null), { once: true });
      input.addEventListener("cancel", () => resolve(null), { once: true });
      input.click();
    });
  }

  function baseName(path) {
    return String(path).split(/[\\/]/).pop();
  }

  function base64ToBytes(b64) {
    const bin = atob(b64);
    const bytes = new Uint8Array(bin.length);
    for (let i = 0; i < bin.length; i++) bytes[i] = bin.charCodeAt(i);
    return bytes;
  }

  async function copyText(text) {
    try {
      await navigator.clipboard.writeText(text);
      return;
    } catch {
      /* fall back below */
    }
    const area = document.createElement("textarea");
    area.value = text;
    area.setAttribute("readonly", "");
    area.style.cssText = "position:fixed;left:-9999px;top:0;opacity:0";
    document.body.append(area);
    area.select();
    const ok = document.execCommand("copy");
    area.remove();
    if (!ok) throw new Error("Your browser didn't let the page copy automatically. Press the copy button to copy it.");
  }

  // ---------- settings ----------

  function keyRows() {
    return read("keys", []);
  }

  function keyCode(id) {
    return keyRows().find((k) => k.id === id)?.code ?? null;
  }

  function settings() {
    const raw = kv.get("selected_key");
    const selectedKey = raw !== null && keyCode(Number(raw)) ? Number(raw) : null;
    const textSize = Number(kv.get("text_size"));
    const frames = Number(kv.get("web_frames"));
    let site = null;
    try {
      site = JSON.parse(kv.get("site_setup"));
    } catch {
      /* default below */
    }
    const theme = kv.get("theme");
    return {
      theme: theme === "light" || theme === "dark" ? theme : "system",
      textSize: TEXT_SIZES.includes(textSize) ? textSize : 100,
      lastView: kv.get("last_view") ?? "social",
      keepHistory: flag(kv.get("keep_history"), true),
      noticeEnabled: flag(kv.get("notice_enabled"), true),
      noticeText: kv.get("notice_text") ?? defaults.notice,
      keysEnabled: flag(kv.get("keys_enabled"), false) && selectedKey !== null,
      selectedKey,
      webStyle: kv.get("web_style") ?? "regular",
      webFrames: [0, 2, 3].includes(frames) ? frames : 0,
      webReader: flag(kv.get("web_reader"), false),
      readerLabel: kv.get("reader_label") ?? defaults.readerLabel,
      social: {
        lookalikes: flag(kv.get("social_lookalikes"), true),
        joiners: flag(kv.get("social_joiners"), true),
        reorder: flag(kv.get("social_reorder"), true),
      },
      document: {
        decoys: flag(kv.get("document_decoys"), false),
        shuffle: flag(kv.get("document_shuffle"), false),
        rightsLine: flag(kv.get("document_rights"), true),
      },
      site: site ?? { site: "", holder: "", blockTraining: true, blockAssistants: true, allowSearch: true, challenge: true, previews: true, openPaths: [] },
      templatePath: null,
      draftSocial: kv.get("draft_social") ?? "",
      draftWeb: kv.get("draft_web") ?? "",
    };
  }

  function validSetting(key, value) {
    const boolLike = value === "0" || value === "1";
    switch (key) {
      case "last_view":
        return ["social", "web", "document", "site", "history", "keys", "settings"].includes(value);
      case "web_style":
        return ["regular", "bold", "italic", "bold-italic"].includes(value);
      case "web_frames":
        return ["0", "2", "3"].includes(value);
      case "text_size":
        return TEXT_SIZES.includes(Number(value));
      case "keep_history":
      case "notice_enabled":
      case "web_reader":
      case "social_lookalikes":
      case "social_joiners":
      case "social_reorder":
      case "document_decoys":
      case "document_shuffle":
      case "document_rights":
        return boolLike;
      case "notice_text":
        return [...value].length <= 1000;
      case "reader_label":
        return [...value].length <= 80;
      case "draft_social":
      case "draft_web":
        return [...value].length <= MAX_INPUT_CHARS;
      default:
        return false;
    }
  }

  // ---------- keys ----------

  const defaults = { notice: "", readerLabel: "", version: "" };

  async function keyInfos() {
    return Promise.all(
      keyRows().map(async (k) => ({ id: k.id, label: k.label, masked: await engine.call("mask_key", [k.code]), createdAt: k.createdAt })),
    );
  }

  async function keysView() {
    const s = settings();
    return { keys: await keyInfos(), selectedKey: s.selectedKey, keysEnabled: s.keysEnabled };
  }

  function addKey(code, label) {
    const rows = keyRows();
    const existing = rows.find((k) => k.code === code);
    if (existing) return existing.id;
    const id = rows.reduce((max, k) => Math.max(max, k.id), 0) + 1;
    rows.push({ id, code, label, createdAt: now() });
    write("keys", rows);
    return id;
  }

  async function keyBadge(id) {
    const row = keyRows().find((k) => k.id === id);
    if (!row) return null;
    const masked = await engine.call("mask_key", [row.code]);
    return row.label.trim() ? `${row.label} (${masked})` : masked;
  }

  // ---------- history ----------

  function titleOf(text) {
    const line = text.split(/\r?\n/).map((l) => l.trim()).find((l) => l) ?? "Untitled";
    const chars = [...line];
    return chars.length > 90 ? `${chars.slice(0, 90).join("")}…` : line;
  }

  function saveHistory(rows) {
    // Local storage holds a few megabytes. When it's full, drop the oldest entries.
    for (;;) {
      try {
        write("history", rows);
        return;
      } catch (error) {
        if (!rows.length) throw error;
        rows.shift();
      }
    }
  }

  function addHistory(entry) {
    const rows = read("history", []);
    const id = rows.reduce((max, r) => Math.max(max, r.id), 0) + 1;
    rows.push({ id, createdAt: now(), keyLabel: null, family: null, style: null, font: null, ...entry });
    try {
      saveHistory(rows);
    } catch {
      return null;
    }
    return id;
  }

  const rowOf = (r) => ({ id: r.id, mode: r.mode, createdAt: r.createdAt, title: r.title, keyLabel: r.keyLabel, stats: r.stats });

  // ---------- commands ----------

  const commands = {
    async bootstrap() {
      defaults.notice = await engine.call("default_notice");
      defaults.readerLabel = await engine.call("default_reader_label");
      defaults.version = await engine.call("version");
      return {
        settings: settings(),
        keys: await keyInfos(),
        font: await engine.json("font_info"),
        version: `${defaults.version} (browser demo)`,
        defaultNotice: defaults.notice,
        defaultReaderLabel: defaults.readerLabel,
        dataDir: "this browser's local storage",
      };
    },

    set_setting({ key, value }) {
      if (!validSetting(key, value)) throw new Error(`Unknown or invalid setting: ${key}`);
      kv.set(key, value);
    },

    set_theme({ theme }) {
      if (theme === "light" || theme === "dark") kv.set("theme", theme);
      else if (theme === "system") kv.remove("theme");
      else throw new Error("Unknown theme.");
    },

    copy_text: ({ text }) => copyText(text),

    save_text({ fileName, content }) {
      const name = baseName(fileName) || "file.txt";
      download(name, new Blob([content], { type: "text/plain;charset=utf-8" }));
      return name;
    },

    save_font({ fileName, fontBase64 }) {
      download(fileName, new Blob([base64ToBytes(fontBase64)], { type: "font/ttf" }));
      return fileName;
    },

    open_path({ path }) {
      const blob = outputs.get(path);
      if (!blob) throw new Error("That file was made before this page was reloaded. Protect the document again.");
      const url = URL.createObjectURL(blob);
      window.open(url, "_blank", "noopener");
      setTimeout(() => URL.revokeObjectURL(url), 60_000);
    },

    reveal_path({ path }) {
      const blob = outputs.get(path);
      if (!blob) throw new Error("That file was made before this page was reloaded. Protect the document again.");
      download(path, blob);
    },

    async obscure_social({ text, options }) {
      const result = await engine.json("obscure_social", [text, options.lookalikes, options.joiners, options.reorder]);
      const historyId = settings().keepHistory
        ? addHistory({
            mode: "social",
            title: titleOf(text),
            input: text,
            output: result.text,
            stats: { characters: result.characters, scrambled: result.scrambled, options },
          })
        : null;
      return { ...result, historyId };
    },

    async obscure_web({ text, style }) {
      const s = settings();
      const keyId = s.keysEnabled ? s.selectedKey : null;
      const key = keyId === null ? null : keyCode(keyId);
      const notice = s.noticeEnabled ? s.noticeText : null;
      const result = await engine.json("obscure_web", [text, style, key, notice, s.webFrames, s.webReader ? s.readerLabel : null]);
      const keyLabel = keyId === null ? null : await keyBadge(keyId);
      const historyId = s.keepHistory
        ? addHistory({
            mode: "web",
            title: titleOf(text),
            input: text,
            output: result.encoded,
            family: result.family,
            style,
            font: result.fontBase64,
            keyLabel,
            stats: { substituted: result.substituted, unsupported: result.unsupported, glyphs: result.glyphs, frames: result.frames.length, reader: s.webReader },
          })
        : null;
      return { ...result, keyLabel, historyId };
    },

    async pick_document() {
      const file = await chooseFile(".pdf,.docx,application/pdf,application/vnd.openxmlformats-officedocument.wordprocessingml.document");
      if (!file) return null;
      picked.set(file.name, file);
      return file.name;
    },

    async protect_document({ path, options }) {
      const file = picked.get(path);
      if (!file) throw new Error(`Couldn't open ${path}. Choose it again.`);
      if (file.size > MAX_DOCUMENT_BYTES) throw new Error("That file is over 50 MB.");
      const bytes = new Uint8Array(await file.arrayBuffer());
      let protectedDoc;
      try {
        protectedDoc = await engine.call("protect_document", [bytes, file.name, options.decoys, options.shuffle, options.rightsLine], [bytes.buffer]);
      } catch (error) {
        throw new Error(error.fatal ? `Couldn't read ${file.name}. It may be damaged, or use something this version can't handle yet.` : error.message);
      }
      const stem = file.name.replace(/\.[^.]+$/, "") || "document";
      const outputPath = `${stem} (protected).pdf`;
      const blob = new Blob([protectedDoc.pdf], { type: "application/pdf" });
      outputs.set(outputPath, blob);
      download(outputPath, blob);
      const historyId = settings().keepHistory
        ? addHistory({ mode: "document", title: file.name, input: file.name, output: outputPath, stats: protectedDoc.summary })
        : null;
      return { sourceName: file.name, outputPath, summary: protectedDoc.summary, historyId };
    },

    async create_key({ label }) {
      const id = addKey(await engine.call("new_key"), label.trim());
      kv.set("selected_key", id);
      kv.set("keys_enabled", "1");
      return keysView();
    },

    async import_key({ code, label }) {
      const parsed = await engine.call("parse_key", [code]);
      if (!parsed) throw new Error("That key isn't valid. Paste the whole key: 24 letters and numbers.");
      const id = addKey(parsed, label.trim());
      kv.set("selected_key", id);
      kv.set("keys_enabled", "1");
      return keysView();
    },

    select_key({ id }) {
      if (!keyCode(id)) throw new Error("That key no longer exists.");
      kv.set("selected_key", id);
      return keysView();
    },

    async set_keys_enabled({ enabled }) {
      if (enabled && settings().selectedKey === null) {
        kv.set("selected_key", addKey(await engine.call("new_key"), ""));
      }
      kv.set("keys_enabled", enabled ? "1" : "0");
      return keysView();
    },

    rename_key({ id, label }) {
      const rows = keyRows();
      const row = rows.find((k) => k.id === id);
      if (row) row.label = [...label.trim()].slice(0, 60).join("");
      write("keys", rows);
      return keysView();
    },

    delete_key({ id }) {
      write("keys", keyRows().filter((k) => k.id !== id));
      if (settings().selectedKey === null) {
        kv.remove("selected_key");
        kv.set("keys_enabled", "0");
      }
      return keysView();
    },

    copy_key({ id }) {
      const code = keyCode(id);
      if (!code) throw new Error("That key no longer exists.");
      return copyText(code);
    },

    list_history({ query, mode }) {
      const q = query.trim().toLowerCase();
      return read("history", [])
        .filter((r) => !["social", "web", "document"].includes(mode) || r.mode === mode)
        .filter((r) => !q || r.title.toLowerCase().includes(q) || r.input.toLowerCase().includes(q))
        .sort((a, b) => b.createdAt - a.createdAt || b.id - a.id)
        .slice(0, 300)
        .map(rowOf);
    },

    async get_history({ id }) {
      const r = read("history", []).find((h) => h.id === id);
      if (!r) throw new Error("That history entry no longer exists.");
      let web = null;
      if (r.mode === "web" && r.family && r.font) {
        const s = settings();
        const stat = (k) => Number(r.stats?.[k] ?? 0);
        web = await engine.json("rebuild_web", [
          r.family,
          r.style ?? "regular",
          r.output,
          base64ToBytes(r.font),
          stat("frames"),
          s.noticeEnabled ? s.noticeText : null,
          stat("substituted"),
          stat("unsupported"),
          stat("glyphs"),
          r.input,
          r.stats?.reader ? s.readerLabel : null,
        ]);
        web = { ...web, keyLabel: r.keyLabel, historyId: r.id };
      }
      const exists = r.mode === "document" ? outputs.has(r.output) : null;
      return { ...rowOf(r), input: r.input, output: r.output, web, exists };
    },

    delete_history({ id }) {
      saveHistory(read("history", []).filter((r) => r.id !== id));
    },

    clear_history() {
      const n = read("history", []).length;
      write("history", []);
      return n;
    },

    async make_site_files({ settings: site, rotateSecret }) {
      let secret = kv.get("gate_secret");
      if (rotateSecret || !secret || secret.length < 32) {
        secret = await engine.call("new_secret");
        kv.set("gate_secret", secret);
      }
      const view = await engine.json("make_site_files", [JSON.stringify(site), secret]);
      kv.set("site_setup", JSON.stringify(view.settings));
      return view;
    },

    async set_template_font({ choice }) {
      if (choice === "bundled") {
        engine.setCustomFont(null);
        return engine.json("use_bundled_font");
      }
      const file = await chooseFile(".ttf,.otf,font/ttf,font/otf");
      if (!file) return engine.json("font_info");
      const bytes = new Uint8Array(await file.arrayBuffer());
      const info = await engine.json("use_custom_font", [bytes.slice()]);
      engine.setCustomFont(bytes);
      return info;
    },
  };

  async function invoke(command, args = {}) {
    const run = commands[command];
    if (!run) throw `The browser demo doesn't support ${command}.`;
    try {
      return await run(args);
    } catch (error) {
      // Tauri rejects with the plain message; app.js shows it as-is.
      throw error instanceof Error ? error.message : String(error);
    }
  }

  // ---------- drag and drop ----------

  const listeners = new Map();

  function emit(event, payload) {
    for (const handler of listeners.get(event) ?? []) handler({ event, payload });
  }

  const DOC_TYPES = { "application/pdf": "document.pdf", "application/vnd.openxmlformats-officedocument.wordprocessingml.document": "document.docx" };
  const hasFiles = (e) => [...(e.dataTransfer?.types ?? [])].includes("Files");
  let depth = 0;

  window.addEventListener("dragenter", (e) => {
    if (!hasFiles(e)) return;
    e.preventDefault();
    if (depth++ > 0) return;
    // Names aren't readable until the drop, so guess from the types. Unknown types might be documents.
    const paths = [...e.dataTransfer.items].filter((i) => i.kind === "file").map((i) => DOC_TYPES[i.type] ?? (i.type ? "other" : "document.pdf"));
    emit("file-drag", { kind: "enter", paths });
  });
  window.addEventListener("dragover", (e) => {
    if (hasFiles(e)) e.preventDefault();
  });
  window.addEventListener("dragleave", (e) => {
    if (!hasFiles(e) || --depth > 0) return;
    depth = 0;
    emit("file-drag", { kind: "leave", paths: [] });
  });
  window.addEventListener("drop", (e) => {
    if (!hasFiles(e)) return;
    e.preventDefault();
    depth = 0;
    const files = [...e.dataTransfer.files];
    for (const f of files) picked.set(f.name, f);
    emit("file-drag", { kind: "drop", paths: files.map((f) => f.name) });
  });

  window.__TAURI__ = {
    core: { invoke },
    event: {
      listen(event, handler) {
        if (!listeners.has(event)) listeners.set(event, new Set());
        listeners.get(event).add(handler);
        return Promise.resolve(() => listeners.get(event).delete(handler));
      },
    },
  };

  // ---------- wording for the browser ----------

  function adaptPage() {
    const note = document.querySelector(".local-note");
    if (note) {
      note.textContent = "Browser demo. Everything runs in this tab and nothing is uploaded. ";
      const link = document.createElement("a");
      link.className = "link";
      link.href = RELEASES;
      link.target = "_blank";
      link.rel = "noopener noreferrer";
      link.textContent = "Get the desktop app";
      note.append(link);
    }
    const sub = document.querySelector("#doc-drop .drop-sub");
    if (sub) sub.textContent = "or click to choose one. Up to 50 MB. It stays in your browser.";
    relabel(document.body);
    new MutationObserver((changes) => {
      for (const c of changes) for (const n of c.addedNodes) if (n.nodeType === 1) relabel(n);
    }).observe(document.body, { childList: true, subtree: true });
  }

  /** "Show in folder" has no meaning in a browser: it downloads the PDF again instead. */
  function relabel(root) {
    for (const b of [root, ...root.querySelectorAll("button")]) {
      if (b.textContent === "Show in folder") b.textContent = "Download again";
    }
  }

  if (document.readyState === "loading") document.addEventListener("DOMContentLoaded", adaptPage, { once: true });
  else adaptPage();
})();
