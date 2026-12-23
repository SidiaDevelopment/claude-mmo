"""Paints every texture of the world props and the ground, procedurally.

Textures marked "neutral" are light and nearly grey: the models tint them with
vertex colours, so one picture serves dark beams, green shutters and so on.
Their mean linear brightness is NEUTRAL, which kit.py divides out again.

Every painter also says how high its surface is, from the same patterns, so
that light on the relief comes from the game and not from the colours:

    NAME.png      colour
    NAME_n.png    normal map, tangent space, X right, Y up (glTF)
    NAME_orm.png  green: roughness, blue: metal (only prop_metal), red: not used
    NAME_h.png    height, only for some; HEIGHTS below
"""

import os
import sys

import numpy as np

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from paint import (Canvas, blur, cells, mix, neutral, noise, normals, painterly, ramp, relief, rgb,
                   save_height, save_png, scattered, smooth, times, to_linear, to_srgb, warp)

NEUTRAL = 0.50
METAL = 0.88  # The same for prop_metal: metal must be light, see STYLE.md.
TAU = 2 * np.pi
GOLDEN = 0.618034
VEIL = 0.014
WARM = np.array([1.02, 1.0, 0.90])  # Against the same veil, for tinted textures.


class Surface:
    """height: metres, on a picture that covers `metres`. strength: how much
    steeper than real the normal map is. mean: linear brightness of the
    colours, None = as painted."""

    def __init__(self, color, height, metres, rough, strength=1.0, mean=None, metal=0.0):
        self.color, self.height, self.metres, self.rough = color, height, metres, rough
        self.strength, self.metal = strength, metal
        if mean:
            linear = to_linear(np.clip(color, 0, 1))
            # Rough surfaces reflect a little of the sky, which pales them.
            linear = np.maximum(linear - VEIL, linear * 0.4)
            for _ in range(4):
                linear = np.clip(linear * mean / linear.mean(), 0, 1)
            self.color = to_srgb(linear)


# --- ground ------------------------------------------------------------------

def ground_grass(n=1024):
    rng = np.random.default_rng(1)
    broad = noise(n, 11, 3, 2.2)
    patch = noise(n, 12, 9, 1.8)
    base = ramp(0.25 + 0.5 * broad, 0x55753A, 0x628343, 0x6F8D4A)
    c = Canvas(n, times(base, 0.93 + 0.1 * patch))
    dark, mid, light, dry = rgb(0x577A3D), rgb(0x6C924D), rgb(0x87A95A), rgb(0xA9AB66)
    for i in range(15000):
        x, y = rng.uniform(0, n, 2)
        t = np.clip(broad[int(y), int(x)] * 0.7 + patch[int(y), int(x)] * 0.3 + rng.normal(0, 0.14), 0, 1)
        t = t * (0.55 + 0.45 * i / 15000)
        color = mix(dark, mid, min(t * 2, 1)) if t < 0.5 else mix(mid, light, t * 2 - 1)
        if rng.random() < 0.03:
            color = mix(color, dry, 0.6)
        angle = np.pi / 2 + rng.normal(0, 0.75)
        c.stroke(x, y, angle, rng.uniform(20, 46), rng.uniform(4, 7.5), color * 0.92, color * 1.07,
                 bend=rng.normal(0, 0.25), dark_base=0.18, height=0.5 * (i * GOLDEN % 1) + 0.5 * i / 15000, dome=0.35)
    # Clover, a little lighter, to break up the blades.
    for _ in range(90):
        x, y = rng.uniform(0, n, 2)
        turn = rng.uniform(0, TAU)
        color = mix(rgb(0x6A924B), rgb(0x7DA257), rng.random())
        for k in range(3):
            c.stroke(x, y, turn + k * TAU / 3, 11, 10, color, color * 1.1, shape="leaf", rib=0.06, height=1.1, dome=0.3)
    blades = blur(c.height, 1.2)
    height = 0.006 * blades + 0.010 * broad
    return Surface(painterly(c.color, 1), height, 5.0, 0.92 - 0.04 * blades, 1.4, mean=0.1276)


def ground_dirt(n=1024):
    rng = np.random.default_rng(2)
    broad, fine = noise(n, 21, 3, 2.0), noise(n, 22, 14, 1.3)
    height = broad * 0.6 + fine * 0.4
    image = ramp(0.15 + 0.7 * height, 0x7A5C3E, 0x937150, 0xA98762, 0xB99A73)
    image = times(image, relief(height, 0.0, 0.25))
    image = painterly(image, 4)
    # Trodden-in pebbles.
    points = scattered(26, 26, 23, 0.28)
    owner, border = cells(n, points, 7 * (noise(n, 24, 8, 2.4) - 0.5), 7 * (noise(n, 25, 8, 2.4) - 0.5))
    size = rng.uniform(0.0, 1.0, len(points))
    shown = np.where(size > 0.72, 1.0, 0.0)[owner]
    inner = border - (0.0115 - 0.007 * (size[owner] - 0.72) / 0.28)
    stone = smooth(0.0, 0.0028, inner) * shown
    shade = rng.uniform(0.84, 1.1, len(points))[owner]
    dome = np.minimum(np.maximum(inner, 0) * 60, 0.35) * shown
    color = mix(rgb(0x9C8B74), rgb(0xB0A48F), rng.random(len(points))[owner])
    color = times(color, shade)
    shadow = blur(stone, 3) * 0.12 * (1 - stone)
    image = mix(times(image, 1 - shadow), color, stone * 0.92)
    # A few tufts of straw and dead grass.
    c = Canvas(n, image)
    for _ in range(240):
        x, y = rng.uniform(0, n, 2)
        color = mix(rgb(0xB79E6C), rgb(0x8C7A4C), rng.random())
        c.stroke(x, y, rng.uniform(0, TAU), rng.uniform(12, 30), 3, color, bend=rng.normal(0, 0.3), opacity=0.7)
    ground = 0.012 * broad + 0.007 * blur(fine, 1.5)
    up = blur(np.sqrt(np.clip(np.maximum(inner, 0) / 0.010, 0, 1)) * shown, 1.0)
    return Surface(c.color, ground + 0.009 * up, 4.0, 0.94 - 0.14 * stone, 2.2, mean=0.2185)


def ground_cobble(n=1024):
    rng = np.random.default_rng(3)
    points = scattered(9, 10, 31, 0.20)
    wobble = [12 * (noise(n, s, 7) - 0.5) for s in (32, 33)]
    owner, border = cells(n, points, *wobble)
    rounding = smooth(0.004, 0.030, border)
    stone = smooth(0.0045, 0.0085, border)
    top = noise(n, 34, 10, 1.5)
    height = rounding + 0.16 * (top - 0.5)
    tone = rng.random(len(points))[owner] * 0.7 + 0.3 * top
    color = ramp(tone, 0x857B6D, 0x9A8F7E, 0xABA08C, 0xBDB09A)
    warm = rng.random(len(points))[owner]
    color = mix(color, color * np.array([1.04, 0.98, 0.91]), (warm > 0.6) * 0.8)
    color = mix(color, color * np.array([0.92, 0.98, 1.05]), (warm < 0.25) * 0.6)
    color = times(color, relief(height, 0.0, 0.10, 26))
    color = painterly(color, 4)
    moss = noise(n, 35, 4, 1.8)
    joint = mix(ramp(top, 0x5B4D3B, 0x74624A), ramp(top, 0x4C6331, 0x6B8443), smooth(0.45, 0.62, moss))
    image = mix(joint, color, stone)
    c = Canvas(n, image)
    for _ in range(1100):
        x, y = rng.uniform(0, n, 2)
        i, j = int(y), int(x)
        if border[i, j] < 0.006 and moss[i, j] > 0.52:
            color = mix(rgb(0x55773A), rgb(0x7FA352), rng.random())
            c.stroke(x, y, np.pi / 2 + rng.normal(0, 0.8), rng.uniform(9, 20), 4, color * 0.92, color)
    worn = np.sin(np.clip((border - 0.003) / 0.030, 0, 1) * np.pi / 2)
    lies = np.random.default_rng(36).uniform(-0.004, 0.004, len(points))[owner]
    high = worn * (0.032 + lies) + 0.007 * (blur(top, 2) - 0.5) + 0.004 * smooth(0.45, 0.62, moss) * (1 - stone)
    return Surface(c.color, blur(high, 0.8), 4.0, mix(0.94, 0.82 - 0.08 * worn * top, stone), 1.25, mean=0.2837)


