#!/usr/bin/env python3
"""Generate the Metis isometric icon sets.

    python3 tools/iso_icons.py            # writes assets/icons/iso/<style>/*.svg

Each icon is a small 3D scene (prisms, cylinders, slabs) seen in true
isometric projection, the same projection as the Metis mark. One scene gives
three styles:

  solid  shaded faces, top 100 % / left 62 % / right 36 %   (Midnight Mono)
  line   hidden-line wireframe                               (Midnight Electric)
  duo    lit top face, outlined dark sides                   (Midnight Dusk)

GPUI draws SVG icons as an alpha mask tinted with one colour, so every icon
is written as a luminance <mask>: white = opaque, grey = translucent,
black = hole. Faces are painted back to front, so nearer faces fully replace
farther ones, and each object first clears a thin gap around itself, like
the gaps between the planes of the Metis mark.

Only the standard library is used. Edit a scene below and re-run.
"""

from __future__ import annotations

import math
import os
import sys

C30 = math.cos(math.radians(30))
VIEW = (1.0, 1.0, 1.0)  # towards the viewer; a face is visible if n . VIEW > 0

SIZE = 24.0
PAD = 0.6
LW = 1.5  # line width (output units; 1 px at 16 px)
GAP = 0.85  # gap cleared around each object
CUT = 1.45  # width of cut-out decals (check marks, hands)
SHADE = {"top": 1.0, "left": 0.62, "right": 0.36}


# ---------------------------------------------------------------- vectors


def add(a, b):
    return tuple(x + y for x, y in zip(a, b))


def sub(a, b):
    return tuple(x - y for x, y in zip(a, b))


def mul(a, k):
    return tuple(x * k for x in a)


def dot(a, b):
    return sum(x * y for x, y in zip(a, b))


def cross(a, b):
    return (a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0])


def norm(a):
    n = math.sqrt(dot(a, a)) or 1.0
    return mul(a, 1.0 / n)


def project(p):
    x, y, z = p
    return ((x - y) * C30, (x + y) * 0.5 - z)


def shade(n):
    """Grey for a face normal: blend of the top/left/right tiers."""
    nx, ny, nz = (max(0.0, c) for c in n)
    s = nx + ny + nz
    if s == 0:
        return SHADE["right"]
    return (nz * SHADE["top"] + ny * SHADE["left"] + nx * SHADE["right"]) / s


# ---------------------------------------------------------------- 2D shapes


def circle(cx, cy, r, n=40, a0=0.0):
    return [(cx + r * math.cos(a0 + 2 * math.pi * i / n), cy + r * math.sin(a0 + 2 * math.pi * i / n)) for i in range(n)]


def rect(x, y, w, h):
    return [(x, y), (x + w, y), (x + w, y + h), (x, y + h)]


def area(poly):
    return 0.5 * sum(poly[i][0] * poly[(i + 1) % len(poly)][1] - poly[(i + 1) % len(poly)][0] * poly[i][1] for i in range(len(poly)))


def ccw(poly):
    return poly if area(poly) > 0 else poly[::-1]


def cw(poly):
    return poly[::-1] if area(poly) > 0 else poly


def star(cx, cy, r_out, r_in, n=5, a0=-math.pi / 2):
    pts = []
    for i in range(2 * n):
        r = r_out if i % 2 == 0 else r_in
        a = a0 + math.pi * i / n
        pts.append((cx + r * math.cos(a), cy + r * math.sin(a)))
    return pts


def radial(cx, cy, shapes, n=72):
    """Outline of a union of shapes that is star-shaped around (cx, cy).

    shapes: ('c', x, y, r) circles and ('r', x0, y0, x1, y1) rectangles.
    """
    pts = []
    for i in range(n):
        a = 2 * math.pi * i / n
        dx, dy = math.cos(a), math.sin(a)
        best = 0.0
        for s in shapes:
            if s[0] == "c":
                _, x, y, r = s
                ox, oy = cx - x, cy - y
                b = ox * dx + oy * dy
                c = ox * ox + oy * oy - r * r
                disc = b * b - c
                if disc >= 0:
                    best = max(best, -b + math.sqrt(disc))
            else:
                _, x0, y0, x1, y1 = s
                t_hi = math.inf
                ok = True
                for o, d, lo, hi in ((cx, dx, x0, x1), (cy, dy, y0, y1)):
                    if abs(d) < 1e-12:
                        if not lo <= o <= hi:
                            ok = False
                        continue
                    t1, t2 = (lo - o) / d, (hi - o) / d
                    t_hi = min(t_hi, max(t1, t2))
                if ok and t_hi > 0 and t_hi != math.inf:
                    best = max(best, t_hi)
        pts.append((cx + best * dx, cy + best * dy))
    return pts


