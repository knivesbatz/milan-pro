"""Milan Pro brand (1993, Windows 3.1 retail style): builds every file in assets/brand.

    python tools/brand/compose.py              all brand assets into assets/brand
    python tools/brand/compose.py --sheet X    contact sheet of the delivered files, into X (a PNG)
    options: --cache DIR (the still-life renders are kept and reused there), --blender EXE

Needs Python 3 with Pillow and numpy, Blender run headless (`-b --factory-startup`, never a window) for the still
life (tools/brand/render.py), and the Windows fonts Times New Roman, Microsoft Sans Serif and Tahoma. Nothing
third-party ships: the type is rendered into the images.

What makes it 1993 (assets/brand/BRAND.md has the research):
- colour: the 16-colour VGA palette of Windows 3.1 for the icon and every flat colour; pictures are 8-bit, an
  adaptive 256-colour palette (the 16 system colours plus 240 picked from the image) with error diffusion, as
  Photoshop 2.5's Indexed Color > Adaptive > Diffusion made them;
- the still life is ray traced the way desktop renderers of the time did it: one ray through the centre of each
  pixel (jagged edges), point lights with hard shadows, plastic with small white highlights, a mirror ball and a
  checkerboard floor under a navy-to-black backdrop;
- icons are pixel art on the 16 and 32 px grids with a black outline and a one-pixel bevel; the bigger sizes are
  the 32 px icon enlarged by whole pixels;
- panels are Windows 3.1 retail software: a raised silver panel, the picture in a sunken well, "Milan Pro" in navy
  Times New Roman Bold Italic with a hard black shadow, the tag in maroon capitals, etched rules and the dialog
  face drawn without smoothing.
"""
import argparse
import glob
import io
import os
import struct
import subprocess
import sys
import tempfile

import numpy as np
from PIL import Image, ImageDraw, ImageFont

HERE = os.path.dirname(os.path.abspath(__file__))
REPO = os.path.dirname(os.path.dirname(HERE))
BRAND = os.path.join(REPO, "assets", "brand")
FONTS = os.path.join(os.environ.get("WINDIR", r"C:\Windows"), "Fonts")
ICO_SIZES = (16, 20, 24, 32, 40, 48, 64, 96, 128, 256)
WIZARD = ((202, 386), (269, 515), (336, 643), (403, 772), (430, 824))
WIZARD_SMALL = (58, 77, 97, 116, 124)
VERSION = "0.20.0"
TAG = "Nonlinear Editing System"
LEGAL = "\u00a9 2026 Milan Pro Contributors. Milan Pro is open-source software under the MIT licence."

# ----------------------------------------------------------------------------------------------- colour

VGA = {
    "black": "#000000", "maroon": "#800000", "green": "#008000", "olive": "#808000", "navy": "#000080",
    "purple": "#800080", "teal": "#008080", "silver": "#c0c0c0", "grey": "#808080", "red": "#ff0000",
    "lime": "#00ff00", "yellow": "#ffff00", "blue": "#0000ff", "fuchsia": "#ff00ff", "aqua": "#00ffff",
    "white": "#ffffff",
}


def hexrgb(h):
    h = h.lstrip("#")
    return tuple(int(h[i:i + 2], 16) for i in (0, 2, 4))


def _pal_img(cols):
    p = Image.new("P", (1, 1))
    flat = [c for rgb in cols for c in rgb]
    p.putpalette(flat + [0] * (768 - len(flat)))
    return p


VGA_RGB = [hexrgb(v) for v in VGA.values()]


def eight_bit(im, dither=True):
    """The image in 256 colours: the 16 system colours plus an adaptive 240 from the image itself."""
    im = im.convert("RGB")
    ad = im.quantize(240, method=Image.Quantize.MEDIANCUT, dither=Image.Dither.NONE).getpalette()[:240 * 3]
    cols = VGA_RGB + [tuple(ad[i:i + 3]) for i in range(0, len(ad), 3)]
    d = Image.Dither.FLOYDSTEINBERG if dither else Image.Dither.NONE
    return im.quantize(palette=_pal_img(cols), dither=d).convert("RGB")


# ----------------------------------------------------------------------------------------------- type


def ttf(name, px):
    return ImageFont.truetype(os.path.join(FONTS, name), px)