def ground_sand(n=1024):
    """Dry sand with ripples along U. Wet sand is the same with less roughness
    and a darker colour, which the game mixes in; see README.md."""
    rng = np.random.default_rng(15)
    y, _ = np.mgrid[0:n, 0:n] / n
    broad, mid, fine = noise(n, 161, 2.5, 2.2), noise(n, 162, 7, 1.8), noise(n, 163, 60, 0.8)
    # Crests that wander, and fork where the shift changes quickly.
    shift = 2.4 * (noise(n, 164, 2.5, 3.0) - 0.5) + 0.8 * (noise(n, 165, 7, 2.6, (0.7, 1.6)) - 0.5)
    phase = (y * 22 + shift) % 1.0
    crest = np.where(phase < 0.64, phase / 0.64, (1 - phase) / 0.36)  # Steeper on one side.
    crest = blur(smooth(0.0, 1.0, crest), 2.0)
    strong = 0.05 + 0.75 * smooth(0.44, 0.78, noise(n, 166, 4, 2.0))  # In patches, so that few stand out.
    ripple = crest * strong
    t = 0.26 * broad + 0.30 * mid + 0.20 * ripple + 0.16 * fine
    image = ramp(0.5 + 1.5 * (t - 0.41), 0xB99C70, 0xCBAF82, 0xD9BF92, 0xE3CDA3)
    image = painterly(times(image, 0.97 + 0.06 * ripple), 3)
    c = Canvas(n, image)
    for _ in range(420):  # Coarse grains and crumbs of shell.
        x, q = rng.uniform(0, n, 2)
        color = rgb((0x9A8060, 0xEADBBB, 0xB08E68)[rng.integers(3)])
        c.stroke(x, q, rng.uniform(0, TAU), rng.uniform(3, 6), rng.uniform(3, 5), color, shape="dab", opacity=0.6)
    high = 0.012 * ripple + 0.006 * broad + 0.0012 * blur(fine, 1.0)
    return Surface(c.color, high, 5.0, 0.95 - 0.05 * fine, 1.2, mean=0.36)


