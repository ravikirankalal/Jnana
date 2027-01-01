#!/usr/bin/env python3
"""Build the Jnana brand kit from one approved mark.

The mark (approved 31 Dec 2026, canvas "Jnana icon, simplified", option A):
an isometric cube of three whole faces. The left face is split into two
columns at its middle; the right column and the whole right face are lit: the
column a query selected, and read as one shape, a J. Geometry is fixed: split
at 0.5, seams 6/208 of the cube's height. Every size is the same drawing.

    python3 brand/source/build.py      # needs fonttools, Pillow, node + playwright

Writes SVG masters, then renders PNG/ICO/ICNS through render.mjs.
"""
import json, math, os, subprocess, sys
from fontTools.pens.svgPathPen import SVGPathPen
from fontTools.pens.transformPen import TransformPen
from fontTools.ttLib import TTFont

HERE = os.path.dirname(os.path.abspath(__file__))
BRAND = os.path.dirname(HERE)
REPO = os.path.dirname(BRAND)
FONTS = os.path.join(REPO, "crates", "ui", "assets", "fonts")
VERSION = "0.1.0-alpha.30"

# ---------------------------------------------------------------- colour
LIGHT = dict(name="light", bg="#F7F7F4", surface="#FBFBF9", chrome="#EFEFEA", muted="#E5E5DF",
             border="#DADAD2", ink="#1E222B", mutedFg="#5B616C", lit="#009E4F", onLit="#0B0B0C",
             scrim="rgba(30,34,43,0.28)")
DARK = dict(name="dark", bg="#191917", surface="#21211F", chrome="#1E1E1C", muted="#2A2A28",
            border="#30302E", ink="#E4E2DC", mutedFg="#A0A09E", lit="#009E4F", onLit="#0B0B0C",
            scrim="rgba(8,9,12,0.55)")
THEMES = (LIGHT, DARK)


# the app's window background (crates/ui/src/themes/jnana.json); newer than Paper
APP_BG = dict(light="#EDEDE8", dark="#191917")

PALETTE = [  # name, light, dark, role (from docs/DESIGN.md and the approved prototype)
    ("Paper", "#F7F7F4", "#191917", "Background, main surface"),
    ("Ink", "#1E222B", "#E4E2DC", "Text, the mark's cube"),
    ("Emerald", "#009E4F", "#009E4F", "Brand accent: the selected column, primary actions"),
    ("Emerald, lines", "#008342", "#009E4F", "The accent as a line or icon: focus ring, borders, underlines"),
    ("Emerald, text", "#006B35", "#00B85C", "The accent as text: links, labels"),
    ("Wash", "#ECECE7", "#252523", "Secondary surfaces: sidebar, gutters"),
    ("Muted ink", "#5B616C", "#A0A09E", "Secondary text, captions"),
    ("Rule", "#DADAD2", "#30302E", "Borders and dividers"),
    ("Verdigris", "#1B655D", "#6AC8BB", "Success"),
    ("Ochre", "#8F5A0D", "#E0AE5C", "Numbers, warning, open transaction"),
    ("Madder", "#B3362F", "#F07C72", "Danger, errors"),
]


def lum(hexc):
    r, g, b = (int(hexc[i:i + 2], 16) / 255 for i in (1, 3, 5))
    f = lambda c: c / 12.92 if c <= 0.04045 else ((c + 0.055) / 1.055) ** 2.4
    return 0.2126 * f(r) + 0.7152 * f(g) + 0.0722 * f(b)


def contrast(a, b):
    la, lb = sorted((lum(a), lum(b)), reverse=True)
    return round((la + 0.05) / (lb + 0.05), 2)


# ---------------------------------------------------------------- the mark (approved, fixed)
COS, SIN = math.cos(math.radians(30)), 0.5
SPLIT = 0.5                                 # the left face's two columns meet at its middle
SEAM = 6 / 208                              # seam width relative to the cube's height
UNIT = 0.15                                 # clear-space unit x, of the cube's height (31.2 on a 208 cube)


def _P(x, y, z):
    return ((x - y) * COS, (x + y) * SIN - z)


