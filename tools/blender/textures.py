"""Paints every texture of the world props and the ground, procedurally.

Textures marked "neutral" are light and nearly grey: the models tint them with
vertex colours, so one picture serves dark beams, green shutters and so on.
Their mean linear brightness is NEUTRAL, which kit.py divides out again.
"""

import os
import sys

import numpy as np

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from paint import (Canvas, blur, cells, mix, neutral, noise, painterly, ramp, relief, rgb,
                   save_png, scattered, smooth, times, warp)

NEUTRAL = 0.50
TAU = 2 * np.pi


# --- ground ------------------------------------------------------------------

def ground_grass(n=1024):
    rng = np.random.default_rng(1)
    broad = noise(n, 11, 3, 2.2)
    patch = noise(n, 12, 9, 1.8)
    base = ramp(0.25 + 0.5 * broad, 0x55753A, 0x628343, 0x6F8D4A)
    c = Canvas(n, times(base, 0.86 + 0.2 * patch))
    dark, mid, light, dry = rgb(0x577A3D), rgb(0x6C924D), rgb(0x87A95A), rgb(0xA9AB66)
    for i in range(15000):
        x, y = rng.uniform(0, n, 2)
        t = np.clip(broad[int(y), int(x)] * 0.7 + patch[int(y), int(x)] * 0.3 + rng.normal(0, 0.14), 0, 1)
        t = t * (0.55 + 0.45 * i / 15000)
        color = mix(dark, mid, min(t * 2, 1)) if t < 0.5 else mix(mid, light, t * 2 - 1)
        if rng.random() < 0.03:
            color = mix(color, dry, 0.6)
        angle = np.pi / 2 + rng.normal(0, 0.75)
        c.stroke(x, y, angle, rng.uniform(20, 46), rng.uniform(4, 7.5), color * 0.9, color * 1.08,
                 bend=rng.normal(0, 0.25), dark_base=0.22)
    # Clover, a little lighter, to break up the blades.
    for _ in range(90):
        x, y = rng.uniform(0, n, 2)
        turn = rng.uniform(0, TAU)
        color = mix(rgb(0x6A924B), rgb(0x7DA257), rng.random())
        for k in range(3):
            c.stroke(x, y, turn + k * TAU / 3, 11, 10, color, color * 1.1, shape="leaf", rib=0.12)
    return painterly(c.color, 1)


def ground_dirt(n=1024):
    rng = np.random.default_rng(2)
    broad, fine = noise(n, 21, 3, 2.0), noise(n, 22, 14, 1.3)
    height = broad * 0.6 + fine * 0.4
    image = ramp(0.15 + 0.7 * height, 0x7A5C3E, 0x937150, 0xA98762, 0xB99A73)
    image = times(image, relief(height, 0.9, 0.5))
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
    color = times(times(color, shade), relief(dome, 1.6, 0.0))
    shadow = blur(np.roll(stone, (4, 3), (0, 1)), 3) * 0.32 * (1 - stone)
    image = mix(times(image, 1 - shadow), color, stone * 0.92)
    # A few tufts of straw and dead grass.
    c = Canvas(n, image)
    for _ in range(240):
        x, y = rng.uniform(0, n, 2)
        color = mix(rgb(0xB79E6C), rgb(0x8C7A4C), rng.random())
        c.stroke(x, y, rng.uniform(0, TAU), rng.uniform(12, 30), 3, color, bend=rng.normal(0, 0.3), opacity=0.7)
    return c.color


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
    color = times(color, relief(height, 0.55, 0.35, 26))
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
            c.stroke(x, y, np.pi / 2 + rng.normal(0, 0.8), rng.uniform(9, 20), 4, color * 0.85, color)
    return c.color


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
    color = times(color, relief(height, 0.6, 0.30, 20))
    color = painterly(color, 4)
    mortar = times(ramp(noise(n, 46, 20, 1.2), 0x6F675C, 0x857C6E), 0.95)
    return neutral(mix(mortar, color, stone), NEUTRAL)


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
    # The row above throws a shadow on the top of each tile; the end is worn.
    light = (0.60 + 0.40 * smooth(0.0, 0.30, f)) * rounded + 0.14 * smooth(0.16, 0.02, np.abs(end - f - 0.05))
    color = painterly(times(color, light * (0.94 + 0.12 * grain)), 3)
    gap = times(np.broadcast_to(rgb(0x6B625C), (n, n, 3)), 0.75 + 0.3 * grain)
    return neutral(mix(gap, color, tile), NEUTRAL)


def plaster(n=512):
    """Neutral. Trowelled lime plaster."""
    broad, dabs = noise(n, 61, 3, 2.0), noise(n, 62, 6, 1.9, (1, 1.6))
    height = broad * 0.4 + dabs * 0.6
    image = ramp(0.2 + 0.6 * height, 0xB9AF9F, 0xCBC2B2, 0xDAD2C4)
    image = painterly(times(image, relief(height, 0.30, 0.16)), 5)
    return neutral(image, NEUTRAL)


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
    image = times(image, relief(grain, 0.35, 0.5))
    cracks = smooth(0.30, 0.22, warp(noise(n, 74, 12, 1.4, (14, 1)), 0 * bend, bend * n))
    image = times(image, (1 - 0.38 * cracks) * (1 - 0.42 * ring))
    return neutral(painterly(image, 2), NEUTRAL)


