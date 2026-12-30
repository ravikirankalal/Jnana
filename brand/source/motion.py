"""The loading animation: the found part travels around the cube.

The middle row is a band around the cube's four sides (perimeter 4 units; the
front-left and front-right faces are the visible 0..2). The lit part is 1.5
units long, exactly what the static mark shows (half the front-left face plus
the whole front-right face). It moves at a constant speed, one turn per
DURATION seconds, entering at the left edge, crossing the front corner and
leaving behind the right edge. Frame 0 is the static mark.

Every boundary between ink and lit keeps the mark's seam, so each frame is the
approved drawing with the lit part somewhere else on the band.
"""
import os, shutil
import build as B

DURATION = 2.0      # seconds per turn
FRAMES = 60         # frames per turn (30 fps)
LIT_LEN = 1.5       # length of the lit part, in face widths
START = 0.5         # band position of the lit part's tail in the static mark


def _quad(face, s0, s1, z0, z1):
    """Quad on the middle row between band positions s0..s1 (within one face)."""
    if face == "left":      # y = 1, x = s
        a, b = (s0, 1), (s1, 1)
    else:                   # x = 1, y = 2 - s
        a, b = (1, 2 - s0), (1, 2 - s1)
    return [B._P(a[0], a[1], z0), B._P(b[0], b[1], z0), B._P(b[0], b[1], z1), B._P(a[0], a[1], z1)]


def _intervals(a):
    """Lit intervals on the visible band [0, 2] for tail position a."""
    out = []
    for shift in (-4, 0, 4):
        lo, hi = a + shift, a + shift + LIT_LEN
        lo, hi = max(lo, 0), min(hi, 2)
        if hi > lo:
            out.append((lo, hi))
    return out


def middle_row(a, cx, cy, h, ink, lit, min_px=None):
    """SVG paths for the middle row with the lit part's tail at band position a."""
    k = h / 2.0
    z0 = B.ROW + B.GAP; z1 = z0 + B.ROW
    seam = B.SEAM * h
    min_px = seam * 1.2 if min_px is None else min_px
    parts = []
    lit_iv = _intervals(a % 4)
    for face, f0, f1 in (("left", 0.0, 1.0), ("right", 1.0, 2.0)):
        cuts = sorted({f0, f1, *[max(f0, min(f1, x)) for iv in lit_iv for x in iv]})
        for s0, s1 in zip(cuts, cuts[1:]):
            if s1 - s0 <= 1e-9:
                continue
            mid = (s0 + s1) / 2
            role = "lit" if any(lo <= mid <= hi for lo, hi in lit_iv) else "ink"
            if (s1 - s0) * k * B.COS < min_px:      # too thin to draw cleanly: skip
                continue
            poly = [(cx + x * k, cy + y * k) for x, y in _quad(face, s0, s1, z0, z1)]
            pts = B._inset(poly, seam / 2)
            d = "M" + " L".join(f"{x:.2f} {y:.2f}" for x, y in pts) + "Z"
            parts.append((role, d))
    return parts


def static_parts(cx, cy, h):
    """Every face of the mark except the middle row."""
    k = h / 2.0; out = []
    for i, (poly, role) in enumerate(B._faces()):
        if i in (3, 4, 5):          # the middle row's three faces
            continue
        pts = B._inset([(cx + x * k, cy + y * k) for x, y in poly], B.SEAM * h / 2)
        out.append((role, "M" + " L".join(f"{x:.2f} {y:.2f}" for x, y in pts) + "Z"))
    return out