def _faces(split=None):
    """The visible faces in unit coordinates (the cube spans 2 units of height,
    centred on 0), each with its role: the top, the left face's two columns,
    the right face."""
    split = SPLIT if split is None else split
    return [([_P(0, 0, 1), _P(1, 0, 1), _P(1, 1, 1), _P(0, 1, 1)], "ink"),
            ([_P(0, 1, 0), _P(split, 1, 0), _P(split, 1, 1), _P(0, 1, 1)], "ink"),
            ([_P(split, 1, 0), _P(1, 1, 0), _P(1, 1, 1), _P(split, 1, 1)], "lit"),
            ([_P(1, 0, 0), _P(1, 1, 0), _P(1, 1, 1), _P(1, 0, 1)], "lit")]


def _inset(poly, d):
    n = len(poly)
    area = sum(poly[i][0] * poly[(i + 1) % n][1] - poly[(i + 1) % n][0] * poly[i][1] for i in range(n))
    s = 1 if area > 0 else -1
    lines = []
    for i in range(n):
        (x1, y1), (x2, y2) = poly[i], poly[(i + 1) % n]
        dx, dy = x2 - x1, y2 - y1; L = math.hypot(dx, dy)
        lines.append(((x1 - dy / L * s * d, y1 + dx / L * s * d), (dx, dy)))
    pts = []
    for i in range(n):
        (p, r), (q, t) = lines[i - 1], lines[i]
        den = r[0] * t[1] - r[1] * t[0]
        u = ((q[0] - p[0]) * t[1] - (q[1] - p[1]) * t[0]) / den
        pts.append((p[0] + r[0] * u, p[1] + r[1] * u))
    return pts


MARK_W = 2 * COS / 2   # mark width relative to its height (height = 2 units in projection)


def mark(cx, cy, h, ink, lit, cls=False, _split=None, seam=SEAM, role=None):
    """The mark centred on (cx, cy) with cube height h. Returns SVG path elements:
    every face, or those of one role ("ink" or "lit").
    (_split exists only to draw a "don't" example in the guide.)"""
    k = h / 2.0
    out = []
    for poly, face_role in _faces(_split):
        if role and face_role != role:
            continue
        pts = _inset([(cx + x * k, cy + y * k) for x, y in poly], seam * h / 2)
        d = "M" + " L".join(f"{x:.2f} {y:.2f}" for x, y in pts) + "Z"
        if cls:
            out.append(f'<path class="{"l" if face_role == "lit" else "i"}" d="{d}"/>')
        else:
            out.append(f'<path fill="{lit if face_role == "lit" else ink}" d="{d}"/>')
    return "".join(out)


def mark_width(h):
    return h * COS


# ---------------------------------------------------------------- type as outlines
class Font:
    def __init__(self, file):
        self.f = TTFont(os.path.join(FONTS, file))
        self.gs = self.f.getGlyphSet(); self.cmap = self.f.getBestCmap()
        self.upm = self.f["head"].unitsPerEm; self.hmtx = self.f["hmtx"]
        self.cap = self.f["OS/2"].sCapHeight / self.upm

    def width(self, text, size, track=0.0):
        s = size / self.upm
        return sum(self.hmtx[self.cmap[ord(c)]][0] * s for c in text) + track * size * (len(text) - 1)

    def path(self, text, size, x, baseline, track=0.0, fill="#000"):
        s = size / self.upm; cx = x; d = []
        for c in text:
            g = self.cmap[ord(c)]
            pen = SVGPathPen(self.gs)
            self.gs[g].draw(TransformPen(pen, (s, 0, 0, -s, cx, baseline)))
            d.append(pen.getCommands())
            cx += self.hmtx[g][0] * s + track * size
        return f'<path fill="{fill}" d="{" ".join(d)}"/>'


SEMI = Font("Inter-SemiBold.ttf")
REG = Font("Inter-Regular.ttf")
MONO = Font("JetBrainsMono-Regular.ttf")
WORD_TRACK = -0.02


def text_c(font, text, size, cx, baseline, fill, track=0.0):
    return font.path(text, size, cx - font.width(text, size, track) / 2, baseline, track, fill)


# ---------------------------------------------------------------- files
def write(rel, content):
    path = os.path.join(BRAND, rel)
    os.makedirs(os.path.dirname(path), exist_ok=True)
    with open(path, "w") as f:
        f.write(content)
    return path


def svg(w, h, body, title="Jnana", bg=None):
    rect = f'<rect width="{w}" height="{h}" fill="{bg}"/>' if bg else ""
    return (f'<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 {w:.0f} {h:.0f}" width="{w:.0f}" height="{h:.0f}" '
            f'role="img" aria-label="{title}"><title>{title}</title>{rect}{body}</svg>\n')