def crescent(cx, cy, r, ox, oy, r2, n=48):
    """Circle (cx,cy,r) minus circle (cx+ox, cy+oy, r2)."""
    outer = []
    for i in range(n * 4):
        a = 2 * math.pi * i / (n * 4)
        p = (cx + r * math.cos(a), cy + r * math.sin(a))
        if math.hypot(p[0] - cx - ox, p[1] - cy - oy) >= r2:
            outer.append((a, p))
    # Start the outer arc right after the cut so it is contiguous.
    angles = [a for a, _ in outer]
    gaps = [(angles[(i + 1) % len(angles)] - angles[i]) % (2 * math.pi) for i in range(len(angles))]
    k = max(range(len(gaps)), key=lambda i: gaps[i])
    arc = [p for _, p in outer[k + 1 :] + outer[: k + 1]]
    # Inner arc: points of the cutting circle that lie inside the first one.
    start, end = arc[-1], arc[0]
    bx, by = cx + ox, cy + oy
    a_s = math.atan2(start[1] - by, start[0] - bx)
    a_e = math.atan2(end[1] - by, end[0] - bx)
    span = (a_e - a_s) % (2 * math.pi)
    mid = a_s + span / 2
    if math.hypot(bx + r2 * math.cos(mid) - cx, by + r2 * math.sin(mid) - cy) > r:
        span -= 2 * math.pi
    inner = [(bx + r2 * math.cos(a_s + span * i / n), by + r2 * math.sin(a_s + span * i / n)) for i in range(1, n)]
    return arc + inner


def rot(poly, a, cx=0.0, cy=0.0):
    c, s = math.cos(a), math.sin(a)
    return [(cx + (x - cx) * c - (y - cy) * s, cy + (x - cx) * s + (y - cy) * c) for x, y in poly]


# ---------------------------------------------------------------- 3D solids


class Prism:
    """A 2D outline (with optional holes) extruded along an axis.

    plane: 'xy' (lying, extruded up z), 'xz' (standing, facing +y, extruded
    along y from `base` towards -y... see `frame`), 'yz' (standing, facing +x).
    The outline's (u, v) map to the plane's two axes; `base` is the offset
    along the extrusion axis and `depth` the thickness.
    """

    def __init__(self, outline, plane="xy", base=0.0, depth=1.0, holes=(), decals=()):
        self.plane = plane
        self.base = base
        self.depth = depth
        self.outline = ccw(list(outline))
        self.holes = [cw(list(h)) for h in holes]
        self.decals = list(decals)  # (kind, [(u, v)], width) drawn on the visible cap

    def to3(self, u, v, w):
        if self.plane == "xy":
            return (u, v, w)
        if self.plane == "xz":  # outline in x (u) and z (v); thickness along y
            return (u, w, v)
        if self.plane == "yz":  # outline in y (u) and z (v); thickness along x
            return (w, u, v)
        raise ValueError(self.plane)

    def axis(self):
        return {"xy": (0, 0, 1), "xz": (0, 1, 0), "yz": (1, 0, 0)}[self.plane]

    def faces(self):
        """Visible faces back to front: list of (points3d, normal, kind)."""
        ax = self.axis()
        w0, w1 = self.base, self.base + self.depth
        # The cap facing the viewer is the far end of the axis (all axes
        # point towards the viewer), so the near cap is at w1.
        sides = []
        for ring in [self.outline] + self.holes:
            n = len(ring)
            for i in range(n):
                a, b = ring[i], ring[(i + 1) % n]
                pa0, pb0 = self.to3(*a, w0), self.to3(*b, w0)
                pa1, pb1 = self.to3(*a, w1), self.to3(*b, w1)
                edge = sub(pb0, pa0)
                nrm = norm(cross(edge, ax))
                if self.plane == "xz":
                    nrm = mul(nrm, -1)  # (x, z) -> (x, y, z) mirrors orientation
                if dot(nrm, VIEW) <= 1e-9:
                    continue
                quad = [pa0, pb0, pb1, pa1]
                depth = dot(mul(add(add(pa0, pb0), add(pa1, pb1)), 0.25), VIEW)
                sides.append((depth, quad, nrm, "side", (i, ring is self.outline)))
        sides.sort(key=lambda s: s[0])
        cap_outline = [self.to3(u, v, w1) for u, v in self.outline]
        cap_holes = [[self.to3(u, v, w1) for u, v in h] for h in self.holes]
        return sides, (cap_outline, cap_holes, ax)

    def feature_lines(self, sharp=0.25):
        """Edges a line drawing shows: cap outline, the far ends of visible
        sides, and edges along the axis at corners or silhouettes."""
        ax = self.axis()
        w0, w1 = self.base, self.base + self.depth
        lines = []
        for ring in [self.outline] + self.holes:
            n = len(ring)
            lines.append([self.to3(u, v, w1) for u, v in ring] + [self.to3(*ring[0], w1)])
            vis = []
            dirs = []
            for i in range(n):
                a, b = ring[i], ring[(i + 1) % n]
                pa0, pb0 = self.to3(*a, w0), self.to3(*b, w0)
                nrm = norm(cross(sub(pb0, pa0), ax))
                if self.plane == "xz":
                    nrm = mul(nrm, -1)
                vis.append(dot(nrm, VIEW) > 1e-9)
                dirs.append(norm((b[0] - a[0], b[1] - a[1], 0)))
            for i in range(n):
                if vis[i]:
                    a, b = ring[i], ring[(i + 1) % n]
                    lines.append([self.to3(*a, w0), self.to3(*b, w0)])
            for i in range(n):
                prev, cur = (i - 1) % n, i
                corner = 1 - dot(dirs[prev], dirs[cur]) > sharp
                silhouette = vis[prev] != vis[cur]
                if (vis[prev] or vis[cur]) and (corner or silhouette):
                    u, v = ring[i]
                    lines.append([self.to3(u, v, w0), self.to3(u, v, w1)])
        return lines

    def decal_paths(self):
        w1 = self.base + self.depth
        out = []
        for kind, pts, width in self.decals:
            out.append((kind, [self.to3(u, v, w1) for u, v in pts], width))
        return out


