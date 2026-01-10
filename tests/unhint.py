"""Write an unhinted copy of a TrueType font (UnCapture's generated fonts carry no hinting either).
  python tests/unhint.py <in.ttf> <out.ttf>"""
import sys

from fontTools.ttLib import TTFont

font = TTFont(sys.argv[1])
for tag in ("fpgm", "prep", "cvt ", "hdmx", "LTSH", "VDMX", "gasp"):
    if tag in font:
        del font[tag]
glyf = font["glyf"]
for name in glyf.keys():
    g = glyf[name]
    if hasattr(g, "program"):
        g.program.fromBytecode(b"")
font.save(sys.argv[2])