JOBS = []  # render jobs for render.mjs: svg/html -> png


def job(src, out, w, h, transparent=True):
    JOBS.append(dict(src=os.path.join(BRAND, src), out=os.path.join(BRAND, out), w=w, h=h, transparent=transparent))


# ---------------------------------------------------------------- 1. mark
def build_marks():
    H = 208; box = 256
    variants = {
        "jnana-mark": (LIGHT["ink"], LIGHT["lit"]),
        "jnana-mark-dark": (DARK["ink"], DARK["lit"]),
        "jnana-mark-black": ("#000000", "#000000"),
        "jnana-mark-white": ("#FFFFFF", "#FFFFFF"),
        "jnana-mark-mono": ("currentColor", "currentColor"),
    }
    for name, (ink, lit) in variants.items():
        write(f"logo/{name}.svg", svg(box, box, mark(128, 128, H, ink, lit)))
        if name != "jnana-mark-mono":
            for s in (1024, 512, 256, 64, 32, 16):
                job(f"logo/{name}.svg", f"logo/png/{name}-{s}.png", s, s)


# ---------------------------------------------------------------- 2. wordmark and lockups
def lockup_h(t, pad=0):
    H = 208
    unit = UNIT * H  # 31.2: the clear-space unit x
    cap = 0.46 * H; size = cap / SEMI.cap
    gap = 2 * unit
    mw = mark_width(H); tw = SEMI.width("Jnana", size, WORD_TRACK)
    W = pad * 2 + mw + gap + tw; Ht = pad * 2 + H
    cy = pad + H / 2
    body = mark(pad + mw / 2, cy, H, t["ink"], t["lit"])
    body += SEMI.path("Jnana", size, pad + mw + gap, cy + cap / 2, WORD_TRACK, t["ink"])
    return W, Ht, body


def lockup_v(t, pad=0):
    H = 208; unit = UNIT * H
    cap = 0.36 * H; size = cap / SEMI.cap
    tw = SEMI.width("Jnana", size, WORD_TRACK)
    gap = 2 * unit
    W = pad * 2 + max(mark_width(H), tw); Ht = pad * 2 + H + gap + cap
    body = mark(W / 2, pad + H / 2, H, t["ink"], t["lit"])
    body += text_c(SEMI, "Jnana", size, W / 2, pad + H + gap + cap, t["ink"], WORD_TRACK)
    return W, Ht, body


def wordmark(t):
    size = 200; cap = SEMI.cap * size
    tw = SEMI.width("Jnana", size, WORD_TRACK)
    return tw, cap, SEMI.path("Jnana", size, 0, cap, WORD_TRACK, t["ink"])


def build_lockups():
    for t in THEMES:
        sfx = "" if t is LIGHT else "-dark"
        W, H, b = lockup_h(t); write(f"logo/jnana-lockup-horizontal{sfx}.svg", svg(W, H, b))
        job(f"logo/jnana-lockup-horizontal{sfx}.svg", f"logo/png/jnana-lockup-horizontal{sfx}.png", 1200, round(1200 * H / W))
        W, H, b = lockup_v(t); write(f"logo/jnana-lockup-stacked{sfx}.svg", svg(W, H, b))
        job(f"logo/jnana-lockup-stacked{sfx}.svg", f"logo/png/jnana-lockup-stacked{sfx}.png", 800, round(800 * H / W))
        W, H, b = wordmark(t); write(f"logo/jnana-wordmark{sfx}.svg", svg(W, H, b))
        job(f"logo/jnana-wordmark{sfx}.svg", f"logo/png/jnana-wordmark{sfx}.png", 1000, round(1000 * H / W))


# ---------------------------------------------------------------- 2b. the app's mark
# jnana_ui::BrandMark draws the mark from these files (crates/ui/assets/brand),
# each a layer filled black that the app tints: the cube ("ink") and the
# selected column ("lit"). mark-* is the brand drawing; mark-wide-* and
# mark-even-* are the drawing the app's rail uses, every line 10.5 wide on a
# 208 cube so that the lines hold at 28 px. (Wide and Even differed while the
# mark had rows; they are one drawing now and keep their names for the app.)
WIDE_SEAM = 10.5 / 208


