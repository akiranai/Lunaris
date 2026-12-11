#!/usr/bin/env python3
"""Generate Lunaris's icon, "moon dial": a crescent moon inside a gauge ring.

The ring is drawn three-quarters round in gold with a small lavender dot where
it ends; a dim track completes the circle. The launcher icon sits on a deep-navy
rounded square; the tray icon is the mark alone, simplified to stay clear at
22-24 pixels, in a normal and a warning colouring.

Standard library only, plus `rsvg-convert` (librsvg) to turn the SVG into PNGs.
Writes, next to this script:
  icons/lunaris.svg, icons/lunaris.png (256) and icons/lunaris-{32,64,128,512}.png,
  icons/lunaris-warn.png (256), icons/tray.svg, icons/tray.png, icons/tray-warn.png (24),
and the window icon ../src-tauri/icons/icon.png (256).
"""
import math
import os
import shutil
import subprocess
import sys

HERE = os.path.dirname(os.path.abspath(__file__))
ICONS = os.path.join(HERE, "icons")
TAURI_ICON = os.path.join(HERE, "..", "src-tauri", "icons", "icon.png")

# The palette of the default theme (renderer/css/observatory.css).
NAVY_TOP = "#141c48"
NAVY_BOTTOM = "#060818"
GOLD = "#e2b96a"
GOLD_LIGHT = "#f6dca2"
GOLD_DEEP = "#c08a3c"
MOON_LIGHT = "#fff8ec"
MOON_WARM = "#ecd19a"
LAVENDER = "#b0adff"
WARN_LIGHT = "#ffc27a"
WARN_DEEP = "#e5533f"
WARN_DOT = "#ff6b5e"

# The ring runs clockwise from the start angle (degrees, 0 = three o'clock, y down)
# for three quarters of a turn: it opens at the lower left like a gauge.
START_DEG = 135.0
SWEEP_DEG = 270.0


def f(x):
    """A number as SVG wants it: short, no trailing zeros."""
    s = f"{x:.2f}".rstrip("0").rstrip(".")
    return "0" if s == "-0" else s


def polar(cx, cy, r, deg):
    a = math.radians(deg)
    return cx + r * math.cos(a), cy + r * math.sin(a)


def arc_path(cx, cy, r, start_deg, sweep_deg):
    x0, y0 = polar(cx, cy, r, start_deg)
    x1, y1 = polar(cx, cy, r, start_deg + sweep_deg)
    large = 1 if sweep_deg > 180 else 0
    return f"M {f(x0)} {f(y0)} A {f(r)} {f(r)} 0 {large} 1 {f(x1)} {f(y1)}"


def crescent_path(cx, cy, big_r, ox, oy, small_r):
    """The lit part of a disc (centre cx,cy, radius big_r) with a second disc
    (centre offset by ox,oy, radius small_r) taken away. The same sum is in
    renderer/js/lib/mark.js."""
    d = math.hypot(ox, oy)
    a = (big_r * big_r - small_r * small_r + d * d) / (2 * d)
    h = math.sqrt(max(0.0, big_r * big_r - a * a))
    ux, uy = ox / d, oy / d
    vx, vy = -uy, ux
    p1 = (cx + a * ux + h * vx, cy + a * uy + h * vy)
    p2 = (cx + a * ux - h * vx, cy + a * uy - h * vy)
    # Outer edge: the long way round the big disc, away from the cut.
    outer = f"A {f(big_r)} {f(big_r)} 0 1 1 {f(p2[0])} {f(p2[1])}"
    # Inner edge: back along the cutting disc, on the side that lies inside the big one.
    c2 = (cx + ox, cy + oy)
    t1 = math.atan2(p1[1] - c2[1], p1[0] - c2[0])
    t2 = math.atan2(p2[1] - c2[1], p2[0] - c2[0])
    span = (t1 - t2) % (2 * math.pi)
    mid = t2 + span / 2
    mx, my = c2[0] + small_r * math.cos(mid), c2[1] + small_r * math.sin(mid)
    if math.hypot(mx - cx, my - cy) < big_r:
        sweep, large = 1, 1 if span > math.pi else 0
    else:
        sweep, large = 0, 1 if (2 * math.pi - span) > math.pi else 0
    inner = f"A {f(small_r)} {f(small_r)} 0 {large} {sweep} {f(p1[0])} {f(p1[1])}"
    return f"M {f(p1[0])} {f(p1[1])} {outer} {inner} Z"