def box(x, y, z, dx, dy, dz, decals=()):
    return Prism(rect(x, y, dx, dy), "xy", z, dz, decals=decals)


def cyl(cx, cy, z, r, h, holes=(), decals=(), n=40):
    return Prism(circle(cx, cy, r, n), "xy", z, h, holes=holes, decals=decals)


# Decal helpers (u, v in the cap's plane).
def line(*pts, w=CUT):
    return ("line", list(pts), w)


def dots(pts, r=0.7):
    return [("poly", circle(x, y, r, 12), 0) for x, y in pts]


def square_dots(pts, s=1.3):
    return [("poly", rect(x - s / 2, y - s / 2, s, s), 0) for x, y in pts]


# ---------------------------------------------------------------- scenes
# Coordinates: x runs to the front-right, y to the front-left, z up.
# Objects are listed back to front.


def on_top(cx, cy, pts):
    """Map screen-aligned (right, down) offsets to a point on a top face, so
    decals read upright: screen right is world (1, -1), screen down (1, 1)."""
    r = 1 / math.sqrt(2)
    return [(cx + (a + b) * r, cy + (b - a) * r) for a, b in pts]


def hands(cx, cy, r, hour=60.0, minute=0.0):
    """Clock hands on a top face; angles in degrees clockwise from 12."""

    def tip(deg, k):
        a = math.radians(deg)
        return (r * k * math.sin(a), -r * k * math.cos(a))

    return line(*on_top(cx, cy, [tip(hour, 0.5), (0, 0), tip(minute, 0.72)]))


def check(cx, cy, s):
    pts = [(-0.5 * s, 0.0), (-0.12 * s, 0.38 * s), (0.55 * s, -0.36 * s)]
    return line(*on_top(cx, cy, pts), w=CUT * 1.1)


def calendar_base(decals=()):
    return [
        box(0, 0, 0, 12, 12, 2.6, decals=[line((0.8, 3.4), (11.2, 3.4), w=1.1)] + list(decals)),
        box(2.6, 1.0, 2.6, 1.3, 1.3, 2.2),
        box(8.1, 1.0, 2.6, 1.3, 1.3, 2.2),
    ]