def build_app_assets():
    out = os.path.join(REPO, "crates", "ui", "assets", "brand")
    w = mark_width(208)
    head = (f'<svg xmlns="http://www.w3.org/2000/svg" viewBox="{128 - w / 2:.3f} 24 {w:.3f} 208" '
            f'width="{w:.3f}" height="208">')
    for prefix, seam in (("mark-", SEAM), ("mark-wide-", WIDE_SEAM), ("mark-even-", WIDE_SEAM)):
        for role in ("ink", "lit"):
            paths = mark(128, 128, 208, "#000", "#000", seam=seam, role=role)
            with open(os.path.join(out, f"{prefix}{role}.svg"), "w") as f:
                f.write(head + paths + "</svg>\n")


# ---------------------------------------------------------------- 3. app icons
def tile(size, t, radius, inset, mark_h, border=True):
    x = inset; w = size - 2 * inset
    stroke = f' stroke="{LIGHT["border"]}" stroke-width="{size / 512:.2f}"' if border else ""
    body = f'<rect x="{x}" y="{x}" width="{w}" height="{w}" rx="{radius}" fill="{t["bg"]}"{stroke}/>'
    body += mark(size / 2, size / 2, mark_h, t["ink"], t["lit"])
    return svg(size, size, body)


# The app icon (canvas "Jnana icon, simplified", board "Construction", 31 Dec
# 2026): on Apple's 1024 grid, the hexagon 600 tall on the 824 body, centred on
# the tile, its corners on a 300 px circle; the Dock's soft shadow. Two tiles (bg
# the tile, ink the cube, lit the selected column), one per mode, as the user
# asked on 1 Jan 2027; each is written to icons/variants/<name>/. Where one
# picture has to serve both modes (ONE_TILE: older macOS, Windows, Linux, a
# phone's home screen) it is the light one: its dark cube holds on a light
# desktop, the whole tile on a dark one.
ICON_TILES = {
    "light": dict(bg="#F7F7F4", ink="#1E222B", lit="#009E4F"),
    # The dark tile keeps #17191E, the value the user gave for it: it is the
    # icon's colour, not one of the app's surfaces (DARK above).
    "dark": dict(bg="#17191E", ink="#E4E2DC", lit="#009E4F"),
}
ONE_TILE = ICON_TILES["light"]
MAC_MARK_H = 600     # the hexagon's height on the 1024 icon


def mac_icon_a(colours, size=1024):
    inset, radius, mark_h = 100, 185, MAC_MARK_H
    w = size - 2 * inset
    # sRGB: in the default linear RGB, 8 bits shift a dark tile (#17191E renders #16161C)
    shadow = ('<defs><filter id="dock" x="-10%" y="-10%" width="120%" height="125%" color-interpolation-filters="sRGB">'
              '<feDropShadow dx="0" dy="12" stdDeviation="14" flood-color="#000" flood-opacity="0.28"/></filter></defs>')
    body = shadow + (f'<rect x="{inset}" y="{inset}" width="{w}" height="{w}" rx="{radius}" '
                     f'fill="{colours["bg"]}" filter="url(#dock)"/>')
    body += mark(size / 2, size / 2, mark_h, colours["ink"], colours["lit"])
    return svg(size, size, body)


# The same icon as an Icon Composer document, for macOS 26 and later, which
# masks, lights and shadows it itself: the artwork is flat, with no tile, corner,
# shadow or gloss. The default appearance has the light tile's colours, dark the
# dark tile's; the mono appearances (clear and tinted) have the selected column in
# white and the cube in grey. Every colour is spelled out for dark, because one
# left unsaid is one macOS derives itself. script/macos-icon.sh compiles it.
MONO_CUBE, MONO_LIT = "extended-gray:0.65000,1.00000", "extended-gray:1.00000,1.00000"


def _srgb(hexc):
    r, g, b = (int(hexc[i:i + 2], 16) / 255 for i in (1, 3, 5))
    return f"srgb:{r:.5f},{g:.5f},{b:.5f},1.00000"