def mark(size, warn=False, plate=False, tray=False):
    """The whole SVG document. `tray`: the simplified mark for 22-24 pixels."""
    s = size
    c = s / 2
    if tray:
        ring_r, ring_w = s * 0.39, s * 0.13
        moon_r, cut = s * 0.235, (s * 0.13, -s * 0.095, s * 0.205)
        dot_r = s * 0.105
        track_opacity = 0.0
    elif plate:
        ring_r, ring_w = s * 0.305, s * 0.052
        moon_r, cut = s * 0.178, (s * 0.085, -s * 0.062, s * 0.152)
        dot_r = s * 0.040
        track_opacity = 0.16
    else:
        ring_r, ring_w = s * 0.40, s * 0.07
        moon_r, cut = s * 0.235, (s * 0.11, -s * 0.08, s * 0.2)
        dot_r = s * 0.052
        track_opacity = 0.2
    arc_a, arc_b, dot = (WARN_LIGHT, WARN_DEEP, WARN_DOT) if warn else (GOLD_LIGHT, GOLD_DEEP, LAVENDER)
    # In the tray the moon is gold as well: an off-white moon vanishes on a light panel.
    moon_a, moon_b = (GOLD_LIGHT, GOLD) if tray else (MOON_LIGHT, MOON_WARM)
    ex, ey = polar(c, c, ring_r, START_DEG + SWEEP_DEG)
    # The moon sits a touch low and left of the centre, so it leans into the open part of the ring.
    mx, my = c - s * 0.012, c + s * 0.012
    defs = [
        f'<linearGradient id="arc" x1="0" y1="0" x2="1" y2="1"><stop offset="0" stop-color="{arc_a}"/><stop offset="1" stop-color="{arc_b}"/></linearGradient>',
        f'<linearGradient id="moon" x1="0.15" y1="0.85" x2="0.85" y2="0.15"><stop offset="0" stop-color="{moon_a}"/><stop offset="1" stop-color="{moon_b}"/></linearGradient>',
    ]
    body = []
    if plate:
        r = s * 0.22
        inset = s * 0.03
        w = s - 2 * inset
        defs.append(f'<linearGradient id="plate" x1="0" y1="0" x2="0" y2="1"><stop offset="0" stop-color="{NAVY_TOP}"/><stop offset="1" stop-color="{NAVY_BOTTOM}"/></linearGradient>')
        defs.append(f'<radialGradient id="glow" cx="0.5" cy="0.42" r="0.55"><stop offset="0" stop-color="{LAVENDER}" stop-opacity="0.16"/><stop offset="1" stop-color="{LAVENDER}" stop-opacity="0"/></radialGradient>')
        defs.append(f'<linearGradient id="rim" x1="0" y1="0" x2="0" y2="1"><stop offset="0" stop-color="{GOLD}" stop-opacity="0.55"/><stop offset="0.5" stop-color="{GOLD}" stop-opacity="0.12"/><stop offset="1" stop-color="{LAVENDER}" stop-opacity="0.18"/></linearGradient>')
        body.append(f'<rect x="{f(inset)}" y="{f(inset)}" width="{f(w)}" height="{f(w)}" rx="{f(r)}" fill="url(#plate)"/>')
        body.append(f'<rect x="{f(inset)}" y="{f(inset)}" width="{f(w)}" height="{f(w)}" rx="{f(r)}" fill="url(#glow)"/>')
        # A few faint stars in the corners of the plate.
        for sx, sy, sr, so in ((0.2, 0.19, 0.008, 0.75), (0.81, 0.15, 0.006, 0.55), (0.86, 0.8, 0.005, 0.45), (0.13, 0.62, 0.0045, 0.4)):
            body.append(f'<circle cx="{f(s * sx)}" cy="{f(s * sy)}" r="{f(s * sr)}" fill="{MOON_LIGHT}" fill-opacity="{so}"/>')
        body.append(f'<rect x="{f(inset + s * 0.004)}" y="{f(inset + s * 0.004)}" width="{f(w - s * 0.008)}" height="{f(w - s * 0.008)}" rx="{f(r - s * 0.004)}" fill="none" stroke="url(#rim)" stroke-width="{f(s * 0.008)}"/>')
    if track_opacity:
        body.append(f'<circle cx="{f(c)}" cy="{f(c)}" r="{f(ring_r)}" fill="none" stroke="{LAVENDER}" stroke-opacity="{track_opacity}" stroke-width="{f(ring_w)}"/>')
    body.append(f'<path d="{arc_path(c, c, ring_r, START_DEG, SWEEP_DEG)}" fill="none" stroke="url(#arc)" stroke-width="{f(ring_w)}" stroke-linecap="round"/>')
    if not tray:
        body.append(f'<circle cx="{f(ex)}" cy="{f(ey)}" r="{f(dot_r * 1.75)}" fill="{dot}" fill-opacity="0.2"/>')
    body.append(f'<circle cx="{f(ex)}" cy="{f(ey)}" r="{f(dot_r)}" fill="{dot}"/>')
    body.append(f'<path d="{crescent_path(mx, my, moon_r, *cut)}" fill="url(#moon)"/>')
    return (
        f'<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 {f(s)} {f(s)}" width="{f(s)}" height="{f(s)}">\n'
        f'  <defs>{"".join(defs)}</defs>\n  ' + "\n  ".join(body) + "\n</svg>\n"
    )