def arrow_down(cx, top, bottom, w=2.4, head=5.2, y=0.0, depth=1.6):
    hw, hh = head / 2, head * 0.55
    poly = [
        (cx - w / 2, top), (cx + w / 2, top), (cx + w / 2, bottom + hh),
        (cx + hw, bottom + hh), (cx, bottom), (cx - hw, bottom + hh), (cx - w / 2, bottom + hh),
    ]
    return Prism(poly, "xz", y, depth)


def arrow_up(cx, bottom, top, w=2.4, head=5.2, y=0.0, depth=1.6):
    hw, hh = head / 2, head * 0.55
    poly = [
        (cx - w / 2, bottom), (cx + w / 2, bottom), (cx + w / 2, top - hh),
        (cx + hw, top - hh), (cx, top), (cx - hw, top - hh), (cx - w / 2, top - hh),
    ]
    return Prism(poly, "xz", y, depth)


def sheet(decals=(), fold=3.2):
    w, h = 9.0, 12.0
    poly = [(0, 0), (w - fold, 0), (w, fold), (w, h), (0, h)]
    # (u, v) = (x, z) with z up: flip v so the fold is at the top right.
    poly = [(u, h - v) for u, v in poly]
    dec = [("poly", [(w - fold, h), (w - fold, h - fold), (w, h - fold)], 0)] + list(decals)
    return Prism(poly, "xz", 0, 1.4, decals=dec)


def gear(cx, cy, r_out, r_in, teeth=8):
    pts = []
    for i in range(teeth * 4):
        a = 2 * math.pi * i / (teeth * 4)
        r = r_out if (i % 4) in (1, 2) else r_in
        pts.append((cx + r * math.cos(a), cy + r * math.sin(a)))
    return pts