def _layer_svg(role):
    """The faces of one role on a 1024 canvas that is the whole tile. The mark
    keeps mac_icon_a's size relative to its 824 tile."""
    size, k = 1024, 1024 / 824
    cx, cy, h = size / 2, size / 2, MAC_MARK_H * k
    paths = []
    for poly, face in _faces():
        if face != role:
            continue
        pts = _inset([(cx + x * h / 2, cy + y * h / 2) for x, y in poly], SEAM * h / 2)
        paths.append('<path fill="#000" d="M' + " L".join(f"{x:.2f} {y:.2f}" for x, y in pts) + 'Z"/>')
    return (f'<svg xmlns="http://www.w3.org/2000/svg" width="{size}" height="{size}" '
            f'viewBox="0 0 {size} {size}">{"".join(paths)}</svg>\n')


def mac_icon_composer():
    """icon.json. Groups are listed front to back; each is one plane of glass."""
    def fills(role, mono=None):
        solid = lambda mode: {"solid": _srgb(ICON_TILES[mode][role])}
        out = [{"value": solid("light")}, {"appearance": "dark", "value": solid("dark")}]
        if mono:
            out.append({"appearance": "tinted", "value": {"solid": mono}})
        return out

    def group(name, role, mono, translucent):
        return {
            "layers": [{
                "fill-specializations": fills(role, mono),
                "glass": True,
                "image-name": f"{name}.svg",
                "name": name,
            }],
            "lighting": "individual",
            "name": name,
            "shadow": {"kind": "neutral", "opacity": 0.5},
            "specular": True,
            "translucency": {"enabled": translucent, "value": 0.2},
        }

    return {
        "fill-specializations": fills("bg"),
        "groups": [group("Found", "lit", MONO_LIT, True), group("Cube", "ink", MONO_CUBE, False)],
        "supported-platforms": {"squares": "shared"},
    }


def build_mac_icon_composer():
    root = "icons/macos/Jnana.icon"
    write(f"{root}/icon.json", json.dumps(mac_icon_composer(), indent=2) + "\n")
    write(f"{root}/Assets/Found.svg", _layer_svg("lit"))
    write(f"{root}/Assets/Cube.svg", _layer_svg("ink"))


def build_icons():
    build_mac_icon_composer()
    # macOS: 1024 canvas, 824 body (Apple's grid), continuous-corner radius ≈ 22.5%.
    # Jnana.icns, what the bundle has for macOS before 26, is the light one.
    mac_sizes = (16, 32, 64, 128, 256, 512, 1024)
    for sfx, mode in (("", "light"), ("-dark", "dark")):
        write(f"icons/macos/jnana-macos{sfx}.svg", mac_icon_a(ICON_TILES[mode]))
        for s in mac_sizes:
            job(f"icons/macos/jnana-macos{sfx}.svg", f"icons/macos/png{sfx}/jnana-{s}.png", s, s)
    for name, colours in ICON_TILES.items():
        write(f"icons/variants/{name}/jnana.svg", mac_icon_a(colours))
        for s in mac_sizes:
            job(f"icons/variants/{name}/jnana.svg", f"icons/variants/{name}/png/jnana-{s}.png", s, s)
    # Windows and Linux: a full-canvas rounded square, ONE_TILE with a border, so that it
    # holds on a light taskbar too. The -light files are the same icon under their old name.
    for sfx in ("", "-light"):
        write(f"icons/windows/jnana-windows{sfx}.svg", tile(256, ONE_TILE, 44, 8, 150))
        for s in (16, 24, 32, 48, 64, 128, 256):
            job(f"icons/windows/jnana-windows{sfx}.svg", f"icons/windows/png{sfx}/jnana-{s}.png", s, s)
    write("icons/linux/hicolor/scalable/apps/jnana.svg", tile(256, ONE_TILE, 44, 8, 150))
    for s in (16, 22, 24, 32, 48, 64, 128, 256, 512):
        job("icons/linux/hicolor/scalable/apps/jnana.svg", f"icons/linux/hicolor/{s}x{s}/apps/jnana.png", s, s)


