"""UnCapture red-team harness: how much of the text each decoder recovers.

  cargo run --release -p uncapture-core --example samples -- <text> target/redteam
  python tests/redteam.py target/redteam [v0.1-web.txt v0.1-web.ttf]

Decoders, cheapest first:
  D1  Unicode normaliser: resolve bidi overrides, strip format characters, NFKC
  D2  per-glyph lookup: render each code point's glyph alone, match it to a template letter
      (what generic font anti-scraping decoders and "lying font" checks do)
  D2b shard-aware: per-glyph containment, then a vote per character position (purpose-built)
  D4  render each character position with the page's own font and match the picture
      (the screenshot route; nothing that renders correctly for people can stop this)

Needs Pillow, numpy and fontTools.
"""
import json
import sys
import unicodedata
from difflib import SequenceMatcher
from pathlib import Path

import numpy as np
from fontTools.ttLib import TTFont
from PIL import Image, ImageDraw, ImageFont

ROOT = Path(__file__).resolve().parents[1]
TEMPLATE = ROOT / "crates" / "uncapture-core" / "fonts" / "LiberationSans-Regular.ttf"
BASIC = ImageFont.Layout.BASIC


def pua(ch):
    return 0xE000 <= ord(ch) < 0xF900


def score(plain, decoded):
    a, b = "".join(plain.split()), "".join(decoded.split())
    return SequenceMatcher(None, a, b, autojunk=False).ratio()


def normalise(text):
    out, i = [], 0
    while i < len(text):
        if text.startswith("⁦‮", i):
            end = text.find("‬⁩", i)
            if end > 0:
                out.append(text[i + 2:end][::-1])
                i = end + 2
                continue
        out.append(text[i])
        i += 1
    text = "".join(c for c in "".join(out) if unicodedata.category(c) != "Cf" and c != "͏")
    return unicodedata.normalize("NFKC", text)


class Fontish:
    def __init__(self, path, px):
        self.path, self.px = path, px
        self.font = ImageFont.truetype(str(path), px, layout_engine=BASIC)
        tt = TTFont(str(path))
        self.upem = tt["head"].unitsPerEm
        cmap, hmtx, glyf = tt.getBestCmap(), tt["hmtx"], tt["glyf"]
        self.adv = {cp: hmtx[name][0] for cp, name in cmap.items()}
        self.xmax = {cp: getattr(glyf[name], "xMax", 0) for cp, name in cmap.items()}

    def advance_px(self, ch):
        return self.adv.get(ord(ch), 0) * self.px / self.upem

    def glyph(self, ch, origin=None):
        width = int(self.px * 3)
        img = Image.new("L", (width, int(self.px * 1.5)), 0)
        x = self.px if origin is None else origin
        ImageDraw.Draw(img).text((x, int(self.px * 1.1)), ch, font=self.font, fill=255, anchor="ls")
        return np.asarray(img, dtype=np.float32) / 255.0


def letters_of(plain, template):
    return sorted({c for c in plain if not c.isspace() and ord(c) in template.adv})


def d2_lookup(encoded, font_path, letters):
    tpl, fnt = Fontish(TEMPLATE, 64), Fontish(font_path, 64)
    refs = {c: tpl.glyph(c) for c in letters}
    cache = {}
    out = []
    for ch in normalise(encoded):
        if pua(ch):
            if ch not in cache:
                g = fnt.glyph(ch)
                cache[ch] = min(letters, key=lambda c: np.abs(refs[c] - g).sum())
            out.append(cache[ch])
        else:
            out.append(ch)
    return "".join(out)


def dilate(mask, r=2):
    out = mask.copy()
    for dy in range(-r, r + 1):
        for dx in range(-r, r + 1):
            out |= np.roll(np.roll(mask, dy, 0), dx, 1)
    return out


