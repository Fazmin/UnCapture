// Runs UnCapture's engine (crates/uncapture-wasm) off the page's main thread.
// Messages: { id, fn, args } in; { id, ok, value } or { id, ok: false, error, fatal } out.
// "fatal" means WebAssembly trapped (a Rust panic): browser.js then starts a new worker.
import init, * as engine from "./pkg/uncapture_wasm.js";

const ready = init();

self.onmessage = async ({ data: { id, fn, args } }) => {
  try {
    await ready;
    if (fn === "protect_document") {
      const result = engine.protect_document(...args);
      const pdf = result.pdf;
      const summary = JSON.parse(result.summary);
      result.free();
      self.postMessage({ id, ok: true, value: { pdf, summary } }, [pdf.buffer]);
      return;
    }
    if (typeof engine[fn] !== "function" || fn === "default" || fn.startsWith("init")) throw new Error(`Unknown engine call: ${fn}`);
    self.postMessage({ id, ok: true, value: engine[fn](...args) ?? null });
  } catch (error) {
    const fatal = error instanceof WebAssembly.RuntimeError;
    self.postMessage({ id, ok: false, fatal, error: error?.message ?? String(error) });
  }
};