def sans(px=11):
    """The 1992 dialog face (Microsoft Sans Serif), drawn without smoothing like the bitmap font it copies."""
    return ttf("micross.ttf", px)


def sans_bold(px=11):
    return ttf("tahomabd.ttf", px)


def bitmap_text(d, xy, s, fnt, fill="#000000", anchor="la"):
    d.fontmode = "1"
    d.text(xy, s, font=fnt, fill=fill, anchor=anchor)
    d.fontmode = "L"


# ----------------------------------------------------------------------------------------------- icon


def _disc(n, cx, cy, r):
    yy, xx = np.mgrid[0:n, 0:n].astype(np.float32) + 0.5
    return (xx - cx) ** 2 + (yy - cy) ** 2 <= r * r


def _tri(n, pts):
    yy, xx = np.mgrid[0:n, 0:n].astype(np.float32) + 0.5
    (x0, y0), (x1, y1), (x2, y2) = pts

    def side(ax, ay, bx, by):
        return (bx - ax) * (yy - ay) - (by - ay) * (xx - ax)

    a, b, c = side(x0, y0, x1, y1), side(x1, y1, x2, y2), side(x2, y2, x0, y0)
    return ((a >= 0) & (b >= 0) & (c >= 0)) | ((a <= 0) & (b <= 0) & (c <= 0))


def _grow(m):
    g = m.copy()
    g[1:, :] |= m[:-1, :]
    g[:-1, :] |= m[1:, :]
    g[:, 1:] |= m[:, :-1]
    g[:, :-1] |= m[:, 1:]
    return g


def _edge(m, dx, dy):
    """Pixels of m whose neighbour at (-dx, -dy) is outside m: (1, 1) the top-left edge, (-1, -1) the
    bottom-right."""
    return m & ~np.roll(np.roll(m, dy, axis=0), dx, axis=1)


def _paint(canvas, mask, name):
    canvas[mask] = hexrgb(VGA[name]) + (255,)


def reel_icon(n):
    """The Milan reel in the 16 VGA colours: a blue flange with a white glint on the upper-left rim and navy on the
    lower right, a navy back flange one step to the right for thickness, five black windows, a silver hub, the
    yellow play wedge (white and olive bevel) in front at the lower right, a black outline round everything."""
    u = n / 32.0
    c = np.zeros((n, n, 4), np.uint8)
    cx, cy, R = 14.0 * u, 14.0 * u, 12.6 * u
    back = _disc(n, cx + max(1.0, 1.6 * u), cy - max(0.0, 0.4 * u), R)
    front = _disc(n, cx, cy, R)
    holes = np.zeros((n, n), bool)
    for k in range(5):
        a = np.radians(90 + 72 * k)
        holes |= _disc(n, cx + np.cos(a) * 0.56 * R, cy - np.sin(a) * 0.56 * R, max(1.0, (0.21 if n < 24 else 0.25) * R))
    hub = _disc(n, cx, cy, max(1.0, 0.21 * R))
    if n == 16:  # on the 16 px grid the windows and hub are placed by hand, each a 2 x 2 block
        holes = np.zeros((n, n), bool)
        hub = np.zeros((n, n), bool)
        for (x, y) in ((6, 2), (3, 5), (9, 5), (4, 9), (8, 9)):
            holes[y:y + 2, x:x + 2] = True
        hub[6:8, 6:8] = True
    spindle = _disc(n, cx, cy, max(0.6, 0.07 * R)) if n >= 24 else np.zeros((n, n), bool)
    w = ([(17.0 * u, 16.5 * u), (17.0 * u, 30.0 * u), (29.5 * u, 23.25 * u)] if n >= 20 else
         [(9.0, 8.5), (9.0, 15.0), (15.0, 11.75)])
    wedge = _tri(n, w)

    _paint(c, back & ~front, "navy")
    face = front & ~holes & ~hub
    _paint(c, face, "blue")
    lit = _edge(front, 1, 1) & face
    if n >= 32:  # a glint on the upper-left rim only, not the whole edge
        yy, xx = np.mgrid[0:n, 0:n] + 0.5
        lit &= (xx - cx) + (yy - cy) < -0.9 * R
    _paint(c, lit, "white")
    _paint(c, _edge(front, -1, -1) & face, "navy")
    _paint(c, holes & front, "black")
    _paint(c, hub, "silver")
    _paint(c, _edge(hub, 1, 1) & hub, "white")
    if n >= 20:
        _paint(c, _edge(hub, -1, -1) & hub, "grey")
    _paint(c, spindle, "black")
    _paint(c, _grow(wedge) & ~wedge, "black")
    _paint(c, wedge, "yellow")
    _paint(c, _edge(wedge, 1, 1) & wedge, "white")
    _paint(c, _edge(wedge, -1, -1) & wedge, "olive")
    body = c[..., 3] > 0
    _paint(c, _grow(body) & ~body, "black")
    return Image.fromarray(c, "RGBA")