def scenes():
    S = {}

    S["inbox"] = [
        box(0, 0, 0, 12, 12, 1.4),
        Prism(rect(0, 0, 12, 12), "xy", 1.4, 2.8, holes=[rect(1.6, 1.6, 8.8, 8.8)]),
    ]

    S["star"] = [Prism(star(0, 0, 7.2, 3.1, a0=math.radians(-135)), "xy", 0, 2.6)]

    S["calendar"] = calendar_base()
    S["calendar-days"] = calendar_base(square_dots([(x, y) for x in (3.2, 6.0, 8.8) for y in (6.4, 9.2)]))
    S["calendar-clock"] = calendar_base() + [
        cyl(8.4, 8.4, 2.6, 3.6, 1.6, decals=[hands(8.4, 8.4, 3.6)]),
    ]

    tag = [(0, 0), (8, 0), (12, 4), (8, 8), (0, 8)]
    S["tag"] = [Prism(rot(tag, math.radians(-45), 6, 4), "xy", 0, 1.8, holes=[circle(*rot([(8.6, 4)], math.radians(-45), 6, 4)[0], 1.1, 16)])]

    S["pin"] = [
        cyl(0, 0, 0, 0.45, 4.6, n=12),
        cyl(0, 0, 4.2, 1.9, 3.4),
        cyl(0, 0, 7.4, 3.6, 1.4),
    ]

    S["circle-check"] = [cyl(0, 0, 0, 6.6, 2.2, decals=[check(0, 0, 6.0)])]
    S["circle-check-big"] = S["circle-check"]

    rays = []
    for i in range(8):
        a = 2 * math.pi * i / 8 + math.radians(22.5)
        rays.append(cyl(6.8 * math.cos(a), 6.8 * math.sin(a), 0, 1.15, 1.6, n=16))
    rays.sort(key=lambda p: p.outline[0][0] + p.outline[0][1])
    sun = cyl(0, 0, 0, 4.0, 2.4)
    back = [r for r in rays if sum(r.outline[0]) < 0]
    front = [r for r in rays if sum(r.outline[0]) >= 0]
    S["sun"] = back + [sun] + front

    S["moon"] = [Prism(crescent(0, 0, 7, 3.2, -3.2, 5.6), "xy", 0, 2.4)]

    S["layout-grid"] = [
        box(x, y, 0, 5.2, 5.2, 2.2) for x, y in ((0, 0), (6.8, 0), (0, 6.8), (6.8, 6.8))
    ]

    S["list"] = [box(0, y, 0, 12, 2.8, 1.8) for y in (0, 4.4, 8.8)]
    S["list-checks"] = [
        box(0, y, 0, 12, 2.8, 1.8, decals=[line((1.2, y + 1.4), (2.1, y + 2.1), (3.6, y + 0.6), w=1.0)])
        for y in (0, 4.4, 8.8)
    ]

    folder = [(0, 0), (4.5, 0), (5.7, 1.4), (12, 1.4), (12, 11), (0, 11)]
    S["folder"] = [Prism(folder, "xy", 0, 3.4, decals=[line((0.6, 3.6), (11.4, 3.6), w=1.0)])]

    S["hash"] = [
        box(0, 3, 0, 13, 2.2, 1.6),
        box(0, 8, 0, 13, 2.2, 1.6),
        box(3, 0, 1.6, 2.2, 13, 1.6),
        box(8, 0, 1.6, 2.2, 13, 1.6),
    ]

    S["flag"] = [
        box(0, 0, 0, 4, 4, 0.9),
        box(1.5, 1.5, 0.9, 1.0, 1.0, 13),
        Prism([(2.5, 13.9), (10, 13.9), (8.4, 11.4), (10, 8.9), (2.5, 8.9)], "xz", 1.5, 0.9),
    ]

    bells = [
        Prism(circle(2.6, 12.4, 1.9), "yz", 0.3, 2.0),
        Prism(circle(9.4, 12.4, 1.9), "yz", 0.3, 2.0),
    ]
    S["alarm-clock"] = bells + [
        box(0.6, 1.4, 0, 1.6, 1.0, 1.0),
        box(0.6, 9.6, 0, 1.6, 1.0, 1.0),
        Prism(circle(6, 6.6, 5.6), "yz", 0, 2.6, decals=[line((6, 9.6), (6, 6.6), (3.8, 7.6))]),
    ]
    S["clock"] = [cyl(0, 0, 0, 6.6, 2.2, decals=[hands(0, 0, 6.6)])]
    S["clock-fading"] = [
        cyl(0, 0, 0, 6.6, 2.2, holes=[circle(0, 0, 5.2)]),
        cyl(0, 0, 0, 5.2, 1.0, decals=[hands(0, 0, 6.6)]),
    ]
    S["history"] = [
        cyl(0, 0, 0, 6.6, 2.2, decals=[hands(0, 0, 6.6, hour=270, minute=0)]),
    ]

    S["stamp"] = [
        box(0, 0, 0, 11, 11, 2.2),
        cyl(5.5, 5.5, 2.2, 1.6, 3.6),
        cyl(5.5, 5.5, 5.8, 3.0, 2.8),
    ]

    S["trash-2"] = [
        cyl(0, 0, 0, 4.6, 9.2),
        cyl(0, 0, 9.2, 5.6, 1.3),
        box(-1.4, -1.4, 10.5, 2.8, 2.8, 1.0),
    ]

    handle = rot(rect(5.0, -1.1, 5.8, 2.2), math.radians(10))
    S["search"] = [
        Prism(circle(0, 0, 5.0), "xy", 0, 2.2, holes=[circle(0, 0, 3.2)]),
        Prism(handle, "xy", 0, 1.8),
    ]

    S["settings"] = [Prism(gear(0, 0, 7.0, 5.2), "xy", 0, 2.6, holes=[circle(0, 0, 2.2, 24)])]

    S["square-kanban"] = [
        box(0, 0, 0, 12, 12, 1.2),
        box(1.0, 1.0, 1.2, 2.8, 9.4, 1.4),
        box(4.6, 1.0, 1.2, 2.8, 5.6, 1.4),
        box(8.2, 1.0, 1.2, 2.8, 7.6, 1.4),
    ]

    S["chart-column"] = [
        box(0, 0, 0, 13, 5, 1.0),
        box(1.0, 1.0, 1.0, 3.0, 3.0, 3.6),
        box(5.0, 1.0, 1.0, 3.0, 3.0, 6.8),
        box(9.0, 1.0, 1.0, 3.0, 3.0, 10.0),
    ]

    text_lines = [line((1.6, y), (7.2, y), w=1.1) for y in (7.6, 5.0, 2.4)]
    S["file"] = [sheet()]
    S["file-text"] = [sheet(text_lines)]
    S["file-up"] = [sheet([line((4.5, 2.2), (4.5, 7.6), w=1.2), line((2.6, 5.8), (4.5, 7.8), (6.4, 5.8), w=1.2)])]

    S["download"] = [
        box(0, 0, 0, 12, 7, 1.0),
        Prism(rect(0, 0, 12, 7), "xy", 0, 2.6, holes=[rect(1.3, 1.3, 9.4, 4.4)]),
        arrow_down(6, 13.5, 3.6, y=2.4),
    ]
    S["hard-drive-download"] = [
        box(0, 0, 0, 12, 7, 3.0, decals=square_dots([(9.6, 5.0), (7.4, 5.0)], s=1.0)),
        arrow_down(6, 14.0, 4.2, y=2.4),
    ]

    cloud = radial(6.5, 4.0, [("c", 3.4, 3.4, 3.0), ("c", 7.0, 5.4, 4.0), ("c", 10.6, 3.2, 2.8), ("r", 3.4, 0.4, 10.6, 3.4)])
    S["cloud"] = [Prism(cloud, "xz", 0, 3.0)]

    bulb = radial(5.0, 8.0, [("c", 5.0, 8.4, 4.4), ("r", 3.0, 2.6, 7.0, 6.0)])
    S["lightbulb"] = [
        Prism(bulb, "xz", 0, 2.6),
        Prism(rect(3.0, 0.4, 4.0, 1.4), "xz", -0.2, 3.0),
    ]

    palette = crescent(0, 0, 7.0, 4.6, 3.4, 2.4)
    S["palette"] = [
        Prism(palette, "xy", 0, 1.6, holes=[circle(-2.2, 3.6, 1.2, 16)]),
        cyl(-3.4, -2.6, 1.6, 1.25, 0.9, n=20),
        cyl(0.2, -4.4, 1.6, 1.25, 0.9, n=20),
        cyl(3.4, -2.4, 1.6, 1.25, 0.9, n=20),
    ]

    keys = [("poly", rect(x, y, 1.6, 1.6), 0) for x in (1.0, 3.4, 5.8, 8.2, 10.6) for y in (1.0, 3.4)]
    keys.append(("poly", rect(3.4, 5.8, 7.6, 1.4), 0))
    S["keyboard"] = [box(0, 0, 0, 13.2, 8.2, 1.8, decals=keys)]

    house = [(0, 0), (9, 0), (9, 6), (4.5, 10.5), (0, 6)]
    S["house"] = [Prism(house, "yz", 0, 10, decals=[("poly", rect(3.3, 0, 2.4, 4.0), 0)])]

    S["target"] = [
        cyl(0, 0, 0, 7.0, 1.4),
        cyl(0, 0, 1.4, 4.6, 1.4),
        cyl(0, 0, 2.8, 2.2, 1.4),
    ]

    flame = []
    for i in range(60):
        t = 2 * math.pi * i / 60
        # teardrop (round bottom, pointed top) whose tip leans right
        z = 5.6 - 5.6 * math.cos(t)
        h = 1 - z / 11.2
        x = 5 + 4.4 * math.sin(t) * (1 - math.cos(t)) / 2 * 1.3 + 2.2 * h**2.2
        flame.append((x, 11.2 - z))
    S["flame"] = [Prism(flame, "xz", 0, 2.6, decals=[("poly", [(4.0, 1.4), (6.4, 1.4), (6.6, 3.0), (5.6, 5.2), (5.0, 3.6), (4.2, 4.2), (3.8, 2.8)], 0)])]

    shield = [(0, 10), (5, 12), (10, 10), (10, 6), (5, 0), (0, 6)]
    S["shield-check"] = [Prism(shield, "xz", 0, 2.0, decals=[line((2.8, 6.8), (4.4, 5.0), (7.4, 8.4), w=1.4)])]

    S["monitor"] = [
        box(2.5, 1.2, 0, 6, 3.0, 0.9),
        box(5.0, 2.2, 0.9, 1.0, 1.0, 2.6),
        Prism(rect(0, 3.3, 11, 7.6), "xz", 2.2, 1.0),
    ]
    return S