# ---------------------------------------------------------------- 4. web
def build_web():
    # The browser tab: the tile of the system's mode, in one file; favicon.ico, for a
    # browser that takes no SVG, is the light one. The mark is as large on its tile as
    # on the Mac's, so that it reads at 16 px.
    light, dark = ICON_TILES["light"], ICON_TILES["dark"]
    tab_mark = MAC_MARK_H / 824 * 240
    rules = lambda t, edge: f'.t{{fill:{t["bg"]};stroke:{edge}}}.i{{fill:{t["ink"]}}}.l{{fill:{t["lit"]}}}'
    fav = (f'<style>{rules(light, LIGHT["border"])}@media (prefers-color-scheme:dark){{{rules(dark, "none")}}}</style>'
           '<rect class="t" x="8" y="8" width="240" height="240" rx="44"/>' + mark(128, 128, tab_mark, None, None, cls=True))
    write("web/favicon.svg", svg(256, 256, fav))
    write("web/.ico/tile.svg", tile(256, light, 44, 8, tab_mark))
    for s in (16, 32, 48):
        job("web/.ico/tile.svg", f"web/.ico/{s}.png", s, s)
    sq = lambda t, mh: svg(512, 512, f'<rect width="512" height="512" fill="{t["bg"]}"/>' + mark(256, 256, mh, t["ink"], t["lit"]))
    main = ONE_TILE
    write("web/apple-touch-icon.svg", sq(main, 300))
    job("web/apple-touch-icon.svg", "web/apple-touch-icon.png", 180, 180, False)
    write("web/icon-maskable.svg", sq(main, 250))      # mark inside the 80% safe zone
    for s in (192, 512):
        job("web/icon-maskable.svg", f"web/icon-{s}.png", s, s, False)
    write("web/site.webmanifest", json.dumps({
        "name": "Jnana", "short_name": "Jnana", "theme_color": main["bg"], "background_color": main["bg"],
        "icons": [{"src": "icon-192.png", "sizes": "192x192", "type": "image/png", "purpose": "any maskable"},
                  {"src": "icon-512.png", "sizes": "512x512", "type": "image/png", "purpose": "any maskable"}]}, indent=2) + "\n")
    write("web/head.html", '<link rel="icon" href="/favicon.ico" sizes="32x32">\n'
          '<link rel="icon" href="/favicon.svg" type="image/svg+xml">\n'
          '<link rel="apple-touch-icon" href="/apple-touch-icon.png">\n'
          '<link rel="manifest" href="/site.webmanifest">\n'
          f'<meta name="theme-color" media="(prefers-color-scheme: light)" content="{LIGHT["bg"]}">\n'
          f'<meta name="theme-color" media="(prefers-color-scheme: dark)" content="{DARK["bg"]}">\n')


# ---------------------------------------------------------------- 5. applications
TAGLINE = "SQL client for you and your agents."
ABOUT_LINE = "A fast, native SQL client that shows you everything it does."
ENGINES = "PostgreSQL · MySQL / MariaDB · Oracle"


def build_readme_header():
    for t in THEMES:
        sfx = t["name"]
        W, Hh = 1280, 360
        H = 132; cap = 0.46 * H; size = cap / SEMI.cap
        mw = mark_width(H); gap = 2 * UNIT * H; tw = SEMI.width("Jnana", size, WORD_TRACK)
        x0 = (W - (mw + gap + tw)) / 2; cy = 136
        b = mark(x0 + mw / 2, cy, H, t["ink"], t["lit"])
        b += SEMI.path("Jnana", size, x0 + mw + gap, cy + cap / 2, WORD_TRACK, t["ink"])
        b += text_c(REG, TAGLINE, 30, W / 2, 268, t["ink"])
        b += text_c(MONO, ENGINES, 20, W / 2, 316, t["mutedFg"])
        write(f"applications/readme-header-{sfx}.svg", svg(W, Hh, b, "Jnana: " + TAGLINE))
        job(f"applications/readme-header-{sfx}.svg", f"applications/readme-header-{sfx}.png", W * 2, Hh * 2)


def build_social():
    for t in THEMES:
        sfx = t["name"]
        W, Hh = 1280, 640
        b = f'<rect width="{W}" height="{Hh}" fill="{t["bg"]}"/>'
        b += mark(330, 320, 330, t["ink"], t["lit"])
        x = 560
        b += SEMI.path("Jnana", 132, x, 300, WORD_TRACK, t["ink"])
        b += REG.path(TAGLINE, 38, x + 4, 376, 0, t["ink"])
        b += MONO.path(ENGINES, 22, x + 4, 440, 0, t["mutedFg"])
        b += f'<rect x="0" y="{Hh - 10}" width="{W}" height="10" fill="{t["lit"]}"/>'
        write(f"applications/social-preview-{sfx}.svg", svg(W, Hh, b, "Jnana: " + TAGLINE))
        job(f"applications/social-preview-{sfx}.svg", f"applications/social-preview-{sfx}.png", W, Hh, False)


