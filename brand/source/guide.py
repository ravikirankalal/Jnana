"""Writes brand/guide.html (the visual brand guide) and brand/BRAND.md.

Called by build.py after the assets exist. Images are referenced by relative
paths inside brand/, so the guide works from the repo and when published.
"""
import os
import build as B

L, D = B.LIGHT, B.DARK


def inline_mark(h, t=None, extra="", **kw):
    w = B.mark_width(h)
    if t is None:
        body = B.mark(0, 0, h, None, None, cls=True)
    else:
        body = B.mark(0, 0, h, t["ink"], t["lit"], **kw)
    return (f'<svg viewBox="{-w/2:.2f} {-h/2:.2f} {w:.2f} {h:.2f}" width="{w:.0f}" height="{h:.0f}" '
            f'role="img" aria-label="Jnana mark"{extra}>{body}</svg>')


def svg_file(rel):
    with open(os.path.join(B.BRAND, rel)) as f:
        s = f.read()
    return s.replace("<svg ", '<svg style="max-width:100%;height:auto" ', 1)


def pair(light_html, dark_html, cls=""):
    return (f'<div class="pair {cls}"><div class="pane lt">{light_html}<span class="cap">Light</span></div>'
            f'<div class="pane dk">{dark_html}<span class="cap">Dark</span></div></div>')


def dont(label, svg_inner, bg="#F7F7F4"):
    return (f'<figure class="dont"><div class="dbox" style="background:{bg}">{svg_inner}</div>'
            f'<figcaption>{label}</figcaption></figure>')


