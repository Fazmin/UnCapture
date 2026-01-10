"""Compare each plain block in render-check.png with the Shards block drawn under it."""
import json
import sys

import numpy as np
from PIL import Image

shot, meta = sys.argv[1], json.load(open(sys.argv[2], encoding="utf-8"))
img = np.asarray(Image.open(shot).convert("L"), dtype=np.float32) / 255.0
ink = 1.0 - img
worst_block = 0.0
print(f"{'style':8} {'size':>4}  {'ink px':>7}  {'max diff':>8}  {'px off >25%':>11}  {'share of ink':>12}")
for block in meta["layout"]:
    t, h, w = block["top"], block["height"], meta["width"]
    a = ink[t:t + h, meta["left"]:meta["left"] + w]
    b = ink[block["topB"]:block["topB"] + h, meta["left"]:meta["left"] + w]
    d = np.abs(a - b)
    inked = int((a > 0.05).sum())
    off = int((d > 0.25).sum())
    share = off / max(1, inked)
    worst_block = max(worst_block, share)
    print(f"{block['style']:8} {block['size']:>4}  {inked:>7}  {d.max():>8.3f}  {off:>11}  {share:>12.4%}")
print(f"worst block: {worst_block:.4%} of ink pixels differ by more than 25%")