def icon_set():
    """Every .ico size: drawn on its own grid up to 64 px, the 32 px drawing enlarged by whole pixels above."""
    out = {}
    for n in ICO_SIZES:
        if n <= 64:
            out[n] = reel_icon(n)
        else:
            k = n // 32
            big = reel_icon(32).resize((32 * k, 32 * k), Image.NEAREST)
            out[n] = Image.new("RGBA", (n, n))
            out[n].paste(big, ((n - big.width) // 2, (n - big.width) // 2))
    return out


# ----------------------------------------------------------------------------------------------- files


def ico_bytes(images):
    """A Windows .ico: 32-bit BMP entries (with the AND mask) below 256 px, a PNG entry at 256 px."""
    entries, blobs = [], []
    for im in images:
        n = im.width
        if n >= 256:
            b = io.BytesIO()
            im.save(b, "PNG", optimize=True)
            data = b.getvalue()
        else:
            px = np.asarray(im.convert("RGBA"), np.uint8)
            bgra = px[::-1, :, [2, 1, 0, 3]].tobytes()
            row = ((n + 31) // 32) * 4
            mask = bytearray()
            for y in range(n - 1, -1, -1):
                rb = bytearray(row)
                for x in range(n):
                    if px[y, x, 3] == 0:
                        rb[x // 8] |= 0x80 >> (x % 8)
                mask += rb
            hdr = struct.pack("<IiiHHIIiiII", 40, n, n * 2, 1, 32, 0, len(bgra) + len(mask), 0, 0, 0, 0)
            data = hdr + bgra + bytes(mask)
        entries.append((n, data))
    out = io.BytesIO()
    out.write(struct.pack("<HHH", 0, 1, len(entries)))
    off = 6 + 16 * len(entries)
    for n, data in entries:
        d = 0 if n >= 256 else n
        out.write(struct.pack("<BBBBHHII", d, d, 0, 0, 1, 32, len(data), off))
        off += len(data)
    for _, data in entries:
        out.write(data)
    return out.getvalue()


def read_ico(path):
    """(size, kind) of every entry, parsed from the directory (kind: 'png' or 'bmp')."""
    b = open(path, "rb").read()
    _, typ, count = struct.unpack_from("<HHH", b, 0)
    assert typ == 1
    out = []
    for i in range(count):
        w, h, _, _, _, bpp, ln, off = struct.unpack_from("<BBBBHHII", b, 6 + 16 * i)
        kind = "png" if b[off:off + 8] == b"\x89PNG\r\n\x1a\n" else "bmp"
        out.append((w or 256, kind, bpp))
    return out


def find_blender(explicit=None):
    if explicit:
        return explicit
    if os.environ.get("BLENDER"):
        return os.environ["BLENDER"]
    pats = [os.path.join(os.environ.get("LOCALAPPDATA", ""), "Programs", "Blender Foundation", "*", "blender.exe"),
            os.path.join(os.environ.get("ProgramFiles", r"C:\Program Files"), "Blender Foundation", "*", "blender.exe")]
    hits = sorted(h for p in pats for h in glob.glob(p))
    if not hits:
        sys.exit("Blender not found: set BLENDER or pass --blender")
    return hits[-1]


# ----------------------------------------------------------------------------------------------- still life


BLENDER = None


def still(w, h, cache):
    """The ray-traced still life at exactly w x h pixels (never resampled: the jagged edges are the point)."""
    os.makedirs(cache, exist_ok=True)
    out = os.path.join(cache, "still1993-%dx%d.png" % (w, h))
    if not os.path.exists(out):
        cmd = [find_blender(BLENDER), "-b", "--factory-startup", "--python", os.path.join(HERE, "render.py"),
               "--", out, str(w), str(h)]
        flags = getattr(subprocess, "CREATE_NO_WINDOW", 0)
        r = subprocess.run(cmd, stdout=subprocess.PIPE, stderr=subprocess.STDOUT, creationflags=flags)
        if r.returncode or not os.path.exists(out):
            sys.stderr.write(r.stdout.decode(errors="replace")[-3000:])
            sys.exit("Blender render failed")
    return eight_bit(Image.open(out))


# ----------------------------------------------------------------------------------------------- style win


def bevel(d, box, raised=True, width=2):
    """Windows 3.1 3-D: white on the top and left, grey (and black outside) on the bottom and right; sunken swaps."""
    x0, y0, x1, y1 = box
    hi, lo = (VGA["white"], VGA["grey"]) if raised else (VGA["grey"], VGA["white"])
    for i in range(width):
        d.line((x0 + i, y0 + i, x1 - i, y0 + i), fill=hi)
        d.line((x0 + i, y0 + i, x0 + i, y1 - i), fill=hi)
        d.line((x0 + i, y1 - i, x1 - i, y1 - i), fill=lo)
        d.line((x1 - i, y0 + i, x1 - i, y1 - i), fill=lo)


def win_panel(w, h):
    im = Image.new("RGB", (w, h), VGA["silver"])
    d = ImageDraw.Draw(im)
    d.rectangle((0, 0, w - 1, h - 1), outline=VGA["black"])
    bevel(d, (1, 1, w - 2, h - 2), True, 2)
    return im, d


def well(im, pic, xy):
    """The picture in a sunken well: grey/white inset with a black inner line."""
    x, y = xy
    d = ImageDraw.Draw(im)
    bevel(d, (x - 3, y - 3, x + pic.width + 2, y + pic.height + 2), False, 2)
    d.rectangle((x - 1, y - 1, x + pic.width, y + pic.height), outline=VGA["black"])
    im.paste(pic, (x, y))


def etched(d, x0, x1, y):
    d.line((x0, y, x1, y), fill=VGA["grey"])
    d.line((x0, y + 1, x1, y + 1), fill=VGA["white"])


def win_word(d, xy, px, anchor="ls"):
    """'Milan Pro' in Times New Roman Bold Italic, navy, with the hard one-step black shadow of the period."""
    f = ttf("timesbi.ttf", px)
    s = max(1, round(px / 28))
    d.text((xy[0] + s, xy[1] + s), "Milan Pro", font=f, fill=VGA["black"], anchor=anchor)
    d.text(xy, "Milan Pro", font=f, fill=VGA["navy"], anchor=anchor)


def gauge(d, box, frac):
    """The Setup gauge: a sunken box filled navy, the percentage centred."""
    x0, y0, x1, y1 = box
    bevel(d, box, False, 1)
    d.rectangle((x0 + 1, y0 + 1, x1 - 1, y1 - 1), fill=VGA["white"])
    fx = x0 + 1 + round((x1 - x0 - 2) * frac)
    d.rectangle((x0 + 1, y0 + 1, fx, y1 - 1), fill=VGA["navy"])
    # The percentage reads navy on white and white on navy: drawn twice, each clipped to its side of the fill.
    im = d._image
    txt = Image.new("L", im.size, 0)
    bitmap_text(ImageDraw.Draw(txt), ((x0 + x1) // 2, (y0 + y1) // 2 + 1), "%d%%" % round(frac * 100), sans(), 255, "mm")
    left = Image.new("L", im.size, 0)
    ImageDraw.Draw(left).rectangle((x0 + 1, y0 + 1, fx, y1 - 1), fill=255)
    from PIL import ImageChops
    im.paste(VGA["white"], mask=ImageChops.multiply(txt, left))
    im.paste(VGA["navy"], mask=ImageChops.subtract(txt, left))


def win_splash(cache, runtime=True):
    W, H = 520, 320
    im, d = win_panel(W, H)
    well(im, still(184, 184, cache), (18, 18))
    win_word(d, (222, 66), 52)
    bitmap_text(d, (225, 80), TAG.upper(), sans_bold(11), VGA["maroon"])
    etched(d, 222, W - 18, 102)
    f = sans()
    bitmap_text(d, (224, 114), "This copy is licensed to:", f)
    bitmap_text(d, (240, 130), "Open-source edition", sans_bold(11))
    bitmap_text(d, (240, 145), "MIT licence, free for any use", f)
    if runtime:  # drawn by src/ui/splash.rs at run time; shown here for review
        bitmap_text(d, (224, 172), "Version " + VERSION, f)
        bitmap_text(d, (224, 190), "Loading plug-ins\u2026", f)
        gauge(d, (224, 206, W - 18, 224), 0.6)
    etched(d, 18, W - 18, 240)
    for i, s in enumerate(["Copyright \u00a9 2026 Milan Pro Contributors.",
                           "Milan Pro is open-source software under the MIT licence.",
                           "OpenFX and After Effects-format plug-ins are the property of their makers."]):
        bitmap_text(d, (20, 252 + 15 * i), s, f)
    return im


def win_about(cache):
    im, d = win_panel(480, 120)
    well(im, still(94, 94, cache), (13, 13))
    win_word(d, (128, 58), 46)
    bitmap_text(d, (131, 72), TAG.upper(), sans_bold(11), VGA["maroon"])
    etched(d, 128, 466, 90)
    bitmap_text(d, (130, 97), "Open-source nonlinear video editor for Windows", sans())
    return im


def win_readme(cache):
    im, d = win_panel(960, 260)
    well(im, still(220, 220, cache), (20, 20))
    win_word(d, (276, 118), 108)
    bitmap_text(d, (282, 136), TAG.upper(), ttf("tahomabd.ttf", 20), VGA["maroon"])
    etched(d, 276, 940, 176)
    bitmap_text(d, (280, 192), "Open-source nonlinear video editor for Windows.", sans())
    bitmap_text(d, (280, 210), "Copyright \u00a9 2026 Milan Pro Contributors. MIT licence.", sans())
    return im


def win_wizard(cache, w, h):
    im, d = win_panel(w, h)
    m = max(10, round(w * 0.07))
    ph = round(h * 0.6)
    well(im, still(w - 2 * m, ph, cache), (m, m))
    px = round(w * 0.19)
    base = m + ph + round(px * 1.4)
    win_word(d, (w // 2, base), px, anchor="ms")
    bitmap_text(d, (w // 2, base + round(px * 0.35)), TAG.upper(), sans_bold(max(9, round(9 * w / 202))),
                VGA["maroon"], "ma")
    small_print(d, w, h)
    return im


def small_print(d, w, h, fill="#000000"):
    f = sans(max(11, round(11 * w / 202)))
    lh = round(15 * max(1.0, w / 202))
    x = max(8, round(w * 0.06))
    bitmap_text(d, (x, h - 2 * lh - 6), "\u00a9 2026 Milan Pro Contributors", f, fill)
    bitmap_text(d, (x, h - lh - 6), "Open source, MIT licence", f, fill)


# ----------------------------------------------------------------------------------------------- files

SVG_HEAD = ('<svg xmlns="http://www.w3.org/2000/svg" width="256" height="256" viewBox="0 0 32 32" '
            'shape-rendering="crispEdges">\n  <!-- Milan Pro: the 32 px icon, one rect per run of pixels (tools/brand). -->\n')


def svg(icon):
    """The 32 px icon as an SVG of pixel runs, so it scales without blurring."""
    a = np.asarray(icon.convert("RGBA"))
    out = [SVG_HEAD]
    for y in range(a.shape[0]):
        x = 0
        while x < a.shape[1]:
            if a[y, x, 3] == 0:
                x += 1
                continue
            c = tuple(a[y, x, :3])
            e = x
            while e + 1 < a.shape[1] and a[y, e + 1, 3] and tuple(a[y, e + 1, :3]) == c:
                e += 1
            out.append('  <rect x="%d" y="%d" width="%d" height="1" fill="#%02x%02x%02x"/>\n' % ((x, y, e - x + 1) + c))
            x = e + 1
    out.append("</svg>\n")
    return "".join(out)


def wordmark(width):
    """'Milan Pro' with the tag under it on a transparent ground, `width` pixels wide."""
    px = round(width * 0.2)
    im = Image.new("RGBA", (width, round(px * 1.75)), (0, 0, 0, 0))
    d = ImageDraw.Draw(im)
    win_word(d, (width // 2, round(px * 1.05)), px, anchor="ms")
    d.text((width // 2, round(px * 1.22)), TAG.upper(), font=ttf("tahomabd.ttf", round(px * 0.19)),
           fill=VGA["maroon"], anchor="ma")
    return im


def corner(icons, s):
    """Setup's corner picture: the icon alone on a transparent ground, at a native size or the 32 enlarged by
    whole pixels."""
    n = max(k for k in (48, 64, 96) if k <= s - 8)
    im = Image.new("RGBA", (s, s), (0, 0, 0, 0))
    im.alpha_composite(icons[n], ((s - n) // 2, (s - n) // 2))
    return im


def save(im, *path):
    full = os.path.join(BRAND, *path)
    os.makedirs(os.path.dirname(full), exist_ok=True)
    im.save(full, optimize=True)


def build(cache):
    icons = icon_set()
    open(os.path.join(BRAND, "milan-pro.ico"), "wb").write(ico_bytes([icons[n] for n in ICO_SIZES]))
    for n in (16, 32):
        save(icons[n], "milan-pro-%d.png" % n)
    save(icons[256], "milan-pro-256.png")
    save(reel_icon(32).resize((512, 512), Image.NEAREST), "milan-pro-512.png")
    open(os.path.join(BRAND, "milan-pro.svg"), "w", newline="\n").write(svg(icons[32]))
    save(wordmark(800), "wordmark-800.png")
    save(win_splash(cache, runtime=False), "splash-520x320.png")
    save(win_about(cache), "about-banner-480x120.png")
    save(win_readme(cache), "readme-banner-960x260.png")
    for w, h in WIZARD:
        save(win_wizard(cache, w, h), "installer", "wizard-%dx%d.png" % (w, h))
    for s in WIZARD_SMALL:
        save(corner(icons, s), "installer", "wizard-small-%d.png" % s)
    got = read_ico(os.path.join(BRAND, "milan-pro.ico"))
    assert [g[0] for g in got] == list(ICO_SIZES), got
    assert all(g[2] == 32 for g in got) and [g[1] for g in got].count("png") == 1, got
    print("wrote assets/brand (%d icon sizes)" % len(got))


def sheet(out, cache):
    """Contact sheet of the delivered files on the teal desktop, with the live splash parts drawn in."""
    files = ["milan-pro-16.png", "milan-pro-32.png", "milan-pro-256.png", "wordmark-800.png", "splash-520x320.png",
             "about-banner-480x120.png", "readme-banner-960x260.png"]
    files += ["installer/wizard-%dx%d.png" % wh for wh in WIZARD] + ["installer/wizard-small-%d.png" % s for s in WIZARD_SMALL]
    W = 2000
    canvas = Image.new("RGB", (W, 4000), VGA["teal"])
    d = ImageDraw.Draw(canvas)
    x, y, row = 16, 16, 0
    for f in files:
        im = Image.open(os.path.join(BRAND, f)).convert("RGBA")
        if x + im.width > W - 16:
            x, y, row = 16, y + row + 30, 0
        bitmap_text(d, (x, y), "%s (%dx%d)" % (f, im.width, im.height), sans(), VGA["white"])
        canvas.paste(Image.alpha_composite(Image.new("RGBA", im.size, hexrgb(VGA["silver"]) + (255,)), im), (x, y + 16))
        x += im.width + 24
        row = max(row, im.height + 16)
    live = win_splash(cache, runtime=True)
    y += row + 30
    bitmap_text(d, (16, y), "splash as the app shows it (version, status, gauge drawn live)", sans(), VGA["white"])
    canvas.paste(live, (16, y + 16))
    canvas.crop((0, 0, W, y + 16 + live.height + 16)).save(out)
    print("wrote", out)


def main():
    global BLENDER
    ap = argparse.ArgumentParser()
    ap.add_argument("--sheet")
    ap.add_argument("--blender")
    ap.add_argument("--cache", default=os.path.join(tempfile.gettempdir(), "milan-brand-renders"))
    a = ap.parse_args()
    BLENDER = a.blender
    if a.sheet:
        sheet(a.sheet, a.cache)
    else:
        build(a.cache)


if __name__ == "__main__":
    main()