def animated_svg(box=256, h=208, theme=None):
    """CSS-animated SVG. theme=None follows prefers-color-scheme."""
    cx = cy = box / 2
    if theme is None:
        colours = (f".i{{fill:{B.LIGHT['ink']}}}.l{{fill:{B.LIGHT['lit']}}}"
                   f"@media (prefers-color-scheme:dark){{.i{{fill:{B.DARK['ink']}}}.l{{fill:{B.DARK['lit']}}}}}")
    else:
        colours = f".i{{fill:{theme['ink']}}}.l{{fill:{theme['lit']}}}"
    slot = 100 / FRAMES
    css = (colours +
           f".f{{visibility:hidden;animation:jn {DURATION}s step-end infinite}}"
           f"@keyframes jn{{0%{{visibility:visible}}{slot:.4f}%,100%{{visibility:hidden}}}}"
           "@media (prefers-reduced-motion:reduce){.f{animation:none}.f0{visibility:visible}}")
    body = "".join(f'<path class="{"l" if r == "lit" else "i"}" d="{d}"/>' for r, d in static_parts(cx, cy, h))
    for n in range(FRAMES):
        a = START + 4 * n / FRAMES
        delay = -(FRAMES - n) * DURATION / FRAMES if n else 0
        paths = "".join(f'<path class="{"l" if r == "lit" else "i"}" d="{d}"/>' for r, d in middle_row(a, cx, cy, h, None, None))
        style = f' style="animation-delay:{delay:.4f}s"' if n else ""
        body += f'<g class="f f{n}"{style}>{paths}</g>'
    return (f'<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 {box} {box}" width="{box}" height="{box}" '
            f'role="img" aria-label="Loading"><title>Loading</title><style>{css}</style>{body}</svg>\n')


def frame_svg(n, theme, box=256, h=208, bg=None):
    cx = cy = box / 2; a = START + 4 * n / FRAMES
    col = lambda r: theme["lit"] if r == "lit" else theme["ink"]
    body = f'<rect width="{box}" height="{box}" fill="{bg}"/>' if bg else ""
    body += "".join(f'<path fill="{col(r)}" d="{d}"/>' for r, d in static_parts(cx, cy, h))
    body += "".join(f'<path fill="{col(r)}" d="{d}"/>' for r, d in middle_row(a, cx, cy, h, None, None))
    return f'<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 {box} {box}" width="{box}" height="{box}">{body}</svg>'


def build_motion():
    B.write("motion/jnana-loading.svg", animated_svg())
    B.write("motion/jnana-loading-light.svg", animated_svg(theme=B.LIGHT))
    B.write("motion/jnana-loading-dark.svg", animated_svg(theme=B.DARK))
    for t in B.THEMES:
        for n in range(FRAMES):
            B.write(f"motion/.frames/{t['name']}/{n:02d}.svg", frame_svg(n, t))
            B.job(f"motion/.frames/{t['name']}/{n:02d}.svg", f"motion/.frames/{t['name']}/{n:02d}.png", 256, 256)
    # a filmstrip of key poses for the docs
    poses = [0, 10, 20, 30, 40, 50]
    for t in B.THEMES:
        w = 256 * len(poses)
        body = f'<rect width="{w}" height="256" fill="{t["bg"]}"/>'
        for i, n in enumerate(poses):
            inner = frame_svg(n, t).split(">", 1)[1].rsplit("</svg>", 1)[0]
            body += f'<g transform="translate({i * 256} 0)">{inner}</g>'
        B.write(f"motion/jnana-loading-poses-{t['name']}.svg",
                f'<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 {w} 256" width="{w}" height="256">{body}</svg>\n')
        B.job(f"motion/jnana-loading-poses-{t['name']}.svg", f"motion/jnana-loading-poses-{t['name']}.png", w, 256, False)


def pack_motion():
    from PIL import Image
    ms = int(DURATION * 1000 / FRAMES)
    for t in B.THEMES:
        d = os.path.join(B.BRAND, "motion", ".frames", t["name"])
        frames = [Image.open(os.path.join(d, f"{n:02d}.png")).convert("RGBA") for n in range(FRAMES)]
        frames[0].save(os.path.join(B.BRAND, "motion", f"jnana-loading-{t['name']}.png"), save_all=True,
                       append_images=frames[1:], duration=ms, loop=0, disposal=1, default_image=False)  # APNG
        bgc = tuple(int(t["bg"][i:i + 2], 16) for i in (1, 3, 5)) + (255,)
        flat = []
        for f in frames:
            base = Image.new("RGBA", f.size, bgc); base.alpha_composite(f)
            flat.append(base.convert("RGB").resize((128, 128), Image.LANCZOS).quantize(colors=64))
        flat[0].save(os.path.join(B.BRAND, "motion", f"jnana-loading-{t['name']}.gif"), save_all=True,
                     append_images=flat[1:], duration=ms, loop=0, disposal=2)
    shutil.rmtree(os.path.join(B.BRAND, "motion", ".frames"))