def build_guide(palette):
    h = 120; w = B.mark_width(h)
    vb = f'viewBox="{-w/2:.2f} {-h/2:.2f} {w:.2f} {h:.2f}" width="{w:.0f}" height="{h:.0f}"'
    m = lambda **kw: B.mark(0, 0, h, L["ink"], L["lit"], **kw)
    donts = "".join([
        dont("Don't stretch or squash it", f'<svg {vb} style="transform:scaleX(1.35)">{m()}</svg>'),
        dont("Don't move the split or the seams", f'<svg {vb}>{B.mark(0, 0, h, L["ink"], L["lit"], _split=.25)}</svg>'),
        dont("Don't recolour the selected column", f'<svg {vb}>{B.mark(0, 0, h, L["ink"], "#B3362F")}</svg>'),
        dont("Don't rotate or tilt it", f'<svg {vb} style="transform:rotate(-14deg)">{m()}</svg>'),
        dont("Don't use the light version on dark", f'<svg {vb}>{m()}</svg>', bg="#191917"),
        dont("Don't add shadows, glows or outlines", f'<svg {vb} style="filter:drop-shadow(4px 6px 3px rgba(0,0,0,.45))">{m()}</svg>'),
    ])

    def sw(hexc, ink):
        return f'<span class="sw" style="background:{hexc};color:{ink}">{hexc}</span>'
    rows = "".join(f'<tr><td><b>{c["name"]}</b><br><span class="mut">{c["role"]}</span></td>'
                   f'<td>{sw(c["light"], "#1E222B" if B.lum(c["light"]) > .3 else "#fff")}</td>'
                   f'<td>{sw(c["dark"], "#1E222B" if B.lum(c["dark"]) > .3 else "#fff")}</td></tr>'
                   for c in palette["colors"])

    def grade(r):
        return "AAA" if r >= 7 else "AA" if r >= 4.5 else "Large text, icons" if r >= 3 else "Avoid for text"
    lp = [p for p in palette["contrast"] if p["theme"] == "light"]
    dp = [p for p in palette["contrast"] if p["theme"] == "dark"]
    crows = "".join(f'<tr><td>{a["fg"]} on {a["bg"]}</td><td class="num">{a["ratio"]:.2f}</td><td>{grade(a["ratio"])}</td>'
                    f'<td class="num">{b["ratio"]:.2f}</td><td>{grade(b["ratio"])}</td></tr>' for a, b in zip(lp, dp))

    icon = lambda p, s: f'<img src="{p}" width="{s}" height="{s}" alt="">'
    tiles = "".join(
        f'<h3>{name.capitalize()} tile{" (the app icon)" if name == B.MAIN_TILE else ""}</h3>'
        + pair(*[f'<div style="display:flex;gap:14px;align-items:end">'
                 + "".join(icon(f"icons/variants/{name}/png/jnana-{s}.png", s) for s in (128, 64, 32, 16))
                 + "</div>"] * 2)
        for name in B.ICON_TILES)
    accent = next(c for c in palette["colors"] if c["name"] == "Emerald")
    lines = next(c for c in palette["colors"] if c["name"] == "Emerald, lines")
    text = next(c for c in palette["colors"] if c["name"] == "Emerald, text")
    win = "".join(icon(f"icons/windows/png/jnana-{s}.png", s) for s in (64, 32, 16))
    winl = "".join(icon(f"icons/windows/png-light/jnana-{s}.png", s) for s in (64, 32, 16))
    fav_l = "".join(icon(f"logo/png/jnana-mark-{s}.png", s) for s in (64, 32, 16))
    fav_d = "".join(icon(f"logo/png/jnana-mark-dark-{s}.png", s) for s in (64, 32, 16))

    html = f"""<title>Jnana brand guide</title>
<meta name="claude:viewport-fit-sides" content="cover">
<link rel="preconnect" href="https://fonts.googleapis.com">
<link href="https://fonts.googleapis.com/css2?family=Inter:wght@400;600;700&family=JetBrains+Mono:wght@400;500&display=swap" rel="stylesheet">
<style>
/* VOICE work: a brand book for a developer tool
   IDEA the app's own specimen sheet: paper and ink, emerald only where something was found
   PICTURE the mark, large, on light and dark side by side
   COLOUR the app's tokens: paper, ink, emerald; night for dark
   TYPE Inter SemiBold + Inter, JetBrains Mono for values
   LAYOUT title over a full-width light|dark band; sections as text beside their picture, stacking under 720px */
:root{{color-scheme:light dark;--bg:light-dark(#F7F7F4,#191917);--ink:light-dark(#1E222B,#E4E2DC);--mut:light-dark(#5B616C,#A0A09E);--rule:light-dark(#DADAD2,#30302E);--lit:light-dark({text["light"]},{text["dark"]});--panel:light-dark(#FBFBF9,#21211F);--i:light-dark(#1E222B,#E4E2DC);--l:light-dark({accent["light"]},{accent["dark"]})}}
:root[data-theme=light]{{color-scheme:light}}:root[data-theme=dark]{{color-scheme:dark}}
*{{box-sizing:border-box;min-width:0}}
body{{background:var(--bg);color:var(--ink);font:16px/1.6 Inter,system-ui,sans-serif;margin:0;overflow-x:clip}}
.band{{padding-block:clamp(28px,4vw,56px);padding-left:max(5vw,16px,env(safe-area-inset-left,0px));padding-right:max(5vw,16px,env(safe-area-inset-right,0px))}}
.wrap{{max-width:1180px;margin:0 auto}}
h1{{font-size:clamp(34px,5vw,50px);line-height:1.05;letter-spacing:-.02em;margin:0 0 10px;font-weight:700}}
h2{{font-size:28px;line-height:1.15;letter-spacing:-.015em;margin:0 0 10px;font-weight:600}}
h3{{font-size:17px;margin:20px 0 6px;font-weight:600}}
p{{margin:0 0 12px;max-width:66ch}}
.mut{{color:var(--mut);font-size:14px}}
.lede{{font-size:19px;color:var(--mut);max-width:60ch}}
section{{border-top:1px solid var(--rule)}}
.two{{display:grid;grid-template-columns:minmax(0,5fr) minmax(0,7fr);gap:40px;align-items:start}}
.pair{{display:grid;grid-template-columns:minmax(0,1fr) minmax(0,1fr);border:1px solid var(--rule);border-radius:12px;overflow:hidden}}
.pane{{position:relative;display:flex;flex-wrap:wrap;gap:20px;align-items:center;justify-content:center;padding:36px 24px 40px}}
.pane.lt{{background:#F7F7F4;color:#1E222B}}.pane.dk{{background:#191917;color:#E4E2DC}}
.pane img{{display:block;max-width:100%;height:auto}}
.cap{{position:absolute;left:14px;bottom:10px;font-size:13px;opacity:.65}}
.hero .pane{{min-height:clamp(260px,38vw,420px)}}
.hero svg{{width:clamp(120px,18vw,210px);height:auto}}
.stackv{{display:grid;gap:16px}}
.spec{{margin:0;padding:0;list-style:none;display:grid;gap:10px}}
.spec li{{display:grid;grid-template-columns:120px minmax(0,1fr);gap:12px;border-bottom:1px solid var(--rule);padding-bottom:10px}}
.spec b{{font-weight:600}}
.num,code,.mono{{font-family:'JetBrains Mono',monospace;font-size:14px}}
.num{{font-variant-numeric:tabular-nums;white-space:nowrap}}
.scroll{{overflow-x:auto}}
table{{border-collapse:collapse;width:100%;font-size:15px}}
th,td{{text-align:left;padding:10px 12px;border-bottom:1px solid var(--rule);vertical-align:top}}
th{{font-weight:600;font-size:14px;color:var(--mut)}}
.sw{{display:inline-block;padding:10px 12px;border-radius:8px;font:13px 'JetBrains Mono',monospace;min-width:104px;border:1px solid rgba(128,128,128,.25)}}
.donts{{display:grid;grid-template-columns:repeat(auto-fit,minmax(170px,1fr));gap:16px}}
.dont{{margin:0}}.dbox{{height:170px;border-radius:10px;border:1px solid var(--rule);display:flex;align-items:center;justify-content:center;overflow:hidden}}
.dont figcaption{{font-size:14px;margin-top:8px}}
.dont figcaption::before{{content:"✕ ";color:#B3362F;font-weight:700}}
.voice{{display:grid;grid-template-columns:minmax(0,1fr) minmax(0,1fr);gap:0;border:1px solid var(--rule);border-radius:12px;overflow:hidden}}
.voice div{{padding:12px 16px;border-bottom:1px solid var(--rule)}}
.voice .y{{border-right:1px solid var(--rule)}}
.voice .h{{font-weight:600;font-size:14px;color:var(--mut)}}
.voice .n{{color:var(--mut);text-decoration:line-through;text-decoration-color:color-mix(in srgb,var(--mut) 50%,transparent)}}
.type{{display:grid;gap:18px}}
.type .s{{border-bottom:1px solid var(--rule);padding-bottom:14px}}
pre{{background:var(--panel);border:1px solid var(--rule);border-radius:10px;padding:14px 16px;overflow-x:auto;font:13px/1.5 'JetBrains Mono',monospace}}
.i{{fill:var(--i)}}.l{{fill:var(--l)}}
a{{color:var(--lit)}}
@media(max-width:720px){{.two{{grid-template-columns:minmax(0,1fr);gap:20px}}.spec li{{grid-template-columns:96px minmax(0,1fr)}}}}
@media(max-width:600px){{.pair{{grid-template-columns:minmax(0,1fr)}}.voice{{grid-template-columns:minmax(0,1fr)}}.voice .y{{border-right:0}}table{{font-size:13px}}th,td{{padding:8px 6px}}}}
</style>

<div class="band"><div class="wrap">
<div style="display:flex;align-items:center;gap:16px;margin-bottom:18px">{inline_mark(44)}<span class="mut">Version 2 · approved mark, 31 Dec 2026</span></div>
<h1>Jnana brand guide</h1>
<p class="lede">One mark, the app's own colours, and plain words. Everything here is shown in light and dark mode, because Jnana runs in both.</p>
</div></div>

<div class="band" style="padding-top:0"><div class="wrap hero">
{pair(inline_mark(210, L), inline_mark(210, D))}
</div></div>

<section class="band"><div class="wrap two">
<div><h2>A cube of data, a selected column, a J</h2>
<p>Three whole faces read at once as a cube: one solid block of data, a table. Its left face is split into two columns, a table seen side on. The right column is emerald: the column your query selected, the way <code>SELECT</code> picks columns.</p>
<p>Read the emerald as one shape and it is a J for Jnana: the right face is the stem, the selected column the hook. The letter is made of the cube, not added to it.</p>
<p class="mut">It stays one shape at 16 px and at a metre wide.</p></div>
<div><ul class="spec">
<li><b>Form</b><span>Isometric cube at exact 30°, three whole faces.</span></li>
<li><b>Split</b><span>The left face, at its middle: two columns of equal width.</span></li>
<li><b>Seams</b><span>Real gaps, <span class="num">6/208</span> of the height, on every face edge and the split. Never drawn as strokes.</span></li>
<li><b>Selected column</b><span>The left face's right column and the whole right face, in emerald. The only colour in the mark.</span></li>
<li><b>Source</b><span><code>brand/source/build.py</code> draws every file from these numbers. Every size is the same drawing.</span></li>
</ul></div>
</div></section>

<section class="band"><div class="wrap two">
<div><h2>Loading: the selected column circles the cube</h2>
<p>The emerald travels round the cube's sides, from the left edge, across the front corner and out behind the right side, then comes back round. The top never changes. One turn takes 2 seconds at a constant speed, and every loop passes through the static mark.</p>
<p class="mut">Use it for app-level waits with no other progress (startup, a session's first connection), at 32–96 px with a text label under it. Inline waits keep the kit's Spinner. With reduced motion on, the static mark shows instead.</p>
<p class="mut">Files: <code>motion/jnana-loading.svg</code> (follows the theme), <code>-light</code> / <code>-dark</code> as SVG, animated PNG and GIF. The spec is in <code>docs/DESIGN.md</code>.</p></div>
<div class="stackv">{pair('<img src="motion/jnana-loading-light.svg" width="160" height="160" alt="Loading animation, light">', '<img src="motion/jnana-loading-dark.svg" width="160" height="160" alt="Loading animation, dark">')}
{pair('<img src="motion/jnana-loading-poses-light.png" alt="Six key poses, light">', '<img src="motion/jnana-loading-poses-dark.png" alt="Six key poses, dark">', "poses")}</div>
</div></section>

<section class="band"><div class="wrap stackv">
<h2>Wordmark and lockups</h2>
<p>The wordmark is Inter SemiBold at <span class="num">-2%</span> tracking, converted to outlines. In the horizontal lockup its cap height is <span class="num">0.46</span> of the mark's height and the gap is <b>2x</b>. Use the lockup where the name isn't already beside it; use the mark alone where it is (the app, GitHub's header).</p>
{pair(svg_file("logo/jnana-lockup-horizontal.svg"), svg_file("logo/jnana-lockup-horizontal-dark.svg"))}
{pair(svg_file("logo/jnana-lockup-stacked.svg").replace('style="max-width:100%;height:auto"', 'style="max-width:60%;height:auto"'),
      svg_file("logo/jnana-lockup-stacked-dark.svg").replace('style="max-width:100%;height:auto"', 'style="max-width:60%;height:auto"'))}
</div></section>

<section class="band"><div class="wrap two">
<div><h2>Clear space and size</h2>
<p>Keep <b>x</b> clear on every side of the mark or lockup: <span class="num">0.15</span> of the cube's height. Nothing else sits inside it.</p>
<ul class="spec">
<li><b>Mark</b><span>At least <span class="num">16 px</span> on screen, <span class="num">24 px</span> where the two columns must read, <span class="num">6 mm</span> in print.</span></li>
<li><b>Lockup</b><span>At least <span class="num">96 px</span> wide, <span class="num">25 mm</span> in print.</span></li>
</ul>
<p class="mut">At 16 px the mark reads as a cube with an emerald side. It is not redrawn for small sizes.</p></div>
<div>{pair('<img src="logo/png/jnana-mark-64.png" width="64" alt=""><img src="logo/png/jnana-mark-32.png" width="32" alt=""><img src="logo/png/jnana-mark-16.png" width="16" alt="">',
            '<img src="logo/png/jnana-mark-dark-64.png" width="64" alt=""><img src="logo/png/jnana-mark-dark-32.png" width="32" alt=""><img src="logo/png/jnana-mark-dark-16.png" width="16" alt="">')}</div>
</div></section>

<section class="band"><div class="wrap stackv">
<h2>Colour comes from the app</h2>
<p>The brand uses Jnana's own tokens, so the logo, the website and the app are one thing. Ink and paper carry everything; emerald marks what was found or what to press. The pigments are for status, never decoration.</p>
<div class="scroll"><table><thead><tr><th>Colour</th><th>Light</th><th>Dark</th></tr></thead><tbody>{rows}</tbody></table></div>
<h3>Contrast pairs (WCAG 2)</h3>
<div class="scroll"><table><thead><tr><th>Pair</th><th>Light</th><th></th><th>Dark</th><th></th></tr></thead><tbody>{crows}</tbody></table></div>
<p class="mut">Text needs 4.5:1, large text and icons 3:1. Emerald <code>{accent["light"]}</code> is a fill, with <code>{palette["on_emerald"]["light"]}</code> on it. On light ground use <code>{lines["light"]}</code> for lines and icons and <code>{text["light"]}</code> for text. "App background" is the app's window colour (<code>{B.APP_BG["light"]}</code> light, <code>{B.APP_BG["dark"]}</code> dark). Values live in <code>brand/palette/palette.json</code>.</p>
</div></section>

<section class="band"><div class="wrap two">
<div><h2>Type</h2>
<p>Inter for everything people read, JetBrains Mono for what the database says: SQL, values, timings, versions. Both are already in the app and both are SIL Open Font License, which allows logo use.</p>
<p class="mut">Website and docs: headings Inter SemiBold, sentence case, <span class="num">-2%</span> tracking at large sizes; body Inter 16/1.6; code JetBrains Mono 14. README headings are plain Markdown <code>##</code> in sentence case, no emoji.</p></div>
<div class="type">
<div class="s"><div style="font:600 44px/1.1 Inter;letter-spacing:-.02em">Nothing hidden</div><span class="mut">Inter SemiBold · headings, 32–52 px</span></div>
<div class="s"><div style="font:400 17px/1.6 Inter">Every statement Jnana sends is in the Activity log, including the ones it runs for itself.</div><span class="mut">Inter Regular · body, 16–17 px</span></div>
<div class="s"><div class="mono" style="font-size:15px">SELECT * FROM orders WHERE status = 'paid';  -- 12.4 ms</div><span class="mut">JetBrains Mono · SQL and values</span></div>
</div>
</div></section>

<section class="band"><div class="wrap stackv">
<h2>App icons</h2>
<p>One icon for light and dark, on Apple's 1024 grid (824 px body). There are three tiles; the app ships with the {B.MAIN_TILE} one on macOS, Windows and Linux, and a light tile is also there for Windows. On the green tile the cube is white and the selected column near black, so that it stands out from the tile.</p>
{tiles}
<h3>Windows and Linux, and the small mark</h3>
{pair(f'<div style="display:flex;gap:14px;align-items:end">{win}{winl}</div>', f'<div style="display:flex;gap:14px;align-items:end">{win}{winl}</div>')}
{pair(f'<div style="display:flex;gap:14px;align-items:end">{fav_l}</div>', f'<div style="display:flex;gap:14px;align-items:end">{fav_d}</div>')}
<p class="mut">Tiles at 128, 64, 32, 16 · Windows and Linux, the app icon and the light tile · the mark.</p>
</div></section>

<section class="band"><div class="wrap stackv">
<h2>In use</h2>
<p class="mut">The README header, the social preview and <code>web/</code> still have the colours from before emerald: they are not rebuilt, because the product page starts from scratch.</p>
<h3>README header</h3>
{pair('<img src="applications/readme-header-light.png" alt="Jnana README header, light">', '<img src="applications/readme-header-dark.png" alt="Jnana README header, dark">')}
<pre>&lt;picture&gt;
  &lt;source media="(prefers-color-scheme: dark)" srcset="brand/applications/readme-header-dark.png"&gt;
  &lt;img alt="Jnana: a fast, native SQL client that shows you everything it does." src="brand/applications/readme-header-light.png" width="100%"&gt;
&lt;/picture&gt;</pre>
<h3>GitHub social preview, 1280 × 640</h3>
{pair('<img src="applications/social-preview-light.png" alt="Social preview, light">', '<img src="applications/social-preview-dark.png" alt="Social preview, dark">')}
<p class="mut">GitHub takes one image: use the dark one, it holds in both feeds.</p>
<h3>About dialog</h3>
{pair('<img src="applications/about-light.png" alt="About dialog, light">', '<img src="applications/about-dark.png" alt="About dialog, dark">')}
<h3>First run (empty state) and splash</h3>
{pair('<img src="applications/first-run-light.png" alt="First run, light">', '<img src="applications/first-run-dark.png" alt="First run, dark">')}
{pair('<img src="applications/splash-light.png" alt="Splash, light">', '<img src="applications/splash-dark.png" alt="Splash, dark">')}
<p class="mut">These are specifications for the app team; the app's code is not changed by this kit.</p>
</div></section>

<section class="band"><div class="wrap two">
<div><h2>Voice: say what happened</h2>
<p>Jnana talks like a careful colleague at the next desk: specific, calm, and honest about what it doesn't know.</p>
<ul class="spec">
<li><b>Specific</b><span>Name the statement, the row count, the code. Numbers beat adjectives.</span></li>
<li><b>Plain</b><span>Short sentences, sentence case, the reader is "you". No hype words: blazing, seamless, magic, simply.</span></li>
<li><b>Honest</b><span>Say what is known and what isn't ("Outcome unknown"). Never guess for the user.</span></li>
<li><b>Calm</b><span>Production is serious, not scary. State the risk once, then the next step.</span></li>
</ul></div>
<div class="voice">
<div class="y h">Write</div><div class="h">Not</div>
<div class="y">Your last statement did not run.</div><div class="n">Oops! Something went wrong.</div>
<div class="y">Stopped at 10,000 rows. The server was told to cancel the rest.</div><div class="n">Results truncated for performance.</div>
<div class="y">Commit 3 changes to shop (Production)?</div><div class="n">Are you sure?</div>
<div class="y">A fast, native SQL client that shows you everything it does.</div><div class="n">The blazing-fast, AI-powered database experience.</div>
<div class="y">Outcome unknown: the connection closed before the server replied.</div><div class="n">Connection error. Please try again.</div>
</div>
</div></section>

<section class="band"><div class="wrap stackv">
<h2>Don't</h2>
<p>The mark is one fixed drawing. Use the files; don't redraw, re-proportion or decorate it.</p>
<div class="donts">{donts}</div>
</div></section>

<section class="band"><div class="wrap stackv">
<h2>Files</h2>
<div class="scroll"><table><thead><tr><th>Need</th><th>File in <code>brand/</code></th></tr></thead><tbody>
<tr><td>Mark on light / dark</td><td><code>logo/jnana-mark.svg</code> · <code>logo/jnana-mark-dark.svg</code></td></tr>
<tr><td>One colour (in-app glyph, print)</td><td><code>logo/jnana-mark-mono.svg</code> (currentColor) · <code>-black</code> · <code>-white</code></td></tr>
<tr><td>Lockups and wordmark</td><td><code>logo/jnana-lockup-horizontal(-dark).svg</code> · <code>-stacked</code> · <code>jnana-wordmark</code></td></tr>
<tr><td>PNG exports</td><td><code>logo/png/</code> (16 to 1024)</td></tr>
<tr><td>macOS icon</td><td><code>icons/macos/Jnana.icns</code> · <code>Jnana-dark.icns</code> · PNG sets</td></tr>
<tr><td>Windows icon</td><td><code>icons/windows/jnana.ico</code> ({B.MAIN_TILE}) · <code>jnana-light.ico</code></td></tr>
<tr><td>Icon tiles</td><td><code>icons/variants/</code> green, light, dark (SVG, PNG, ICNS)</td></tr>
<tr><td>Linux icon</td><td><code>icons/linux/hicolor/</code> (scalable and 16 to 512)</td></tr>
<tr><td>Web</td><td><code>web/favicon.svg</code> (follows theme) · <code>favicon.ico</code> · <code>apple-touch-icon.png</code> · <code>site.webmanifest</code> · <code>head.html</code></td></tr>
<tr><td>Applications</td><td><code>applications/</code> README header, social preview, About, first run, splash</td></tr>
<tr><td>Loading animation</td><td><code>motion/jnana-loading.svg</code> (follows theme) · <code>-light</code> / <code>-dark</code> SVG, PNG, GIF</td></tr>
<tr><td>Colour tokens</td><td><code>palette/palette.json</code></td></tr>
</tbody></table></div>
<p class="mut">Trademark clearance has not been checked. Cube marks are common among developer tools; do a professional search before registering.</p>
</div></section>
"""
    B.write("guide.html", html)