def mock_page(t, inner, w, h):
    # relative to applications/.mock/, so no checkout's path gets into the file
    ff = os.path.relpath(FONTS, os.path.join(BRAND, "applications", ".mock"))
    return f"""<!doctype html><html><head><meta charset="utf-8"><style>
@font-face{{font-family:Inter;src:url({ff}/Inter-Regular.ttf);font-weight:400}}
@font-face{{font-family:Inter;src:url({ff}/Inter-SemiBold.ttf);font-weight:600}}
@font-face{{font-family:JBM;src:url({ff}/JetBrainsMono-Regular.ttf)}}
html,body{{margin:0;width:{w}px;height:{h}px;background:{t['bg']};color:{t['ink']};font:13px/1.45 Inter,sans-serif}}
.mono{{font-family:JBM,monospace}} .muted{{color:{t['mutedFg']}}}
.btn{{display:inline-flex;align-items:center;gap:8px;height:30px;padding:0 14px;border-radius:6px;font-weight:600;font-size:13px;border:1px solid {t['border']};background:{t['surface']};color:{t['ink']}}}
.btn.primary{{background:{t['lit']};border-color:{t['lit']};color:{t['onLit']}}}
kbd{{font:11px JBM,monospace;padding:1px 5px;border-radius:4px;border:1px solid {t['border']};color:{t['mutedFg']}}}
</style></head><body>{inner}</body></html>"""


def build_about_and_first_run():
    for t in THEMES:
        sfx = "light" if t is LIGHT else "dark"
        m = lambda h: f'<svg width="{mark_width(h):.0f}" height="{h}" viewBox="{-mark_width(h)/2:.2f} {-h/2} {mark_width(h):.2f} {h}">{mark(0, 0, h, t["ink"], t["lit"])}</svg>'
        rows = "".join(f'<div style="display:flex;justify-content:space-between;padding:7px 0;border-top:1px solid {t["border"]}"><span class="muted">{k}</span><span{c}>{v}</span></div>'
                       for k, v, c in (("Version", VERSION, ' class="mono"'), ("Engines", "PostgreSQL · MySQL / MariaDB · Oracle", ""),
                                       ("Rendering", "GPU (GPUI)", ""), ("License", "Apache-2.0", "")))
        about = f"""<div style="position:absolute;inset:0;background:{t['scrim']}"></div>
<div style="position:absolute;left:50%;top:50%;transform:translate(-50%,-50%);width:400px;background:{t['surface']};border:1px solid {t['border']};border-radius:10px;padding:28px 28px 20px;box-shadow:0 12px 40px rgba(0,0,0,.18)">
<div style="display:flex;flex-direction:column;align-items:center;gap:12px;text-align:center">{m(72)}
<div style="font-size:20px;font-weight:600;letter-spacing:-0.01em">Jnana</div>
<div class="muted" style="max-width:300px">{ABOUT_LINE}</div></div>
<div style="margin-top:20px">{rows}</div>
<div style="display:flex;justify-content:flex-end;gap:8px;margin-top:18px"><span class="btn">Copy version info</span><span class="btn primary">Close</span></div></div>"""
        write(f"applications/.mock/about-{sfx}.html", mock_page(t, about, 720, 520))
        job(f"applications/.mock/about-{sfx}.html", f"applications/about-{sfx}.png", 720, 520, False)
        first = f"""<div style="height:100%;display:flex;flex-direction:column;align-items:center;justify-content:center;gap:14px;text-align:center">
{m(96)}<div style="font-size:17px;font-weight:600;margin-top:6px">No connections yet</div>
<div class="muted" style="max-width:340px">Jnana connects to PostgreSQL, MySQL, MariaDB and Oracle. Nothing else to install.</div>
<div style="display:flex;gap:8px;margin-top:6px"><span class="btn primary">New connection <kbd style="border-color:transparent;color:inherit;opacity:.8">Ctrl+N</kbd></span></div></div>"""
        write(f"applications/.mock/first-run-{sfx}.html", mock_page(t, first, 720, 520))
        job(f"applications/.mock/first-run-{sfx}.html", f"applications/first-run-{sfx}.png", 720, 520, False)
        write(f"applications/splash-{sfx}.svg", svg(720, 520, mark(360, 236, 150, t["ink"], t["lit"])
              + text_c(SEMI, "Jnana", 30, 360, 372, t["ink"], WORD_TRACK), "Jnana", t["bg"]))
        job(f"applications/splash-{sfx}.svg", f"applications/splash-{sfx}.png", 720, 520, False)