def render(svg_path, png_path, px):
    subprocess.run(["rsvg-convert", "-w", str(px), "-h", str(px), "-o", png_path, svg_path], check=True)


def main():
    if not shutil.which("rsvg-convert"):
        sys.exit("rsvg-convert (librsvg) is needed to write the PNGs.")
    os.makedirs(ICONS, exist_ok=True)
    tmp = os.path.join(ICONS, ".build")
    os.makedirs(tmp, exist_ok=True)
    try:
        app_svg = os.path.join(ICONS, "lunaris.svg")
        with open(app_svg, "w") as fh:
            fh.write(mark(256, plate=True))
        warn_svg = os.path.join(tmp, "lunaris-warn.svg")
        with open(warn_svg, "w") as fh:
            fh.write(mark(256, plate=True, warn=True))
        tray_svg = os.path.join(ICONS, "tray.svg")
        with open(tray_svg, "w") as fh:
            fh.write(mark(24, tray=True))
        tray_warn_svg = os.path.join(tmp, "tray-warn.svg")
        with open(tray_warn_svg, "w") as fh:
            fh.write(mark(24, tray=True, warn=True))
        render(app_svg, os.path.join(ICONS, "lunaris.png"), 256)
        for px in (32, 64, 128, 512):
            render(app_svg, os.path.join(ICONS, f"lunaris-{px}.png"), px)
        render(warn_svg, os.path.join(ICONS, "lunaris-warn.png"), 256)
        render(tray_svg, os.path.join(ICONS, "tray.png"), 24)
        render(tray_warn_svg, os.path.join(ICONS, "tray-warn.png"), 24)
        render(app_svg, TAURI_ICON, 256)
    finally:
        shutil.rmtree(tmp, ignore_errors=True)
    print("icons written to", ICONS, "and", os.path.normpath(TAURI_ICON))


if __name__ == "__main__":
    main()