def d2b_vote(encoded, font_path, letters):
    tpl, fnt = Fontish(TEMPLATE, 64), Fontish(font_path, 64)
    refs = {c: tpl.glyph(c) > 0.35 for c in letters}
    dil = {c: dilate(m) for c, m in refs.items()}
    cache = {}

    def classify(ch):
        if ch not in cache:
            adv, xmax = fnt.adv.get(ord(ch), 0), fnt.xmax.get(ord(ch), 0)
            post = adv == 0 and xmax <= 0
            img = fnt.glyph(ch)
            if post:
                # drawn back over the previous character: undo its (unknown) advance by aligning ink to the template box
                cols = np.where(img.max(0) > 0.35)[0]
                shift = int(fnt.px) - (cols.min() if cols.size else int(fnt.px))
                img = np.roll(img, shift, 1)
            mask = img > 0.35
            ink = mask.sum()
            best = None
            for c in letters:
                if not ink:
                    break
                cand = (round((mask & dil[c]).sum() / ink, 2), (mask & refs[c]).sum() / max(1, (mask | refs[c]).sum()))
                if best is None or cand > best[0]:
                    best = (cand, c)
            cache[ch] = (adv, post, best[1] if best else None, best[0][0] if best else 0)
        return cache[ch]

    lines = []
    for line in normalise(encoded).split("\n"):
        cells, raw, pen = {}, {}, 0
        for ch in line:
            if not pua(ch):
                raw[pen] = ch
                pen += 1
                continue
            adv, post, letter, weight = classify(ch)
            target = pen - 1 if post else pen
            if letter:
                cells.setdefault(target, {}).setdefault(letter, 0)
                cells[target][letter] += weight
            if adv:
                pen += 1
        lines.append("".join(raw.get(k) or (max(cells[k].items(), key=lambda kv: kv[1])[0] if k in cells else "?") for k in range(pen)))
    return "\n".join(lines)


def d4_render(encoded, font_path, letters):
    """Render each character position with the page's own font and match the picture.

    Shards are grouped by where the renderer draws them (zero-advance shards before a
    carrier land on it, zero-advance shards drawn at negative x land on the previous one),
    then each group is drawn as one string, exactly as a browser would draw it.
    """
    tpl, fnt = Fontish(TEMPLATE, 64), Fontish(font_path, 64)
    refs = {c: tpl.glyph(c) for c in letters}
    lines = []
    for line in normalise(encoded).split(chr(10)):
        clusters, pending = [], ""
        for ch in line:
            if not pua(ch):
                if pending:
                    clusters.append(pending)
                    pending = ""
                clusters.append(ch)
                continue
            adv, xmax = fnt.adv.get(ord(ch), 0), fnt.xmax.get(ord(ch), 0)
            if adv == 0 and xmax <= 0 and clusters and not pending:
                clusters[-1] += ch  # drawn back over the character before
            else:
                pending += ch
                if adv:
                    clusters.append(pending)
                    pending = ""
        if pending:
            clusters.append(pending)
        text = ""
        for cluster in clusters:
            if not any(pua(c) for c in cluster):
                text += cluster
                continue
            img = fnt.glyph(cluster)
            text += min(letters, key=lambda c: np.abs(refs[c] - img).sum())
        lines.append(text)
    return chr(10).join(lines)


def main():
    out = Path(sys.argv[1])
    plain = (out / "plain.txt").read_text(encoding="utf-8")
    template = Fontish(TEMPLATE, 64)
    letters = letters_of(plain, template)
    samples = {}
    if (out / "v01-web.txt").exists():
        samples["v0.1 web (real app output)"] = ((out / "v01-web.txt").read_text(encoding="utf-8"), out / "v01-web.ttf")
    samples["v0.2 shards"] = ((out / "shards.txt").read_text(encoding="utf-8"), out / "shards.ttf")
    report = {}
    for name, (encoded, font) in samples.items():
        report[name] = {
            "D1 normalise": round(score(plain, normalise(encoded)) * 100, 1),
            "D2 per-glyph lookup": round(score(plain, d2_lookup(encoded, font, letters)) * 100, 1),
            "D2b shard-aware vote": round(score(plain, d2b_vote(encoded, font, letters)) * 100, 1),
            "D4 render + match": round(score(plain, d4_render(encoded, font, letters)) * 100, 1),
        }
    (out / "redteam.json").write_text(json.dumps(report, indent=2), encoding="utf-8")
    print(json.dumps(report, indent=2))


if __name__ == "__main__":
    main()
