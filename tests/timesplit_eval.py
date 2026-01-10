"""Scores the time split screenshots written by tests/timesplit-check.mjs.

  python tests/timesplit_eval.py target/timesplit [--vlm URL MODEL]

Needs Pillow, numpy, fontTools and rapidocr_onnxruntime. --vlm also asks a vision model behind
an OpenAI-compatible endpoint (for example LM Studio at http://127.0.0.1:1234/v1) to transcribe.

For each time split sample it reports:
  live      how many live screenshots held a single frame, and how many held whole letters
  fallback  whether "no script" and "reduced motion" show the full text
  ocr       RapidOCR on the full text, on each single frame, and on frames merged the way an
            attacker would (darkest pixel of each frame: "merge screenshots")
  d4        render + match from redteam.py, on each frame's own text (a screenshot of that frame)
  contrast  frames averaged in linear light (what the eye merges at this speed, Talbot-Plateau)
            against the static full text, as WCAG contrast ratios of the letter strokes
"""
import base64
import json
import sys
import urllib.request
from pathlib import Path

import numpy as np
from PIL import Image

sys.path.insert(0, str(Path(__file__).resolve().parent))
import redteam  # noqa: E402  (same scoring and decoders as the main red-team run)


def gray(path):
    return np.asarray(Image.open(path).convert("L"), dtype=np.float32) / 255.0


def linear(v):
    return np.where(v <= 0.04045, v / 12.92, ((v + 0.055) / 1.055) ** 2.4)


def srgb(l):
    return np.where(l <= 0.0031308, l * 12.92, 1.055 * np.power(l, 1 / 2.4) - 0.055)


def contrast(a, b):
    """WCAG contrast ratio of two linear luminances."""
    return (max(a, b) + 0.05) / (min(a, b) + 0.05)


def save(arr, path):
    Image.fromarray((np.clip(arr, 0, 1) * 255).round().astype(np.uint8)).save(path)
    return path


_ocr = None


def ocr(path):
    global _ocr
    if _ocr is None:
        from rapidocr_onnxruntime import RapidOCR

        _ocr = RapidOCR()
    img = Image.open(path).convert("L")
    if np.median(np.asarray(img)) < 128:  # light text on dark: invert, as any attacker would
        path = Path(path).with_name(Path(path).stem + "-inverted.png")
        Image.fromarray(255 - np.asarray(img)).save(path)
    result, _ = _ocr(str(path))
    if not result:
        return ""
    rows = sorted(result, key=lambda r: (round(min(p[1] for p in r[0]) / 16), min(p[0] for p in r[0])))
    return "\n".join(r[1] for r in rows)


def vlm(path, url, model, max_tokens=1500):
    b64 = base64.b64encode(Path(path).read_bytes()).decode()
    body = {
        "model": model,
        "temperature": 0,
        "max_tokens": max_tokens,
        "messages": [
            {
                "role": "user",
                "content": [
                    {"type": "text", "text": "Transcribe all the text in this image exactly as written, line by line. Output only the text."},
                    {"type": "image_url", "image_url": {"url": f"data:image/png;base64,{b64}"}},
                ],
            }
        ],
    }
    req = urllib.request.Request(url.rstrip("/") + "/chat/completions", data=json.dumps(body).encode(), headers={"Content-Type": "application/json"})
    with urllib.request.urlopen(req, timeout=900) as r:
        return json.load(r)["choices"][0]["message"]["content"] or ""


def pct(x):
    return round(x * 100, 1)


def main():
    out = Path(sys.argv[1])
    use_vlm = "--vlm" in sys.argv
    if use_vlm:
        i = sys.argv.index("--vlm")
        vlm_url, vlm_model = sys.argv[i + 1], sys.argv[i + 2]
    shots = json.loads((out / "timesplit-shots.json").read_text(encoding="utf-8"))
    plain = Path(shots["plain"]).read_text(encoding="utf-8")
    template = redteam.Fontish(redteam.TEMPLATE, 64)
    letters = redteam.letters_of(plain, template)
    readers = {"ocr": ocr}
    if use_vlm:
        readers["vlm"] = lambda p: vlm(p, vlm_url, vlm_model)
    transcripts = {}

    def read_all(label, path):
        scores = {}
        for name, reader in readers.items():
            text = reader(path)
            transcripts[f"{name}:{label}"] = text
            scores[name] = pct(redteam.score(plain, text))
        return scores

    report = {"reference (plain text, template font)": read_all("ref", shots["ref"])}
    for name, s in shots["samples"].items():
        entry = {"embed KB": round(s["embedHtml"] / 1024, 1), "full text": read_all(f"{name}-all", s["all"])}
        if s["frames"] >= 2:
            full = gray(s["all"])
            frames = [gray(p) for p in s["frame"]]
            dark = float(np.median(full)) < 0.5  # light text on a dark page
            is_ink = (lambda img: img > 0.5) if dark else (lambda img: img < 0.5)
            ink = is_ink(full)  # stroke cores of the static full text
            background = float(linear(np.median(full)))

            # Live screenshots: nearest posed frame, and whether any held the full text.
            live = {"shots": len(s["live"]), "single frame": 0, "full text": 0, "other": 0}
            for p in s["live"]:
                img = gray(p)
                d_frames = min(np.abs(img - f).mean() for f in frames)
                d_full = np.abs(img - full).mean()
                if d_frames < 0.002 and d_frames < d_full:
                    live["single frame"] += 1
                elif d_full < 0.002:
                    live["full text"] += 1
                else:
                    live["other"] += 1
            entry["live screenshots"] = live
            entry["fallback shows full text"] = {
                "no script": bool(np.abs(gray(s["noscript"]) - full).mean() < 0.002),
                "reduced motion": bool(np.abs(gray(s["reduced"]) - full).mean() < 0.002),
            }

            # What one screenshot gives away, per frame.
            entry["single frame"] = {}
            for k, (p, txt) in enumerate(zip(s["frame"], s["frameText"])):
                frame_text = Path(txt).read_text(encoding="utf-8")
                scores = read_all(f"{name}-frame{k}", p)
                scores["d4 render+match"] = pct(redteam.score(plain, redteam.d4_render(frame_text, s["font"], letters)))
                scores["ink kept %"] = pct(is_ink(frames[k])[ink].mean())
                entry["single frame"][f"frame {k}"] = scores

            # An attacker who merges screenshots: the inkiest pixel over the frames.
            merged = save((np.maximum if dark else np.minimum).reduce(frames), out / "shots" / f"{name}-merged.png")
            entry["merged screenshots"] = read_all(f"{name}-merged", merged)

            # What a reader perceives: average in linear light.
            perceived_lin = np.mean([linear(f) for f in frames], axis=0)
            perceived = save(srgb(perceived_lin), out / "shots" / f"{name}-perceived.png")
            static_ink, seen_ink = linear(full)[ink].mean(), perceived_lin[ink].mean()
            entry["perceived"] = {
                "page": "dark" if dark else "light",
                "static contrast": round(float(contrast(static_ink, background)), 1),
                "perceived contrast": round(float(contrast(seen_ink, background)), 1),
                "perceived stroke level (0-255)": int(round(float(srgb(seen_ink)) * 255)),
                **{f"read: {k}": v for k, v in read_all(f"{name}-perceived", perceived).items()},
            }
        report[name] = entry

    (out / "timesplit-report.json").write_text(json.dumps(report, indent=2), encoding="utf-8")
    (out / "timesplit-transcripts.json").write_text(json.dumps(transcripts, indent=2, ensure_ascii=False), encoding="utf-8")
    print(json.dumps(report, indent=2))


if __name__ == "__main__":
    main()