def build_md(palette):
    rows = "\n".join(f'| {c["name"]} | `{c["light"]}` | `{c["dark"]}` | {c["role"]} |' for c in palette["colors"])
    lp = [p for p in palette["contrast"] if p["theme"] == "light"]
    dp = [p for p in palette["contrast"] if p["theme"] == "dark"]
    crow = "\n".join(f'| {a["fg"]} on {a["bg"]} | {a["ratio"]:.2f} | {b["ratio"]:.2f} |' for a, b in zip(lp, dp))
    on = palette["on_emerald"]
    shade = {c["name"]: c for c in palette["colors"]}
    g = B.ICON_TILES[B.MAIN_TILE]
    tiles = "; ".join(f'{n}: tile `{t["bg"]}`, cube `{t["ink"]}`, selected column `{t["lit"]}`' for n, t in B.ICON_TILES.items())
    pic = lambda name, alt: (f'<picture><source media="(prefers-color-scheme: dark)" srcset="{name}-dark.png">'
                             f'<img alt="{alt}" src="{name}.png" width="420"></picture>')
    md = f"""# Jnana brand

The visual guide is [`guide.html`](guide.html) (open it in a browser; it shows every asset in light and dark).
This file is the short version for GitHub.

{pic("logo/png/jnana-lockup-horizontal", "Jnana lockup")}

## A cube of data, a selected column, a J

- **A table, as a solid.** Three whole faces read at once as a cube: one block of data.
- **Columns.** The left face is split at its middle: a table seen side on, two columns.
- **The column you selected.** The right column is emerald: what your query picked out, the way `SELECT` picks columns.
- **J for Jnana.** Read the emerald as one shape: the right face is the stem, the selected column the hook.

Isometric cube at exact 30°. Seams are real gaps, 6/208 of the height, on every face edge and the split, never
strokes. Emerald is the only colour. One drawing at every size; `source/build.py` generates every file.
On the app icon the hexagon is 600 tall on Apple's 824 tile body, centred, its corners on a 300 px circle
(construction on the canvas "Jnana icon, simplified").

## Loading animation

The selected column circles the cube: the emerald travels round the cube's sides, across the front corner and
out behind, then comes back round; the top never changes. One turn per 2 s, constant speed; every loop passes through the static mark.
Use it for app-level waits (startup, a session's first connection) at 32–96 px with a text label; inline
waits keep the kit's Spinner. Reduced motion shows the static mark. Full spec: `docs/DESIGN.md`.

<picture><source media="(prefers-color-scheme: dark)" srcset="motion/jnana-loading-dark.svg"><img alt="Loading animation" src="motion/jnana-loading-light.svg" width="128"></picture>

Files: `motion/jnana-loading.svg` (follows the theme), `-light` / `-dark` as SVG, animated PNG and GIF.

## Colour

| Colour | Light | Dark | Role |
|---|---|---|---|
{rows}

On emerald, use `{on["light"]}` (light) and `{on["dark"]}` (dark).

| Contrast (WCAG 2) | Light | Dark |
|---|---|---|
{crow}

Text needs 4.5:1; large text and icons 3:1. Emerald `{shade["Emerald"]["light"]}` is a fill; on light ground use `{shade["Emerald, lines"]["light"]}` for lines and icons and `{shade["Emerald, text"]["light"]}` for text. "App background" is the app's window colour (`{B.APP_BG["light"]}` light, `{B.APP_BG["dark"]}` dark).

## Type

- **Inter** SemiBold for headings and the wordmark (outlined, -2% tracking), Inter Regular for text.
- **JetBrains Mono** for SQL, values, timings and versions.
- Both are SIL Open Font License and already embedded in the app.
- README and docs: `##` headings in sentence case, no emoji; the header image below.

## Voice

Say what happened. Specific, plain, honest, calm.

| Write | Not |
|---|---|
| Your last statement did not run. | Oops! Something went wrong. |
| Stopped at 10,000 rows. The server was told to cancel the rest. | Results truncated for performance. |
| Commit 3 changes to shop (Production)? | Are you sure? |
| Outcome unknown: the connection closed before the server replied. | Connection error. Please try again. |

No hype words: blazing, seamless, magic, simply, just.

## Usage

- Clear space: x on every side, 0.15 of the cube's height.
- Minimum size: mark 16 px (24 px where the two columns must read), 6 mm in print; lockup 96 px wide, 25 mm in print.
- Light files on light backgrounds, `-dark` files on dark ones.
- Don't stretch, rotate, recolour the selected column, move the split or the seams, or add shadows and outlines.

## README header

```html
<picture>
  <source media="(prefers-color-scheme: dark)" srcset="brand/applications/readme-header-dark.png">
  <img alt="Jnana: a fast, native SQL client that shows you everything it does." src="brand/applications/readme-header-light.png" width="100%">
</picture>
```

## Files

| Need | File |
|---|---|
| Mark | `logo/jnana-mark.svg`, `logo/jnana-mark-dark.svg`, `-mono` (currentColor), `-black`, `-white` |
| Lockups | `logo/jnana-lockup-horizontal(-dark).svg`, `logo/jnana-lockup-stacked(-dark).svg`, `logo/jnana-wordmark(-dark).svg` |
| App icons | `icons/macos/Jnana.icns`, `Jnana-dark.icns` · `icons/windows/jnana.ico`, `jnana-light.ico` · `icons/linux/hicolor/` |
| Icon tiles | `icons/variants/{{green,light,dark}}/`: SVG, PNG 16 to 1024, ICNS. {tiles}. `MAIN_TILE` in `source/build.py` picks the app icon: {B.MAIN_TILE}, picked by the user on 30 Dec 2026. |
| macOS app icon, macOS 26 and later | `icons/macos/Jnana.icon`, an Icon Composer document (`source/build.py`, `mac_icon_composer`): the flat cube and the selected column as two planes over a full-square fill; macOS adds the mask, glass edges and shadow. The same in light and dark: tile `{g["bg"]}`, cube `{g["ink"]}`, selected column `{g["lit"]}`. Clear and tinted: selected column white, cube grey. |
| macOS app icon, older macOS | `icons/macos/Jnana.icns` (`mac_icon_a`): the {B.MAIN_TILE} tile with the colours above, the hexagon 600 tall on the 824 body and centred, the Dock's soft shadow, transparent around the tile. `Jnana-dark.icns` is the same icon, kept for the file name. |
| Web | `web/favicon.svg` (follows theme), `favicon.ico`, `apple-touch-icon.png`, `icon-192/512.png`, `site.webmanifest`, `head.html`, in the {B.MAIN_TILE} tile's colours. |
| Applications | `applications/`: README header, social preview, About, first run, splash |
| Loading animation | `motion/jnana-loading.svg` (follows theme), `-light` / `-dark` as SVG, animated PNG, GIF |
| Tokens | `palette/palette.json` |

Rebuild with `python3 brand/source/build.py` (needs `fonttools`, `Pillow`, Node and Playwright).

Trademark clearance has not been checked; do a professional search before registering the mark.
"""
    B.write("BRAND.md", md)
