"""Draws the Sonem logo and writes every icon file. Run: python assets/make_icons.py (needs Chrome and Pillow)."""
import os, subprocess, tempfile, pathlib
from PIL import Image
A = pathlib.Path(__file__).resolve().parent
CHROME = r"C:\Program Files\Google\Chrome\Application\chrome.exe"
G = lambda i, a, b: f'<linearGradient id="{i}" x1="0" y1="0" x2="1" y2="1"><stop offset="0" stop-color="{a}"/><stop offset="1" stop-color="{b}"/></linearGradient>'
V = lambda i, a, b: f'<linearGradient id="{i}" x1="0" y1="0" x2="0" y2="1"><stop offset="0" stop-color="{a}"/><stop offset="1" stop-color="{b}"/></linearGradient>'
DEFS = G('n', '#4c5f82', '#24324b') + V('w', '#dfe6f2', '#ffffff') + V('b', '#2456cf', '#5f95ff') + V('k', '#33435f', '#4b5d7f')
def r(x, y, w, h, f, rx, e=''): return f'<rect x="{x}" y="{y}" width="{w}" height="{h}" rx="{rx}" fill="{f}" {e}/>'
def doc(vb, body, clip): return f'<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 {vb} {vb}" width="{vb}" height="{vb}"><defs>{DEFS}{clip}</defs>{body}</svg>'
def key(x, w, y1, f, rl, rr):  # flat top (under the frame), round bottom corners
    return f'<path d="M{x} 30H{x+w}V{y1-rr}a{rr} {rr} 0 0 1 -{rr} {rr}H{x+rl}a{rl} {rl} 0 0 1 -{rl} -{rl}z" fill="{f}"/>'
# Full logo: 48 px and up. No filters, so every SVG renderer draws it the same.
b = r(16, 16, 480, 480, 'url(#n)', 118) + '<g clip-path="url(#c)">'
b += key(34, 140, 478, 'url(#w)', 20, 24) + key(186, 140, 478, 'url(#b)', 24, 24) + key(338, 140, 478, 'url(#w)', 24, 20)
for x in (132, 284):  # soft shade beside and under each black key
    for i, o in ((i, .022) for i in range(22, 0, -2)): b += r(x - i + 4, 30, 96 + 2*i, 254 + i + 4, '#16264a', 26 + i, f'fill-opacity="{o}"')
    b += r(x, 0, 96, 282, 'url(#n)', 24) + r(x + 13, 0, 70, 262, 'url(#k)', 16) + r(x + 24, 248, 48, 6, '#fff', 3, 'fill-opacity=".22"')
for x, h in ((212, 38), (246, 78), (280, 52)): b += r(x, 384 - h/2, 20, h, '#fff', 10)
b += '</g>'
big = doc(512, b, '<clipPath id="c"><rect x="34" y="34" width="444" height="444" rx="101"/></clipPath>')
# Small sizes sit exactly on the pixel grid so they stay sharp.
def small(n, keys, blacks, bh, rad, kr):
    s = r(0, 0, n, n, '#2c3b57', rad) + '<g clip-path="url(#c)">'
    for i, (x, w) in enumerate(keys): s += r(x, -4, w, n + 3, '#3f7df5' if i == 1 else '#f7f9fd', kr)
    for x, w in blacks: s += r(x, -4, w, bh + 4, '#2c3b57', kr)
    return doc(n, s + '</g>', f'<clipPath id="c"><rect x="1" y="1" width="{n-2}" height="{n-2}" rx="{rad-1}"/></clipPath>')
S = {16: small(16, [(1,4),(6,4),(11,4)], [(4,3),(9,3)], 9, 4, .8), 24: small(24, [(1,6),(9,6),(17,6)], [(6,4),(14,4)], 14, 6, 1.2), 32: small(32, [(1,9),(12,8),(22,9)], [(8,6),(18,6)], 18, 8, 1.6)}
(A/'sonem.svg').write_text(big, encoding='utf-8'); (A/'sonem-small.svg').write_text(S[24], encoding='utf-8')
def shot(svg, px):
    t = pathlib.Path(tempfile.mkdtemp()); (t/'a.html').write_text(f'<style>*{{margin:0}}svg{{width:{px}px;height:{px}px;display:block}}</style>{svg}', encoding='utf-8')
    subprocess.run([CHROME, '--headless=new', '--disable-gpu', '--hide-scrollbars', f'--user-data-dir={t/"p"}', '--default-background-color=00000000', f'--window-size={px},{px+200}', f'--screenshot={t/"o.png"}', (t/'a.html').as_uri()], capture_output=True, check=True)
    return Image.open(t/'o.png').convert('RGBA').crop((0, 0, px, px))
m = shot(big, 1024); im = {n: m.resize((n, n), Image.LANCZOS) for n in (512, 256, 128, 64, 48)}
for n, s in S.items(): im[n] = shot(s, 960).resize((n, n), Image.BOX)
m.save(A/'sonem-1024.png', optimize=True)
for n in (512, 256, 64, 32, 16): im[n].save(A/f'sonem-{n}.png', optimize=True)
o = sorted(n for n in im if n <= 256)
im[256].save(A/'sonem.ico', sizes=[(n, n) for n in o], append_images=[im[n] for n in o if n != 256])