# ---------------------------------------------------------------- render


def fmt(v):
    s = f"{v:.2f}".rstrip("0").rstrip(".")
    return "0" if s == "-0" else s


def path_d(pts2, close=True):
    d = "M" + " ".join(f"{fmt(x)} {fmt(y)}" for x, y in pts2)
    return d + ("Z" if close else "")


def grey(g):
    v = max(0, min(255, round(g * 255)))
    return f"#{v:02x}{v:02x}{v:02x}"


def render(objs, style):
    # Fit the projected scene into the icon box.
    pts = []
    for o in objs:
        for u, v in o.outline:
            for w in (o.base, o.base + o.depth):
                pts.append(project(o.to3(u, v, w)))
    xs, ys = [p[0] for p in pts], [p[1] for p in pts]
    w, h = max(xs) - min(xs), max(ys) - min(ys)
    room = SIZE - 2 * PAD
    k = min(room / w, room / h)
    ox = (SIZE - w * k) / 2 - min(xs) * k
    oy = (SIZE - h * k) / 2 - min(ys) * k

    def P(p):
        x, y = project(p)
        return (x * k + ox, y * k + oy)

    out = []
    for o in objs:
        sides, (cap, cap_holes, ax) = o.faces()
        cap2 = [P(p) for p in cap]
        holes2 = [[P(p) for p in hh] for hh in cap_holes]
        cap_d = path_d(cap2) + "".join(path_d(hh) for hh in holes2)
        side_ds = [(path_d([P(p) for p in q]), nrm) for _, q, nrm, _, _ in sides]

        # 1. clear behind the object, with a gap
        clear = "".join(d for d, _ in side_ds) + path_d(cap2)
        out.append(
            f'<path d="{clear}" fill="#000" stroke="#000" stroke-width="{fmt(2 * GAP)}" stroke-linejoin="round"/>'
        )
        if style == "solid":
            for d, nrm in side_ds:
                g = grey(shade(nrm))
                out.append(f'<path d="{d}" fill="{g}" stroke="{g}" stroke-width="0.25" stroke-linejoin="round"/>')
            out.append(f'<path d="{cap_d}" fill="#fff" fill-rule="evenodd"/>')
        elif style == "duo":
            for d, _ in side_ds:
                out.append(f'<path d="{d}" fill="#000" stroke="#000" stroke-width="0.25"/>')
            lines = o.feature_lines()
            ld = "".join(path_d([P(p) for p in l], close=False) for l in lines)
            out.append(
                f'<path d="{ld}" fill="none" stroke="#fff" stroke-width="{fmt(LW)}" stroke-linecap="round" stroke-linejoin="round"/>'
            )
            out.append(f'<path d="{cap_d}" fill="#fff" fill-rule="evenodd" stroke="#fff" stroke-width="{fmt(LW)}" stroke-linejoin="round"/>')
        elif style == "line":
            lines = o.feature_lines()
            ld = "".join(path_d([P(p) for p in l], close=False) for l in lines)
            out.append(
                f'<path d="{ld}" fill="none" stroke="#fff" stroke-width="{fmt(LW)}" stroke-linecap="round" stroke-linejoin="round"/>'
            )
        else:
            raise ValueError(style)

        ink = "#fff" if style == "line" else "#000"
        for kind, pts3, width in o.decal_paths():
            p2 = [P(p) for p in pts3]
            if kind == "line":
                out.append(
                    f'<path d="{path_d(p2, close=False)}" fill="none" stroke="{ink}" stroke-width="{fmt(width * (0.85 if style == "line" else 1))}" stroke-linecap="round" stroke-linejoin="round"/>'
                )
            else:
                if style == "line":
                    out.append(
                        f'<path d="{path_d(p2)}" fill="none" stroke="{ink}" stroke-width="{fmt(LW * 0.8)}" stroke-linejoin="round"/>'
                    )
                else:
                    out.append(f'<path d="{path_d(p2)}" fill="{ink}"/>')

    body = "".join(out)
    return (
        '<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" width="24" height="24">'
        f"<!-- Metis isometric icon ({style}); generated by tools/iso_icons.py -->"
        '<defs><mask id="m" maskUnits="userSpaceOnUse" x="0" y="0" width="24" height="24">'
        f"{body}</mask></defs>"
        '<rect width="24" height="24" fill="currentColor" mask="url(#m)"/></svg>\n'
    )


STYLES = ("solid", "line", "duo")


def main():
    root = os.path.join(os.path.dirname(os.path.abspath(__file__)), "..", "assets", "icons", "iso")
    sc = scenes()
    only = set(sys.argv[1:])
    for style in STYLES:
        d = os.path.join(root, style)
        os.makedirs(d, exist_ok=True)
        for name, objs in sorted(sc.items()):
            if only and name not in only:
                continue
            with open(os.path.join(d, f"{name}.svg"), "w") as f:
                f.write(render(objs, style))
    print(f"{len(sc)} icons x {len(STYLES)} styles -> {os.path.normpath(root)}")
    print("names:", " ".join(sorted(sc)))


if __name__ == "__main__":
    main()