def ground_turf_edge(n=1024):
    """The picture of ground_grass, closed at the top and in ragged tongues of
    blades towards the bottom. It continues sideways only."""
    color = ground_grass(n).color
    y, x = np.mgrid[0:n, 0:n] / n
    tongues, clumps = noise(n, 171, 3, 1.8), noise(n, 172, 14, 1.5)
    blades = noise(n, 173, 34, 0.9, (1.0, 0.28))
    blades = np.roll(blades, n // 3, 1)
    t = 1.32 - 1.45 * y + 0.80 * (tongues - 0.5) + 0.55 * (clumps - 0.5) + 0.42 * (blades - 0.5)
    alpha = np.where(y < 0.30, 1.0, smooth(0.47, 0.53, t)) * (y < 0.965)
    return np.dstack([color, alpha])


# --- buildings ---------------------------------------------------------------

def stone_wall(n=1024):
    """Neutral. Rough masonry; 2 m wide and high."""
    rng = np.random.default_rng(4)
    rows = np.cumsum(rng.uniform(0.75, 1.25, 7))
    rows = np.concatenate([[0], rows / rows[-1]])
    y, x = np.mgrid[0:n, 0:n] / n
    y = y + (noise(n, 41, 5, 2.0) - 0.5) * 0.030 + (noise(n, 43, 24, 1.6) - 0.5) * 0.0035
    x = x + (noise(n, 42, 5, 2.0) - 0.5) * 0.036 + (noise(n, 44, 24, 1.6) - 0.5) * 0.0035
    y, x = y % 1.0, x % 1.0
    row = np.clip(np.searchsorted(rows, y, side="right") - 1, 0, 6)
    edge = np.minimum(y - rows[row], rows[row + 1] - y)
    tone, warm = np.zeros((n, n)), np.zeros((n, n))
    for r in range(7):
        here = row == r
        count = int(rng.integers(4, 6))
        ends = np.cumsum(rng.uniform(0.6, 1.4, count))
        ends = np.concatenate([[0], ends / ends[-1]])
        xs = (x[here] + rng.random()) % 1.0
        i = np.clip(np.searchsorted(ends, xs, side="right") - 1, 0, count - 1)
        side = np.minimum(xs - ends[i], ends[i + 1] - xs)
        a, b = np.maximum(0.024 - edge[here], 0), np.maximum(0.024 - side, 0)
        edge[here] = np.minimum(np.minimum(edge[here], side), 0.024 - np.hypot(a, b))
        tone[here], warm[here] = rng.random(count)[i], rng.random(count)[i]
    stone = smooth(0.003, 0.0085, edge)
    surface = noise(n, 45, 9, 1.4)
    height = smooth(0.002, 0.030, edge) * 0.9 + 0.35 * (surface - 0.5)
    color = ramp(tone * 0.75 + surface * 0.25, 0x8C8880, 0xA5A097, 0xBCB6AB, 0xCFC9BC)
    color = mix(color, color * np.array([1.05, 0.98, 0.88]), warm * 0.9)
    color = times(color, relief(height, 0.0, 0.10, 20))
    color = painterly(color, 4)
    mortar = times(ramp(noise(n, 46, 20, 1.2), 0x6F675C, 0x857C6E), 0.95)
    worn = np.sin(np.clip((edge - 0.002) / 0.026, 0, 1) * np.pi / 2)
    high = 0.022 * worn * (0.85 + 0.3 * tone) + 0.012 * (blur(surface, 3.5) - 0.5) * stone
    return Surface(neutral(mix(mortar, color, stone), NEUTRAL), blur(high, 0.8), 2.0,
                   mix(0.95, 0.90 - 0.08 * surface, stone), 1.15)


def stone_plain(n=512):
    """Neutral. The face of ONE stone: dabs, dressing marks, pits, lichen; no
    joints. For stones that are modelled one by one."""
    broad, mid = noise(n, 141, 2, 2.0), noise(n, 142, 7, 1.7, (1, 1.3))
    fine = noise(n, 143, 26, 1.4)
    chips = noise(n, 144, 9, 1.2)
    pits = smooth(0.30, 0.20, chips)
    t = 0.40 * broad + 0.35 * mid + 0.25 * fine
    image = ramp(0.5 + 1.7 * (t - 0.5), 0x97918A, 0xACA69D, 0xBFB9AE, 0xD0CABE)
    warm = smooth(0.35, 0.70, noise(n, 145, 3, 1.8))
    image = mix(image, image * np.array([1.05, 0.98, 0.88]), warm * 0.55)
    image = times(image, 1 - 0.14 * pits)
    lichen = smooth(0.66, 0.74, noise(n, 146, 8, 1.4))
    image = mix(image, np.broadcast_to(rgb(0xAEB08C), (n, n, 3)), lichen * 0.45)
    high = 0.0050 * broad + 0.0060 * blur(mid, 2.0) + 0.0016 * blur(fine, 1.0) - 0.0035 * blur(pits, 1.5)
    return Surface(neutral(painterly(image, 4), NEUTRAL), blur(high, 0.8), 1.2, 0.93 - 0.09 * mid, 1.3)


def roof_tiles(n=1024, rows=6, columns=8):
    """Neutral. Rounded shingles, 6 rows of 8; the ridge is towards the top."""
    rng = np.random.default_rng(5)
    y, x = np.mgrid[0:n, 0:n] / n
    x = x + (noise(n, 51, 12, 1.8) - 0.5) * 0.010
    v = y * rows
    row = np.floor(v).astype(int) % rows
    f = v - np.floor(v)
    u = x * columns + 0.5 * (row % 2)
    column = np.floor(u).astype(int) % columns
    s = (u - np.floor(u) - 0.5) * 2
    drop = rng.uniform(-0.05, 0.03, (rows, columns))[row, column]
    end = 0.965 + drop - 0.20 * np.abs(s) ** 3.2
    side = smooth(0.985, 0.92, np.abs(s))
    tile = smooth(0.0, 0.03, end - f) * side
    tone = rng.random((rows, columns))[row, column]
    warm = rng.random((rows, columns))[row, column]
    grain = noise(n, 52, 8, 1.5, (1, 3))
    color = ramp(tone * 0.7 + grain * 0.3, 0x9C948E, 0xB8AFA8, 0xCFC6BE, 0xE0D8CF)
    color = mix(color, color * np.array([1.08, 0.96, 0.84]), warm * 0.8)
    rounded = 1 - np.abs(s) ** 4 * 0.20
    # A little dirt collects under the row above; the end is worn.
    light = (0.82 + 0.18 * smooth(0.0, 0.20, f)) * mix(1.0, rounded, 0.35) + 0.07 * smooth(0.16, 0.02, np.abs(end - f - 0.05))
    color = painterly(times(color, light * (0.94 + 0.12 * grain)), 3)
    gap = times(np.broadcast_to(rgb(0x6B625C), (n, n, 3)), 0.75 + 0.3 * grain)
    # Each tile leans on the row below: its end lies highest.
    arch = 1 - np.abs(s) ** 2.6
    high = tile * (0.006 + 0.016 * f + 0.014 * arch + 0.0025 * (blur(grain, 1.5) - 0.5))
    return Surface(neutral(mix(gap, color, tile), NEUTRAL), blur(high, 1.0), 2.0, mix(0.92, 0.72 - 0.06 * grain, tile), 1.0)


def plaster(n=512):
    """Neutral. Trowelled lime plaster."""
    broad, dabs = noise(n, 61, 3, 2.0), noise(n, 62, 6, 1.9, (1, 1.6))
    height = broad * 0.4 + dabs * 0.6
    image = ramp(0.2 + 0.6 * height, 0xB9AF9F, 0xCBC2B2, 0xDAD2C4)
    image = painterly(times(image, relief(height, 0.0, 0.05)), 5)
    return Surface(neutral(image, NEUTRAL), 0.010 * blur(height, 2.0), 2.5, 0.92 - 0.05 * dabs, 1.3)


def wood(n=512):
    """Neutral. Grain along U; no board edges, the models have real boards."""
    rng = np.random.default_rng(7)
    y, x = np.mgrid[0:n, 0:n] / n
    bend = (noise(n, 71, 1.5, 2.8, (2, 1)) - 0.5) * 0.045
    lines = noise(n, 72, 9, 1.2, (16, 1))
    fine = noise(n, 73, 30, 0.9, (22, 1))
    grain = lines * 0.65 + fine * 0.35
    ring = np.zeros((n, n))
    for _ in range(3):  # Knots push the grain aside.
        kx, ky = rng.random(2)
        dx, dy = x - kx, y - ky
        dx, dy = (dx - np.round(dx)) * 0.55, dy - np.round(dy)
        d = np.hypot(dx, dy)
        bend = bend + np.sign(dy) * 0.022 * np.exp(-((d / 0.05) ** 2))
        ring = np.maximum(ring, smooth(0.026, 0.012, d))
    grain = warp(grain, 0 * bend, bend * n)
    image = ramp(grain, 0x9A8F84, 0xB3A799, 0xC4B9AA, 0xD0C6B8)
    image = times(image, relief(grain, 0.0, 0.25))
    cracks = smooth(0.30, 0.22, warp(noise(n, 74, 12, 1.4, (14, 1)), 0 * bend, bend * n))
    image = times(image, (1 - 0.26 * cracks) * (1 - 0.30 * ring))
    high = 0.0022 * blur(grain, 1.0) - 0.0020 * blur(cracks, 0.8) + 0.0012 * ring
    # The raised grain is worn smooth.
    return Surface(neutral(painterly(image * WARM, 2), NEUTRAL), high, 1.3, 0.80 - 0.18 * smooth(0.35, 0.75, grain), 2.0)


def thatch(n=512):
    """Straw lying along V, the ends towards the bottom. Also used for hay."""
    rng = np.random.default_rng(8)
    c = Canvas(n, np.broadcast_to(rgb(0x7C6233), (n, n, 3)))
    broad = noise(n, 82, 5, 1.6, (1, 2))
    for i in range(4600):
        x, y = rng.uniform(0, n, 2)
        t = 0.7 * rng.random() + 0.3 * broad[int(y), int(x)]
        color = mix(rgb(0x9A7C42), rgb(0xE6C982), t)
        if rng.random() < 0.12:
            color = mix(color, rgb(0x8C8258), 0.6)
        c.stroke(x, y, -np.pi / 2 + rng.normal(0, 0.09), rng.uniform(90, 150), rng.uniform(4, 7.5),
                 color * 0.86, color * 1.05, bend=rng.normal(0, 0.05), shape="line",
                 height=i * GOLDEN % 1, dome=0.6)
    high = 0.010 * blur(c.height, 1.3) + 0.012 * broad
    return Surface(painterly(c.color, 1), high, 1.4, np.full((n, n), 0.90), 0.75, mean=0.2948)


def cloth(n=512):
    """Awning cloth: broad red and cream stripes along V."""
    y, x = np.mgrid[0:n, 0:n] / n
    x = x + (noise(n, 91, 4, 2.0) - 0.5) * 0.012
    s = (x * 4) % 1.0
    red = smooth(0.0, 0.03, s) * smooth(0.53, 0.50, s)
    folds = noise(n, 92, 5, 1.8, (1, 4))
    image = mix(np.broadcast_to(rgb(0xEADFC3), (n, n, 3)), np.broadcast_to(rgb(0xB5402F), (n, n, 3)), red)
    weave = noise(n, 93, 40, 0.8)
    image = times(image, (0.94 + 0.12 * folds) * (0.96 + 0.08 * weave))
    return Surface(painterly(image, 2), 0.012 * folds + 0.0006 * blur(weave, 0.8), 1.6, np.full((n, n), 0.90), 0.5, mean=0.4265)


def paint_mottled(n=256):
    """Neutral. Brushed paint, metal and glass: only slight variation."""
    t = noise(n, 95, 4, 1.7, (2, 1)) * 0.6 + noise(n, 96, 14, 1.4) * 0.4
    return Surface(neutral(painterly(ramp(t, 0xBEBEBE, 0xCBCBCB, 0xD6D6D6), 3), NEUTRAL), 0.003 * blur(t, 1.0), 1.0,
                   0.66 - 0.12 * t)


def metal(n=256):
    """Light, tinted. Forged and worn: soft hammer marks, duller stains."""
    dents, fine = noise(n, 151, 7, 2.0), noise(n, 152, 24, 1.4)
    stain = smooth(0.50, 0.72, noise(n, 153, 4, 1.6))
    linear = 0.93 - 0.13 * stain - 0.06 * (fine - 0.5)
    linear = linear * METAL / linear.mean()
    color = to_srgb(np.clip(linear, 0, 1))[..., None] * np.ones(3)
    return Surface(painterly(color, 2), 0.0035 * blur(dents, 2.0) + 0.0004 * blur(fine, 1.0), 1.0,
                   0.44 + 0.16 * stain + 0.08 * (fine - 0.5), metal=1.0)


# --- nature ------------------------------------------------------------------

def rock(n=1024):
    """Neutral. Large soft planes with cracks and lichen."""
    broad, mid = noise(n, 101, 3, 2.0), noise(n, 102, 6, 2.0, (1, 1.6))
    height = broad * 0.5 + mid * 0.5
    owner, border = cells(n, scattered(4, 4, 103, 0.4), 90 * (noise(n, 104, 4) - 0.5), 90 * (noise(n, 105, 4) - 0.5))
    plane = np.random.default_rng(10).uniform(-0.12, 0.12, 16)[owner]
    crack = smooth(0.010, 0.001, border) * smooth(0.40, 0.60, noise(n, 106, 5))
    image = ramp(0.15 + 0.7 * height + plane, 0x8A8782, 0xA9A59E, 0xC2BEB5, 0xD6D1C6)
    image = times(image, relief(height, 0.0, 0.12, 20) * (1 - 0.18 * crack))
    lichen = smooth(0.62, 0.72, noise(n, 107, 10, 1.4)) * 0.35
    image = mix(image, np.broadcast_to(rgb(0xBFC19A), (n, n, 3)), lichen)
    high = 0.050 * height + 0.05 * plane - 0.009 * blur(crack, 3.0) + 0.003 * noise(n, 108, 22, 2.0)
    return Surface(neutral(painterly(image, 7), NEUTRAL), blur(high, 1.5), 2.4, 0.86 - 0.08 * mid + 0.06 * lichen, 1.0)


def bark(n=512):
    """Bark ridges along V."""
    ridges = noise(n, 111, 9, 1.3, (1, 5))
    points = scattered(9, 3, 112, 0.35)
    owner, border = cells(n, points, 40 * (noise(n, 113, 6) - 0.5), 60 * (noise(n, 114, 6) - 0.5))
    plate = smooth(0.0, 0.028, border)
    height = plate * 0.7 + ridges * 0.5
    tone = np.random.default_rng(11).random(len(points))[owner]
    image = ramp(0.17 + height * 0.42 + tone * 0.24, 0x453222, 0x6A4E36, 0x8A6A4B, 0xA58561)
    moss = smooth(0.60, 0.75, noise(n, 115, 4, 1.7)) * 0.35
    image = mix(image, np.broadcast_to(rgb(0x6F7D45), (n, n, 3)), moss * plate)
    high = 0.018 * np.sqrt(blur(plate, 2.2).clip(0, 1)) + 0.012 * blur(ridges, 1.6)
    return Surface(painterly(image, 3), high, 1.2, 0.92 - 0.06 * ridges, 1.0, mean=0.1470)


LEAF_COLORS = (0x4F7A38, 0x669345, 0x7FAA54, 0xA0C06A)


def _leaf_color(rng, t):
    color = ramp(np.array([np.clip(t, 0, 1)]), *LEAF_COLORS)[0]
    return color * rng.uniform(0.93, 1.07)


def leaves(n=1024):
    """Atlas of 2 x 2: three clusters of leaves with alpha, and (bottom right)
    a closed cover of leaves for the inside of crowns."""
    half = n // 2
    out = np.zeros((n, n, 4))
    for quarter in range(3):
        rng = np.random.default_rng(120 + quarter)
        c = Canvas(half, wrap=False)
        count = 62
        for i in range(count):
            t = i / count
            # From the outside in, so that the middle lies on top.
            radius = half * 0.30 * (1 - t) ** 0.7 * rng.uniform(0.8, 1.1)
            around = i * 2.39996 + rng.normal(0, 0.3)
            length, width = rng.uniform(86, 112), rng.uniform(46, 60)
            x = half / 2 + np.cos(around) * radius
            y = half / 2 - np.sin(around) * radius
            angle = around + rng.normal(0, 0.45)
            color = _leaf_color(rng, 0.12 + 0.62 * t + rng.normal(0, 0.16))
            c.stroke(x, y, angle, length, width, color * 0.82, color * 1.08, shape="leaf", rib=0.16,
                     bend=rng.normal(0, 0.12))
        r, q = divmod(quarter, 2)
        out[r * half : (r + 1) * half, q * half : (q + 1) * half] = c.cutout()
    rng = np.random.default_rng(130)
    c = Canvas(half, np.broadcast_to(rgb(0x3C602C), (half, half, 3)))
    for i in range(420):
        x, y = rng.uniform(0, half, 2)
        color = _leaf_color(rng, 0.02 + 0.50 * i / 420 + rng.normal(0, 0.12))
        c.stroke(x, y, rng.uniform(0, TAU), rng.uniform(80, 105), rng.uniform(42, 54), color * 0.8, color * 1.06,
                 shape="leaf", rib=0.16)
    out[half:, half:, :3], out[half:, half:, 3] = c.color, 1.0
    return out


def needles(n=512):
    """Fir boughs hanging down; tiles sideways, closed at the top, ragged at
    the bottom."""
    rng = np.random.default_rng(14)
    c = Canvas(n, np.broadcast_to(rgb(0x24462D), (n, n, 3)), wrap="x")
    solid = np.mgrid[0:n, 0:n][0] < n * 0.34
    c.alpha[solid] = 1.0
    ramp_at = lambda t: ramp(np.array([np.clip(t, 0, 1)]), 0x33603D, 0x47784B, 0x608F56, 0x86AE69)[0]
    rows, per_row = 6, 7
    for row in range(rows):  # The lowest first; those above cover it.
        base = n * (0.60 - 0.145 * row)
        for k in range(per_row):
            x = (k + 0.5 * (row % 2) + rng.uniform(-0.15, 0.15)) * n / per_row
            y = base + rng.uniform(-14, 14)
            length = n * rng.uniform(0.28, 0.36) * (1.0 if y > 0 else 0.9)
            lean = rng.normal(0, 0.10)
            steps = 17
            for i in range(steps):
                t = i / (steps - 1)
                sx, sy = x + lean * t * length, y + t * length
                reach = (62 - 40 * t) * rng.uniform(0.85, 1.1)
                if sy + 0.75 * reach > n - 4:
                    continue
                for side in (-1, 1):
                    color = ramp_at(0.12 + 0.55 * t + 0.05 * row + rng.normal(0, 0.09))
                    c.stroke(sx, sy, -np.pi / 2 + side * (0.95 - 0.55 * t), reach, 10.5, color * 0.8, color * 1.15,
                             shape="blade")
            c.stroke(x, y, -np.pi / 2 + lean, length * 0.9, 4, rgb(0x5B4A30), rgb(0x6F8A4C), opacity=0.55)
    c.alpha[:2] = 1.0
    c.alpha[-3:] = 0.0
    return c.cutout()


def plants(n=1024):
    """Atlas of 2 x 2, all growing from the bottom edge of their quarter:
    short grass, tall grass with ears, red-white flowers, blue-yellow ones."""
    half = n // 2
    out = np.zeros((n, n, 4))
    greens = (0x4F7437, 0x68904A, 0x8AAC5D)
    def blade(c, rng, spread, low, high, width):
        x = half / 2 + rng.normal(0, half * 0.075)
        lean = np.clip(rng.normal(0, spread) + (x - half / 2) / half * 1.6, -0.75, 0.75)
        length = rng.uniform(low, high) * half * (1 - 0.25 * abs(lean))
        color = ramp(np.array([rng.random()]), *greens)[0]
        c.stroke(x, half + 2, np.pi / 2 - lean, length, width * rng.uniform(0.8, 1.2), color * 0.72, color * 1.15,
                 bend=lean * 0.22)
        end = length * 0.96
        angle = np.pi / 2 - lean
        tip_x = x + np.cos(angle) * end + np.sin(angle) * lean * 0.22 * end
        tip_y = half + 2 - np.sin(angle) * end + np.cos(angle) * lean * 0.22 * end
        return tip_x, tip_y
    def flower(c, rng, x, y, size, petals, color, middle):
        turn = rng.uniform(0, TAU)
        for k in range(petals):
            a = turn + k * TAU / petals
            c.stroke(x, y, a, size, size * 5.2 / petals, color * 0.82, color * 1.03, shape="leaf", rib=0.06)
        c.stroke(x - size * 0.34, y, 0.0, size * 0.68, size * 0.68, middle, shape="dab")
    for quarter in range(4):
        rng = np.random.default_rng(140 + quarter)
        c = Canvas(half, wrap=False)
        if quarter == 0:
            for _ in range(46):
                blade(c, rng, 0.33, 0.45, 0.88, 27)
        elif quarter == 1:
            for _ in range(34):
                blade(c, rng, 0.31, 0.40, 0.80, 21)
            for _ in range(9):
                x, y = blade(c, rng, 0.15, 0.80, 0.90, 9)
                for k in range(7):
                    color = mix(rgb(0xC9B06A), rgb(0xE3D08E), rng.random())
                    c.stroke(x, y + k * 9 - 8, np.pi / 2 + (0.6 if k % 2 else -0.6), 22, 11, color * 0.9, color,
                             shape="leaf")
        else:
            for _ in range(26):
                blade(c, rng, 0.35, 0.30, 0.58, 24)
            kinds = [((0xD8473C, 0xF3E9DA), (0xF1C84B, 0xEDB73A)), ((0x5F7FD9, 0xF0C63F), (0xF4E08A, 0xB9702A))][quarter - 2]
            for i in range(9):
                x, y = blade(c, rng, 0.25, 0.55, 0.80, 8)
                k = i % 2
                x, y = np.clip(x, 50, half - 50), max(y, 50)
                flower(c, rng, x, y, rng.uniform(36, 46), 7 if k else 6, rgb(kinds[0][k]), rgb(kinds[1][k]))
        r, q = divmod(quarter, 2)
        out[r * half : (r + 1) * half, q * half : (q + 1) * half] = c.cutout()
    return out


def garden(n=2048):
    """Atlas of 8 x 8 units (256 pixels, about 0.27 m) for props.py: garden
    flowers that grow from the bottom edge of their place, and sprays, leaves
    and heads that lie in the middle of it. Which is where: GARDEN."""
    out = np.zeros((n, n, 4))
    unit = n // 8
    cell = 2 * unit
    k = cell / 512  # Everything below is in pixels of a 512 pixel place.
    greens = (0x4A7034, 0x64904A, 0x8AAC5D)

    def green(rng, shades=greens):
        return ramp(np.array([rng.random()]), *shades)[0]

    def dot(c, x, y, r, color, tip=None):
        c.stroke(x - r, y, 0.0, 2 * r, 2 * r, color, tip, shape="dab")

    def stalk(c, rng, spread, low, high, width, middle=0.075, shades=greens, shape="blade"):
        """A blade or stem from the bottom; returns its tip."""
        x = cell / 2 + rng.normal(0, cell * middle)
        lean = np.clip(rng.normal(0, spread) + (x - cell / 2) / cell * 1.6, -0.7, 0.7)
        length = rng.uniform(low, high) * cell * (1 - 0.25 * abs(lean))
        color = green(rng, shades)
        c.stroke(x, cell + 2, np.pi / 2 - lean, length, width * k * rng.uniform(0.8, 1.2), color * 0.72, color * 1.15,
                 bend=lean * 0.22, shape=shape, rib=0.1 if shape == "leaf" else 0.0)
        end, angle = length * 0.96, np.pi / 2 - lean
        return (x + np.cos(angle) * end + np.sin(angle) * lean * 0.22 * end,
                cell + 2 - np.sin(angle) * end + np.cos(angle) * lean * 0.22 * end)

    def head(c, rng, x, y, size, petals, color, middle, fat=5.2, heart=0.34):
        turn = rng.uniform(0, TAU)
        for i in range(petals):
            a = turn + i * TAU / petals
            f = rng.uniform(0.92, 1.05)
            c.stroke(x, y, a, size, size * fat / petals, color * 0.80 * f, color * 1.04 * f, shape="leaf", rib=0.06)
        if middle is not None:
            dot(c, x, y, size * heart, middle * 0.92, middle * 1.05)

    def inside(x, y, edge):
        return np.clip(x, edge, cell - edge), np.clip(y, edge, cell - edge)

    def keep(name, c):
        u, v, w, h = GARDEN[name]
        picture = c.cutout()
        left = (cell - w * unit) // 2
        picture = picture[cell - h * unit if h == 2 else (cell - unit) // 2 :][: h * unit, left : left + w * unit].copy()
        picture[:3, :, 3] = 0
        picture[:, :3, 3] = picture[:, -3:, 3] = 0
        out[v * unit : (v + h) * unit, u * unit : (u + w) * unit] = picture

    def clump(name, seed, blades, flowers, paint, spread=0.33, blade=(0.28, 0.55), width=22, reach=(0.55, 0.84), edge=48,
              leaf="blade", shades=greens, stem=8):
        rng = np.random.default_rng(seed)
        c = Canvas(cell, wrap=False)
        for _ in range(blades):
            stalk(c, rng, spread, *blade, width, shades=shades, shape=leaf)
        tips = [inside(*stalk(c, rng, 0.27, *reach, stem), edge * k) for _ in range(flowers)]
        for i, (x, y) in enumerate(sorted(tips, key=lambda t: t[1])):
            paint(c, rng, x, y, i)
        keep(name, c)

    def pick(rng, *colors):
        return rgb(colors[rng.integers(len(colors))])

    def poppy(c, rng, x, y, i):
        color = pick(rng, 0xD23A2B, 0xDD4A33, 0xC43026)
        head(c, rng, x, y, rng.uniform(42, 54) * k, 5, color, None, fat=7.5)
        dot(c, x, y, 13 * k, rgb(0x33241F))
        dot(c, x, y, 6 * k, rgb(0x8A9A55))
    clump("poppy", 601, 30, 10, poppy)

    def daisy(c, rng, x, y, i):
        head(c, rng, x, y, rng.uniform(32, 42) * k, 12, rgb(0xF2EBDD), rgb(0xE9B436), fat=7.0, heart=0.36)
    clump("daisy", 602, 32, 16, daisy, reach=(0.42, 0.84), edge=40)

    def spike(low, high, *colors, wide=15, size=22):
        def paint(c, rng, x, y, i):
            length = rng.uniform(low, high) * k
            count = int(length / (7 * k))
            for j in range(count):
                t = j / count
                color = pick(rng, *colors) * rng.uniform(0.88, 1.08)
                side = -1 if j % 2 else 1
                c.stroke(x + side * 2 * k, y + t * length, np.pi / 2 - side * 0.7, size * k, wide * (0.55 + 0.45 * t) * k,
                         color * 0.8, color * 1.1, shape="leaf")
        return paint
    clump("lavender", 603, 34, 20, spike(105, 150, 0x7D63B8, 0x9179C9, 0x6A52A3), blade=(0.35, 0.6), width=12, reach=(0.62, 0.92),
          edge=30, shades=(0x5F7D58, 0x7B9670, 0x9DB48C), stem=6)

    def tulip(c, rng, x, y, i):
        color = rgb((0xD5402F, 0xEFBE3C, 0xE0788C, 0xD5402F, 0xF0E3CF)[i % 5])
        y += 34 * k
        for lean, f in ((0.32, 0.86), (-0.32, 0.92), (0.0, 1.0)):
            c.stroke(x, y + 14 * k, np.pi / 2 + lean, 78 * k, 46 * k, color * 0.78 * f, color * 1.05 * f, shape="leaf", rib=0.05)
    clump("tulip", 604, 15, 10, tulip, spread=0.30, blade=(0.40, 0.66), width=44, reach=(0.62, 0.86), leaf="leaf", edge=52)

    def marigold(c, rng, x, y, i):
        color = pick(rng, 0xE88B22, 0xF0A72E, 0xDD6F1E)
        size = rng.uniform(32, 42) * k
        head(c, rng, x, y, size, 11, color * 0.86, None, fat=8)
        head(c, rng, x, y, size * 0.72, 9, color, None, fat=8)
        head(c, rng, x, y, size * 0.42, 7, color * 1.08, None, fat=8)
    clump("marigold", 605, 44, 17, marigold, blade=(0.25, 0.58), width=24, reach=(0.36, 0.76), edge=44)

    def bluebell(c, rng, x, y, i):
        side = 1 if x > cell / 2 else -1
        for j in range(6):
            t = j / 5
            bx, by = x + side * (26 * (1 - t) ** 2 - 4) * k, y + (22 + 118 * t - 40 * (1 - t)) * k
            color = pick(rng, 0x5468C4, 0x6A7FD6, 0x4C5BB0)
            bell = -np.pi / 2 + side * (0.35 if j % 2 else -0.45)
            c.stroke(bx, by, bell, 38 * k, 25 * k, color * 0.85, color * 1.12, shape="leaf", rib=0.05)
    clump("bluebell", 606, 34, 12, bluebell, blade=(0.38, 0.66), width=17, reach=(0.62, 0.86), edge=50)

    def tower(name, seed, stems, paint, leaves=9, height=(0.80, 0.93)):
        """One to three tall stems in a place half as wide as high."""
        rng = np.random.default_rng(seed)
        c = Canvas(cell, wrap=False)
        for i in range(leaves):  # Broad leaves at the foot.
            color = green(rng)
            side = 1 if i % 2 else -1
            c.stroke(cell / 2 + side * 6 * k, cell + 2 - i * 9 * k, np.pi / 2 - side * rng.uniform(0.25, 1.15), rng.uniform(95, 135) * k,
                     rng.uniform(40, 58) * k, color * 0.74, color * 1.1, shape="leaf", rib=0.14)
        for i in range(stems):
            x = cell / 2 + (i - (stems - 1) / 2) * 74 * k
            top = cell * (1 - rng.uniform(*height) + 0.09 * i)
            lean = (i - (stems - 1) / 2) * 0.05
            color = rgb(0x5F8A48)
            c.stroke(x, cell + 2, np.pi / 2 - lean, cell - top, 11 * k, color * 0.8, color, shape="line")
            paint(c, rng, lambda t, x=x, top=top, lean=lean: (x + lean * (cell - top) * (1 - t), top + (cell - top) * t))
        keep(name, c)

    def foxglove(c, rng, at):
        for j in range(15):
            t = j / 14
            x, y = at(0.02 + 0.60 * t)
            size = 16 + 32 * t
            side = 1 if j % 2 else -1
            color = mix(rgb(0xD690B8), rgb(0xB4528F), rng.random() * 0.8)
            c.stroke(x, y, -0.65 if side > 0 else np.pi + 0.65, size * k, size * 0.72 * k, color * 0.9, color * 1.12, shape="leaf", rib=0.05)
            if t > 0.4:
                dot(c, x + side * size * 0.52 * k, y + size * 0.42 * k, 5 * k, rgb(0xF0D5DC))
    tower("foxglove", 611, 2, foxglove)

    def hollyhock(*colors):
        def paint(c, rng, at):
            for j in range(11):
                t = j / 10
                x, y = at(0.03 + 0.66 * t)
                size = (13 + 25 * t) * k
                if j % 3 == 1 and t > 0.3:
                    color, a = green(rng), rng.choice((0.2, np.pi - 0.2))
                    c.stroke(x, y, a, 62 * k, 48 * k, color * 0.8, color * 1.1, shape="leaf", rib=0.12)
                x += (14 if j % 2 else -14) * t * k
                color = pick(rng, *colors)
                head(c, rng, x, y, size, 5, color, rgb(0xF1DC8C), fat=7.5, heart=0.24)
        return paint
    tower("hollyhock_pink", 612, 1, hollyhock(0xD9688A, 0xE58DA2, 0xC24C72))
    tower("hollyhock_cream", 613, 1, hollyhock(0xF0DFAE, 0xF2E9D3, 0xE9C678))

    def delphinium(c, rng, at):
        for j in range(34):
            t = j / 33
            x, y = at(0.02 + 0.58 * t)
            color = pick(rng, 0x4664C0, 0x5C80D4, 0x7466C4)
            head(c, rng, x + rng.normal(0, 2 + 13 * t) * k, y, (10 + 11 * t) * k, 5, color, rgb(0xEDE6F0), fat=7, heart=0.22)
    tower("delphinium", 614, 2, delphinium)

    def leafy(c, rng, count, radius, long, wide, shades, middle=(0.5, 0.5), squash=1.0):
        for i in range(count):
            t = i / count
            r = cell * radius * (1 - t) ** 0.7 * rng.uniform(0.8, 1.1)
            a = i * 2.39996 + rng.normal(0, 0.3)
            color = green(rng, shades) * (0.86 + 0.2 * t)
            size = rng.uniform(0.8, 1.15) * k
            c.stroke(cell * middle[0] + np.cos(a) * r, cell * middle[1] - np.sin(a) * r * squash, a + rng.normal(0, 0.5), long * size,
                     wide * size, color * 0.8, color * 1.08, shape="leaf", rib=0.14)

    def rose(c, rng, x, y, size, color):
        head(c, rng, x, y, size, 6, color * 0.88, None, fat=8.5)
        head(c, rng, x, y, size * 0.68, 5, color, None, fat=8.5)
        dot(c, x, y, size * 0.30, color * 0.74)
        dot(c, x + size * 0.05, y - size * 0.05, size * 0.17, color * 1.05)

    def spray(name, seed, colors, blooms, size, leaf=(62, 40), paint=rose, shades=(0x3F6630, 0x568040, 0x7CA254), radius=0.31):
        """Leaves with flowers on them, for walls, trellises and bushes."""
        rng = np.random.default_rng(seed)
        c = Canvas(cell, wrap=False)
        leafy(c, rng, 95, radius, *leaf, shades)
        for i in range(blooms):
            r, a = cell * radius * 1.08 * np.sqrt((i + 0.5) / blooms), i * 2.39996 + 0.7
            paint(c, rng, cell / 2 + r * np.cos(a) + rng.normal(0, 9) * k, cell / 2 + r * np.sin(a) + rng.normal(0, 9) * k,
                  size * rng.uniform(0.8, 1.15) * k, pick(rng, *colors))
        keep(name, c)
    spray("rose_pink", 621, (0xD8546C, 0xE68A98, 0xCB3F52), 15, 34)
    spray("rose_cream", 622, (0xF1E3C8, 0xF0CF86, 0xF3EADB), 15, 34)

    def simple(c, rng, x, y, size, color):
        head(c, rng, x, y, size, 5, color, mix(color, rgb(0xF6ECD8), 0.75), fat=7.5, heart=0.22)

    def cluster(c, rng, x, y, size, color):
        for i in range(7):
            head(c, rng, x + rng.normal(0, size * 0.42), y + rng.normal(0, size * 0.36), size * 0.45, 5, color * rng.uniform(0.86, 1.08), None, fat=8)
    spray("geranium", 623, (0xD43A30, 0xDE4B3C, 0xC93040), 15, 38, leaf=(54, 50), paint=cluster)
    spray("petunia", 624, (0x8C58B8, 0xB478C8, 0xE6D4EC, 0x9A3F9A), 25, 31, leaf=(46, 32), paint=simple)

    # Ivy: leaves with three points, thinning out to all sides.
    rng = np.random.default_rng(631)
    c = Canvas(cell, wrap=False)
    for i in range(125):
        t = i / 125
        r, a = 0.40 * cell * (1 - t) ** 0.6 * rng.uniform(0.85, 1.08), i * 2.39996
        x, y = cell / 2 + r * np.cos(a), cell / 2 + r * np.sin(a)
        color = green(rng, (0x2F5A33, 0x44733C, 0x6C9650)) * (0.85 + 0.2 * t)
        down, size = -np.pi / 2 + rng.normal(0, 0.5), rng.uniform(34, 48) * k
        for lean, f in ((1.05, 0.78), (-1.05, 0.78), (0.0, 1.0)):
            c.stroke(x, y, down + lean, size * f, size * 0.62, color * 0.82, color * 1.1, shape="leaf", rib=0.18)
    keep("ivy", c)

    def tiny(c, rng, x, y, i):
        for j in range(5):
            dot(c, x + rng.normal(0, 9) * k, y + rng.normal(0, 12) * k, 6 * k, pick(rng, 0x9C86CC, 0xC9B7E0, 0xE9E2EE))
    clump("herbs", 632, 95, 13, tiny, spread=0.42, blade=(0.30, 0.72), width=17, reach=(0.55, 0.76), edge=34, leaf="leaf",
          shades=(0x5B7A4E, 0x7F9C6A, 0xA9BD8E), stem=9)

    # Pansies: low, in all colours.
    def pansy(c, rng, x, y, i):
        a, b = ((0x6E4BA8, 0xEBC54A), (0xEDC03A, 0x7A4A28), (0xF0E6E2, 0x6E4BA8), (0xB23A4E, 0xEBC54A), (0x5C78CE, 0xF0E6D0))[i % 5]
        head(c, rng, x, y, rng.uniform(27, 35) * k, 5, rgb(a), rgb(b), fat=8, heart=0.36)
    clump("pansy", 633, 62, 22, pansy, spread=0.45, blade=(0.18, 0.40), width=30, reach=(0.22, 0.52), edge=38, leaf="leaf")

    # Single things in places of one unit, painted in the middle.
    def small(name, seed, paint):
        c = Canvas(cell, wrap=False)
        paint(c, np.random.default_rng(seed), cell / 2, cell / 2)
        keep(name, c)

    def sunflower(c, rng, x, y):
        for ring, (count, size, tone) in enumerate(((17, 120, 0.90), (15, 108, 1.04))):
            for i in range(count):
                color = mix(rgb(0xEDB02A), rgb(0xF4C83E), rng.random()) * tone
                c.stroke(x, y, (i + 0.5 * ring) * TAU / count + rng.normal(0, 0.05), size * k, 36 * k, color * 0.8, color * 1.05, shape="leaf", rib=0.08)
        dot(c, x, y, 57 * k, rgb(0x5A3A20))
        for i in range(120):
            r = 53 * k * np.sqrt((i + 0.5) / 120)
            color = mix(rgb(0x7E5529), rgb(0x46301F), rng.random()) if r < 34 * k else mix(rgb(0x9A6A2C), rgb(0x6B4522), rng.random())
            dot(c, x + r * np.cos(i * 2.39996), y + r * np.sin(i * 2.39996), 5 * k, color)
    small("sunflower", 641, sunflower)

    def big_leaf(c, rng, x, y):  # Its stalk is at the bottom.
        foot = y + 122 * k
        color = rgb(0x5E8A43)
        for lean, f in ((0.62, 0.72), (-0.62, 0.72), (0.0, 1.0)):
            c.stroke(x, foot, np.pi / 2 + lean, 238 * f * k, 142 * f * k, color * 0.80, color * 1.18, shape="leaf", rib=0.18)
        for lean in (0.5, -0.5):
            for t in (0.25, 0.42, 0.58):
                c.stroke(x, foot - 238 * t * k, np.pi / 2 + lean * 1.7, 58 * k, 4 * k, color * 1.3, shape="line", opacity=0.6)
    small("leaf", 642, big_leaf)

    def cabbage(c, rng, x, y):  # Seen from the side it unrolls to, its foot at the bottom.
        foot = y + 120 * k
        color = rgb(0x8DB07A)
        for i, lean in enumerate((0.75, -0.75, 0.38, -0.38, 0.0)):
            c.stroke(x, foot, np.pi / 2 + lean, 226 * k * (1 - 0.18 * abs(lean)), 150 * k, color * (0.72 + 0.05 * i), color * (1.02 + 0.05 * i),
                     shape="leaf", rib=0.1)
        for lean in (0.0, 0.3, -0.3, 0.6, -0.6):
            c.stroke(x, foot, np.pi / 2 + lean, 190 * k, 7 * k, rgb(0xDCE4BE), rgb(0xB7CC98), shape="blade", opacity=0.8)
    small("cabbage", 643, cabbage)

    def bean(c, rng, x, y):
        for i in range(24):
            r, a = 88 * k * (1 - i / 24) ** 0.6, i * 2.39996
            color = green(rng, (0x4E7E36, 0x6C9C48, 0x93B962))
            for lean, f in ((1.2, 0.8), (-1.2, 0.8), (0.0, 1.0)):
                c.stroke(x + r * np.cos(a), y + r * np.sin(a), -np.pi / 2 + rng.normal(0, 0.4) + lean, 44 * f * k, 30 * k, color * 0.82, color * 1.1,
                         shape="leaf", rib=0.12)
        for i in range(5):
            bx, by = x + rng.uniform(-70, 70) * k, y + rng.uniform(-80, 30) * k
            if i < 3:
                c.stroke(bx, by, -np.pi / 2 + rng.normal(0, 0.15), 74 * k, 13 * k, rgb(0x7FAE4C), rgb(0xA9CB72), shape="leaf")
            head(c, rng, bx + 14 * k, by, 15 * k, 4, rgb(0xE2553C), None, fat=6)
    small("bean", 644, bean)
    return out


# Places in the atlas `prop_garden`: column, row, width, height in units of 1/8.
GARDEN = {
    "poppy": (0, 0, 2, 2), "daisy": (2, 0, 2, 2), "lavender": (4, 0, 2, 2), "tulip": (6, 0, 2, 2),
    "marigold": (0, 2, 2, 2), "bluebell": (2, 2, 2, 2), "foxglove": (4, 2, 1, 2), "hollyhock_pink": (5, 2, 1, 2),
    "hollyhock_cream": (6, 2, 1, 2), "delphinium": (7, 2, 1, 2),
    "rose_pink": (0, 4, 2, 2), "ivy": (2, 4, 2, 2), "geranium": (4, 4, 2, 2), "herbs": (6, 4, 2, 2),
    "sunflower": (0, 6, 1, 1), "leaf": (1, 6, 1, 1), "cabbage": (0, 7, 1, 1), "bean": (1, 7, 1, 1),
    "rose_cream": (2, 6, 2, 2), "petunia": (4, 6, 2, 2), "pansy": (6, 6, 2, 2),
}


def net(n=512, cells_=8):
    """Fishing net with square meshes, seen on the diagonal; 1 m."""
    y, x = np.mgrid[0:n, 0:n] / n
    wave = 0.010 * (noise(n, 181, 4, 2.0) - 0.5)
    a, b = ((x + y + wave) * cells_) % 1.0, ((x - y + wave) * cells_) % 1.0
    a, b = np.minimum(a, 1 - a), np.minimum(b, 1 - b)
    line = np.minimum(a, b)
    knot = np.hypot(a, b)
    alpha = np.maximum(smooth(0.150, 0.125, line), smooth(0.26, 0.23, knot))
    twist = np.sin((x * 5 + y * 3) * cells_ * TAU)
    image = ramp(0.5 + 0.25 * twist + 0.6 * (noise(n, 182, 5) - 0.5), 0x6E5A3C, 0x8F7A54, 0xA99468)
    image = mix(image, np.broadcast_to(rgb(0x6A5638), (n, n, 3)), smooth(0.22, 0.12, knot) * 0.6)
    return np.dstack([image, alpha])


def seaweed(n=512):
    """Left half: wrack growing from the bottom edge. Right half: a washed-up
    tangle seen from above."""
    out = np.zeros((n, n, 4))
    half = n // 2
    colors = (0x33401F, 0x47522A, 0x5E6032, 0x6B5630)
    rng = np.random.default_rng(16)
    c = Canvas(n, wrap=False)
    for i in range(44):
        x = half * (0.5 + rng.normal(0, 0.15))
        lean = np.clip(rng.normal(0, 0.16) + (x / half - 0.5) * 0.5, -0.32, 0.32)
        color = ramp(np.array([0.75 * rng.random()]), *colors)[0]
        length = n * rng.uniform(0.45, 0.95)
        c.stroke(x, n + 2, np.pi / 2 - lean, length, rng.uniform(11, 19), color * 0.75, color * 1.2,
                 shape="leaf", rib=0.12, bend=rng.normal(0, 0.12))
    left = c.cutout()
    c = Canvas(n, wrap=False)
    middle = half * 1.5
    for i in range(80):
        a, r = rng.uniform(0, TAU), half * 0.24 * np.sqrt(rng.random())
        x, y = middle + r * np.cos(a), n * 0.5 + 1.7 * r * np.sin(a)
        color = ramp(np.array([rng.random()]), *colors)[0]
        c.stroke(x, y, a + rng.normal(0, 0.9), rng.uniform(60, 105), rng.uniform(11, 20), color * 0.75, color * 1.15,
                 shape="leaf", rib=0.12, bend=rng.normal(0, 0.35))
    right = c.cutout()
    out[:, :half], out[:, half:] = left[:, :half], right[:, half:]
    for edge in (slice(0, 3), slice(half - 3, half + 3), slice(n - 3, n)):
        out[:, edge, 3] = 0
    out[:3, :, 3] = 0
    return out


ALL = {
    "ground_grass": ground_grass,
    "ground_dirt": ground_dirt,
    "ground_cobble": ground_cobble,
    "ground_sand": ground_sand,
    "ground_turf_edge": ground_turf_edge,
    "prop_stone_wall": stone_wall,
    "prop_stone_plain": stone_plain,
    "prop_roof_tiles": roof_tiles,
    "prop_plaster": plaster,
    "prop_wood": wood,
    "prop_thatch": thatch,
    "prop_cloth": cloth,
    "prop_paint": paint_mottled,
    "prop_metal": metal,
    "prop_rock": rock,
    "prop_bark": bark,
    "prop_leaves": leaves,
    "prop_needles": needles,
    "prop_plants": plants,
    "prop_garden": garden,
    "prop_net": net,
    "prop_seaweed": seaweed,
}


# Also as a height map: 0 is the lowest point, 1 the highest. How far apart they
# are in metres is printed, and written down in STYLE.md.
HEIGHTS = ("ground_grass", "ground_dirt", "ground_cobble", "ground_sand", "prop_stone_wall", "prop_roof_tiles", "prop_thatch")


def write(folder, name, made):
    path = lambda end: os.path.join(folder, name + end + ".png")
    if not isinstance(made, Surface):
        save_png(path(""), made)  # Leaves and plants: only colours.
        return [path("")]
    save_png(path(""), made.color)
    save_png(path("_n"), normals(made.height, made.metres, made.strength), color=False)
    depth = np.ptp(made.height)
    rough = np.broadcast_to(made.rough, made.height.shape)
    save_png(path("_orm"), np.dstack([np.ones_like(rough), rough, np.full_like(rough, made.metal)]), color=False)
    files = [path(""), path("_n"), path("_orm")]
    if name in HEIGHTS:
        save_height(path("_h"), (made.height - made.height.min()) / depth)
        files.append(path("_h"))
    up = (normals(made.height, made.metres, made.strength)[..., 2] * 255 - 128) / 127
    slope = np.degrees(np.arccos(np.clip(up, -1, 1)))
    print(f"surface {name}: {depth * 1000:.1f} mm deep, leaning {np.sqrt((slope**2).mean()):.1f} degrees on average, "
          f"95 % below {np.percentile(slope, 95):.0f}; colours {to_linear(made.color).mean():.3f}", flush=True)
    return files


def build(folder, only=None):
    os.makedirs(folder, exist_ok=True)
    for name, make in ALL.items():
        if only and name not in only:
            continue
        files = write(folder, name, make())
        print(f"texture {name}: {', '.join(str(os.path.getsize(f) // 1024) for f in files)} KB", flush=True)


if __name__ == "__main__":
    # blender -b --factory-startup --python textures.py -- FOLDER [NAME...]
    arguments = sys.argv[sys.argv.index("--") + 1 :]
    build(arguments[0], arguments[1:])