def thatch(n=512):
    """Straw lying along V, the ends towards the bottom. Also used for hay."""
    rng = np.random.default_rng(8)
    c = Canvas(n, np.broadcast_to(rgb(0x7C6233), (n, n, 3)))
    broad = noise(n, 82, 5, 1.6, (1, 2))
    for _ in range(4600):
        x, y = rng.uniform(0, n, 2)
        t = 0.7 * rng.random() + 0.3 * broad[int(y), int(x)]
        color = mix(rgb(0x9A7C42), rgb(0xE6C982), t)
        if rng.random() < 0.12:
            color = mix(color, rgb(0x8C8258), 0.6)
        c.stroke(x, y, -np.pi / 2 + rng.normal(0, 0.09), rng.uniform(90, 150), rng.uniform(4, 7.5),
                 color * 0.82, color * 1.06, bend=rng.normal(0, 0.05), shape="line")
    return painterly(c.color, 1)


def cloth(n=512):
    """Awning cloth: broad red and cream stripes along V."""
    y, x = np.mgrid[0:n, 0:n] / n
    x = x + (noise(n, 91, 4, 2.0) - 0.5) * 0.012
    s = (x * 4) % 1.0
    red = smooth(0.0, 0.03, s) * smooth(0.53, 0.50, s)
    folds = noise(n, 92, 5, 1.8, (1, 4))
    image = mix(np.broadcast_to(rgb(0xEADFC3), (n, n, 3)), np.broadcast_to(rgb(0xB5402F), (n, n, 3)), red)
    weave = noise(n, 93, 40, 0.8)
    image = times(image, (0.86 + 0.24 * folds) * (0.95 + 0.10 * weave))
    return painterly(image, 2)


def paint_mottled(n=256):
    """Neutral. Brushed paint, metal and glass: only slight variation."""
    t = noise(n, 95, 4, 1.7, (2, 1)) * 0.6 + noise(n, 96, 14, 1.4) * 0.4
    return neutral(painterly(ramp(t, 0xB4B4B4, 0xCBCBCB, 0xDDDDDD), 3), NEUTRAL)


# --- nature ------------------------------------------------------------------

def rock(n=1024):
    """Neutral. Large soft planes with cracks and lichen."""
    broad, mid = noise(n, 101, 3, 2.0), noise(n, 102, 6, 2.0, (1, 1.6))
    height = broad * 0.5 + mid * 0.5
    owner, border = cells(n, scattered(4, 4, 103, 0.4), 90 * (noise(n, 104, 4) - 0.5), 90 * (noise(n, 105, 4) - 0.5))
    plane = np.random.default_rng(10).uniform(-0.12, 0.12, 16)[owner]
    crack = smooth(0.010, 0.001, border) * smooth(0.40, 0.60, noise(n, 106, 5))
    image = ramp(0.15 + 0.7 * height + plane, 0x8A8782, 0xA9A59E, 0xC2BEB5, 0xD6D1C6)
    image = times(image, relief(height, 0.9, 0.45, 20) * (1 - 0.35 * crack))
    lichen = smooth(0.62, 0.72, noise(n, 107, 10, 1.4)) * 0.35
    image = mix(image, np.broadcast_to(rgb(0xBFC19A), (n, n, 3)), lichen)
    return neutral(painterly(image, 7), NEUTRAL)


def bark(n=512):
    """Bark ridges along V."""
    ridges = noise(n, 111, 9, 1.3, (1, 5))
    points = scattered(9, 3, 112, 0.35)
    owner, border = cells(n, points, 40 * (noise(n, 113, 6) - 0.5), 60 * (noise(n, 114, 6) - 0.5))
    plate = smooth(0.0, 0.028, border)
    height = plate * 0.7 + ridges * 0.5
    tone = np.random.default_rng(11).random(len(points))[owner]
    image = ramp(height * 0.65 + tone * 0.22, 0x453222, 0x6A4E36, 0x8A6A4B, 0xA58561)
    image = times(image, relief(height, 0.5, 0.35))
    moss = smooth(0.60, 0.75, noise(n, 115, 4, 1.7)) * 0.35
    image = mix(image, np.broadcast_to(rgb(0x6F7D45), (n, n, 3)), moss * plate)
    return painterly(image, 3)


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


ALL = {
    "ground_grass": ground_grass,
    "ground_dirt": ground_dirt,
    "ground_cobble": ground_cobble,
    "prop_stone_wall": stone_wall,
    "prop_roof_tiles": roof_tiles,
    "prop_plaster": plaster,
    "prop_wood": wood,
    "prop_thatch": thatch,
    "prop_cloth": cloth,
    "prop_paint": paint_mottled,
    "prop_rock": rock,
    "prop_bark": bark,
    "prop_leaves": leaves,
    "prop_needles": needles,
    "prop_plants": plants,
}


def build(folder, only=None):
    os.makedirs(folder, exist_ok=True)
    for name, make in ALL.items():
        if only and name not in only:
            continue
        path = os.path.join(folder, name + ".png")
        save_png(path, make())
        print(f"texture {name}: {os.path.getsize(path) // 1024} KB", flush=True)


if __name__ == "__main__":
    # blender -b --factory-startup --python textures.py -- FOLDER [NAME...]
    arguments = sys.argv[sys.argv.index("--") + 1 :]
    build(arguments[0], arguments[1:])
