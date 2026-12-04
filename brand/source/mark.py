#!/usr/bin/env python3
"""Generate the Jnana mark (the found-row stack) as clean SVG.

Three rows of a table stacked into an isometric cube. The middle row stops at
half its length; the part your query found is lit. Geometry is exact 30°
isometric; every seam is a real, equal-width gap (no strokes, masks or text).

    python3 brand/source/mark.py            # writes brand/logo/*.svg
"""
import math, os

C, S = math.cos(math.radians(30)), 0.5
INK, LAPIS = "#1E222B", "#2D56C8"            # light theme: ink, lapis
PAPER_D, LAPIS_D = "#E4E2DC", "#7D9BF0"      # dark theme: ink (paper), lapis
ROWS, SPLIT = 3, 0.5                          # three rows; found part = half a row


def P(x, y, z):
    return ((x - y) * C, (x + y) * S - z)


def faces():
    """Visible faces only, as (polygon, role). role: 'ink' or 'lit'."""
    t = 1 / ROWS
    out = [([P(0, 0, 1), P(1, 0, 1), P(1, 1, 1), P(0, 1, 1)], "ink")]   # top
    for k in range(ROWS):
        z0, z1 = k * t, (k + 1) * t
        found = k == ROWS // 2
        # front-left face (y = 1), split at SPLIT on the found row
        if found:
            out.append(([P(0, 1, z0), P(SPLIT, 1, z0), P(SPLIT, 1, z1), P(0, 1, z1)], "ink"))
            out.append(([P(SPLIT, 1, z0), P(1, 1, z0), P(1, 1, z1), P(SPLIT, 1, z1)], "lit"))
        else:
            out.append(([P(0, 1, z0), P(1, 1, z0), P(1, 1, z1), P(0, 1, z1)], "ink"))
        # front-right face (x = 1)
        out.append(([P(1, 0, z0), P(1, 1, z0), P(1, 1, z1), P(1, 0, z1)], "lit" if found else "ink"))
    return out


def inset(poly, d):
    """Offset a convex polygon inward by d."""
    n = len(poly)
    area = sum(poly[i][0] * poly[(i + 1) % n][1] - poly[(i + 1) % n][0] * poly[i][1] for i in range(n))
    sgn = 1 if area > 0 else -1
    lines = []
    for i in range(n):
        (x1, y1), (x2, y2) = poly[i], poly[(i + 1) % n]
        dx, dy = x2 - x1, y2 - y1
        L = math.hypot(dx, dy)
        nx, ny = -dy / L * sgn, dx / L * sgn            # inward normal
        lines.append(((x1 + nx * d, y1 + ny * d), (dx, dy)))
    pts = []
    for i in range(n):
        (p, r), (q, s) = lines[i - 1], lines[i]
        den = r[0] * s[1] - r[1] * s[0]
        u = ((q[0] - p[0]) * s[1] - (q[1] - p[1]) * s[0]) / den
        pts.append((p[0] + r[0] * u, p[1] + r[1] * u))
    return pts


def svg(seam=9.0, box=256, margin=22, ink=INK, lit=LAPIS, bg=None, title="Jnana"):
    fs = faces()
    xs = [x for p, _ in fs for x, _ in p]
    ys = [y for p, _ in fs for _, y in p]
    w, h = max(xs) - min(xs), max(ys) - min(ys)
    inner = box - 2 * margin - (bg["pad"] * 2 if bg else 0)
    k = inner / max(w, h)
    ox = (box - w * k) / 2 - min(xs) * k
    oy = (box - h * k) / 2 - min(ys) * k
    parts = []
    if bg:
        parts.append(bg["shape"])
    for poly, role in fs:
        pts = inset([(ox + x * k, oy + y * k) for x, y in poly], seam / 2)
        d = "M" + " L".join(f"{x:.2f} {y:.2f}" for x, y in pts) + " Z"
        parts.append(f'<path d="{d}" fill="{lit if role == "lit" else ink}"/>')
    return (f'<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 {box} {box}" role="img" aria-label="{title}">'
            f"<title>{title}</title>{''.join(parts)}</svg>\n")


VARIANTS = {
    # name: kwargs
    "jnana-mark": dict(),                                         # colour, light backgrounds
    "jnana-mark-dark": dict(ink=PAPER_D, lit=LAPIS_D),            # colour, dark backgrounds
    "jnana-mark-mono": dict(ink="currentColor", lit="currentColor"),  # one colour (in-app glyph)
    "jnana-mark-black": dict(ink="#000000", lit="#000000"),
    "jnana-mark-white": dict(ink="#FFFFFF", lit="#FFFFFF"),
    "jnana-mark-small": dict(seam=16, margin=12),                 # 16–32 px cut: wider seams
    "jnana-mark-small-dark": dict(seam=16, margin=12, ink=PAPER_D, lit=LAPIS_D),
}

if __name__ == "__main__":
    out = os.path.join(os.path.dirname(__file__), "..", "logo")
    os.makedirs(out, exist_ok=True)
    for name, kw in VARIANTS.items():
        with open(os.path.join(out, name + ".svg"), "w") as f:
            f.write(svg(**kw))
        print("wrote", name + ".svg")
