#!/usr/bin/env bash
# Builds the in-browser demo: the desktop UI (ui/) with site/browser.js standing in
# for the Tauri commands, and the engine compiled to WebAssembly.
#
#   site/build.sh [out-dir]      default: target/site
#
# Needs the wasm32-unknown-unknown target (rustup target add wasm32-unknown-unknown)
# and wasm-bindgen-cli at the same version as the wasm-bindgen crate in Cargo.lock.
# Serve the output over http (any static server); opening index.html as a file won't
# load the worker.
set -euo pipefail

root=$(cd "$(dirname "$0")/.." && pwd)
out=${1:-"$root/target/site"}

# Keep the target_features section wasm-bindgen reads (the workspace release profile strips).
CARGO_PROFILE_RELEASE_STRIP=false cargo build --manifest-path "$root/Cargo.toml" -p uncapture-wasm --release --target wasm32-unknown-unknown --locked

rm -rf "$out"
mkdir -p "$out/pkg" "$out/licenses"
wasm-bindgen --target web --no-typescript --out-dir "$out/pkg" \
  "$root/target/wasm32-unknown-unknown/release/uncapture_wasm.wasm"

cp "$root/ui/styles.css" "$root/ui/app.js" "$root/site/browser.js" "$root/site/worker.js" "$out/"
cp "$root/assets/icon.svg" "$out/favicon.svg"
cp "$root/assets/social-preview.png" "$out/social-preview.png"
cp "$root/LICENSE" "$root/NOTICE" "$root/crates/uncapture-core/fonts/LICENSE_LIBERATION.txt" "$out/licenses/"
touch "$out/.nojekyll"

# index.html: page metadata, and browser.js loaded before app.js (app.js reads
# window.__TAURI__ as it starts).
url="https://fazmin.github.io/UnCapture/"
description="Try UnCapture in your browser: writing people can read but scrapers can't copy. Runs entirely in this tab; nothing is uploaded."
head="<title>UnCapture: try it in your browser</title>\\
<meta name=\"description\" content=\"$description\">\\
<link rel=\"icon\" href=\"favicon.svg\" type=\"image/svg+xml\">\\
<meta property=\"og:title\" content=\"UnCapture\">\\
<meta property=\"og:description\" content=\"$description\">\\
<meta property=\"og:url\" content=\"$url\">\\
<meta property=\"og:image\" content=\"${url}social-preview.png\">\\
<meta name=\"twitter:card\" content=\"summary_large_image\">\\
<script src=\"browser.js\"></script>"
sed "s|<title>UnCapture</title>|$head|" "$root/ui/index.html" > "$out/index.html"
grep -q 'src="browser.js"' "$out/index.html" || { echo "build.sh: couldn't add browser.js to index.html (did its <title> change?)" >&2; exit 1; }

echo "Built the browser demo in $out"