# ---------------------------------------------------------------- 6. palette
def build_palette():
    pairs = []
    for t, label in ((LIGHT, "light"), (DARK, "dark")):
        pal = {n: (l if label == "light" else d) for n, l, d, _ in PALETTE}
        bg = pal["Paper"]
        accents = ("Emerald", "Emerald, lines", "Emerald, text")
        for fg in ("Ink", "Muted ink", *accents, "Verdigris", "Ochre", "Madder"):
            pairs.append(dict(theme=label, fg=fg, bg="Paper", ratio=contrast(pal[fg], bg)))
        for fg in accents:
            pairs.append(dict(theme=label, fg=fg, bg="App background", ratio=contrast(pal[fg], APP_BG[label])))
        pairs.append(dict(theme=label, fg="On emerald", bg="Emerald", ratio=contrast(t["onLit"], pal["Emerald"])))
        pairs.append(dict(theme=label, fg="Ink", bg="Wash", ratio=contrast(pal["Ink"], pal["Wash"])))
    data = dict(colors=[dict(name=n, light=l, dark=d, role=r) for n, l, d, r in PALETTE],
                app_background=APP_BG, on_emerald=dict(light=LIGHT["onLit"], dark=DARK["onLit"]), contrast=pairs)
    write("palette/palette.json", json.dumps(data, indent=2) + "\n")
    return data


# ---------------------------------------------------------------- render + pack
def check_mac_icon(path):
    """The tile sits on Apple's grid and everything around it but its shadow is
    clear. A render flattened onto white shows in macOS as a white square with
    the tile inside it (shipped once, 15 Dec to 23 Dec 2026)."""
    from PIL import Image
    alpha = Image.open(path).convert("RGBA").getchannel("A")
    tile = alpha.point(lambda a: 255 if a > 250 else 0).getbbox()
    if alpha.getpixel((0, 0)) != 0 or tile != (100, 100, 924, 924):
        raise SystemExit(f"{path}: not transparent around the tile (opaque area {tile})")


def render_and_pack():
    jobs = os.path.join(HERE, ".jobs.json")
    with open(jobs, "w") as f:
        json.dump(JOBS, f)
    subprocess.run(["node", os.path.join(HERE, "render.mjs"), jobs], check=True)
    os.remove(jobs)
    from PIL import Image
    win = os.path.join(BRAND, "icons", "windows")
    for sfx in ("", "-light"):
        imgs = [Image.open(os.path.join(win, f"png{sfx}", f"jnana-{s}.png")) for s in (256, 128, 64, 48, 32, 24, 16)]
        imgs[0].save(os.path.join(win, f"jnana{sfx}.ico"), sizes=[i.size for i in imgs], append_images=imgs[1:])
    mac = os.path.join(BRAND, "icons", "macos")
    for sfx in ("", "-dark"):
        Image.open(os.path.join(mac, f"png{sfx}", "jnana-1024.png")).save(os.path.join(mac, f"Jnana{sfx}.icns"))
        check_mac_icon(os.path.join(mac, f"Jnana{sfx}.icns"))
    for name in ICON_TILES:
        v = os.path.join(BRAND, "icons", "variants", name)
        Image.open(os.path.join(v, "png", "jnana-1024.png")).save(os.path.join(v, "Jnana.icns"))
        check_mac_icon(os.path.join(v, "Jnana.icns"))
    ico = [Image.open(os.path.join(BRAND, "web", ".ico", f"{s}.png")) for s in (48, 32, 16)]
    ico[0].save(os.path.join(BRAND, "web", "favicon.ico"), sizes=[i.size for i in ico], append_images=ico[1:])
    import shutil
    shutil.rmtree(os.path.join(BRAND, "web", ".ico"))


if __name__ == "__main__":
    build_marks(); build_lockups(); build_app_assets(); build_icons(); build_about_and_first_run()
    build_web(); build_readme_header(); build_social()
    palette = build_palette()
    sys.modules.setdefault("build", sys.modules[__name__])
    import motion
    motion.build_motion()
    if "--svg-only" not in sys.argv:
        render_and_pack()
        motion.pack_motion()
    import guide
    guide.build_guide(palette); guide.build_md(palette)
    print(f"built {len(JOBS)} renders")
