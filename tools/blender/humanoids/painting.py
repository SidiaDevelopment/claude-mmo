"""Paints the parts of a model: every function gets a `Spot` (all texels of one
part, with their place on the body) and returns colours 0..1 in sRGB values.
Beside it they write down on the `Spot` how the place feels: `h` is its height
in metres, `rough` and `metal` go into the other map (../relief.py). A paint that
says nothing is flat and matte.
"""

import struct
import zlib

import numpy as np


def rgb(value):
    return np.array([(value >> 16 & 255) / 255, (value >> 8 & 255) / 255, (value & 255) / 255])


def smooth(low, high, x):
    t = np.clip((x - low) / (high - low), 0.0, 1.0)
    return t * t * (3.0 - 2.0 * t)


def _hash(x, y, z, seed):
    h = (x * 374761393 + y * 668265263 + z * 2147483647 + seed * 1274126177) & 0xFFFFFFFF
    h = ((h ^ (h >> 13)) * 1274126177) & 0xFFFFFFFF
    h = ((h ^ (h >> 16)) * 2246822519) & 0xFFFFFFFF
    return ((h ^ (h >> 15)) & 0xFFFFFF) / 0xFFFFFF


def noise(p, scale, seed=0):
    """Value noise in space, 0..1; `scale` = features per metre, or per axis."""
    q = p * np.asarray(scale, float) + 1000.0 + seed * 7.31
    i = np.floor(q).astype(np.int64)
    f = q - i
    f = f * f * f * (f * (f * 6 - 15) + 10)
    out = 0.0
    for dx in (0, 1):
        for dy in (0, 1):
            for dz in (0, 1):
                w = ((f[..., 0] if dx else 1 - f[..., 0]) * (f[..., 1] if dy else 1 - f[..., 1])
                     * (f[..., 2] if dz else 1 - f[..., 2]))
                out = out + w * _hash(i[..., 0] + dx, i[..., 1] + dy, i[..., 2] + dz, seed)
    return out


def cloud(p, scale, seed=0, octaves=3):
    total, weight = 0.0, 0.0
    scale = np.asarray(scale, float)
    for k in range(octaves):
        total = total + noise(p, scale * 2.03**k, seed + 17 * k) * 0.55**k
        weight += 0.55**k
    return np.clip((total / weight - 0.5) * 1.5 + 0.5, 0, 1)


def mix(a, b, t):
    t = np.asarray(t)
    if t.ndim == 2:
        t = t[..., None]
    return a * (1 - t) + b * t


def shade(color, factor):
    """Lighter towards warm, darker towards cool, as a painter would."""
    factor = np.asarray(factor)[..., None]
    tone = np.array([1.0, 1.0, 1.0]) + (factor - 1) * np.array([0.10, 0.0, -0.18])
    return color * factor * tone


# Dark, strong colours turn pale where they mirror the sky, so only metal, eyes
# and what is wet is much smoother than this.
MATTE = 0.96


def weave(s, period=0.0085, high=0.034):
    """Threads over and under each other, never finer than can be shown;
    `high`: their height as a share of the period."""
    period = max(period, 4.6 * s.texel)
    a, b = s.x * np.pi / period, s.y * np.pi / period
    over = np.sin(a) ** 2 * np.abs(np.cos(b)) + np.cos(a) ** 2 * np.abs(np.sin(b))
    return high * period * over


def seams(s, h):
    """Clothes are sewn: a hem along the edges, and on wide tubes a seam down
    each side."""
    if min(s.width, s.height) < 0.10:
        return h
    hem = smooth(0.0165, 0.0135, s.edge)
    h = h + 0.0011 * hem - 0.0007 * np.exp(-((s.edge - 0.0175) / 0.0028) ** 2)
    if s.wrap and s.width > 0.22:
        for at in (0.25, 0.75):
            off = (s.u - at) * s.width
            h = h - 0.0013 * np.exp(-(off / 0.0026) ** 2) + 0.0007 * np.exp(-((off - 0.008) / 0.005) ** 2)
    return h


class Spot:
    """p, n: position and normal at rest. u: 0..1 around (0.5 = front), v: 0..1
    along; x, y: the same in metres. rx, ry: metres from the nearer end."""

    def __init__(self, p, n, u, v, width, height, wrap):
        self.p, self.n = p, n
        self.u, self.v = np.meshgrid(u, v)
        self.width, self.height = width, height
        self.x, self.y = self.u * width, self.v * height
        self.ry = np.minimum(self.y, height - self.y)
        self.rx = np.full_like(self.x, 9.0) if wrap else np.minimum(self.x, width - self.x)
        self.edge = np.minimum(self.rx, self.ry)
        self.h, self.rough, self.metal = np.zeros_like(self.x), np.full_like(self.x, MATTE), np.zeros_like(self.x)
        # Metres from one texel to the next: patterns cannot be finer.
        self.texel = max(width / len(u), height / len(v))
        self.wrap = wrap

    def base(self, color):
        return np.broadcast_to(rgb(color) if isinstance(color, int) else color, self.p.shape).copy()

    def feel(self, h, rough, metal=0.0):
        """What the whole part is made of."""
        self.h, self.rough, self.metal = (np.broadcast_to(a, self.x.shape).astype(float) for a in (h, rough, metal))

    def turn(self, share, rough=None, metal=None, h=None):
        """`share` (0..1) of a place becomes something else."""
        for name, value in (("h", h), ("rough", rough), ("metal", metal)):
            if value is not None:
                setattr(self, name, getattr(self, name) * (1 - share) + value * share)

    def cover(self, c, material, share):
        """Another material lies over the colours `c`."""
        below = self.h, self.rough, self.metal
        new = material(self)
        over = self.h, self.rough, self.metal
        self.h, self.rough, self.metal = (a * (1 - share) + b * share for a, b in zip(below, over))
        return mix(c, new, share)


# --- materials -------------------------------------------------------------------

def cloth(color, folds=0.5, fold_scale=(16, 3.5, 16), dirt=0.0, seed=1, light=0.13):
    def paint(s):
        c = s.base(color)
        broad = cloud(s.p, 5, seed)
        fold = cloud(s.p, fold_scale, seed + 3, 2)
        ridge = 1 - abs(2 * fold - 1)
        thread = np.sin(s.x * 2 * np.pi / 0.0065) * np.sin(s.y * 2 * np.pi / 0.0065)
        f = 1 + 0.20 * (broad - 0.5) + folds * (0.42 * (fold - 0.5) + 0.16 * (ridge - 0.6)) + 0.022 * thread
        f = f + light * (0.35 * s.n[..., 1] + 0.15 * s.n[..., 2])
        c = shade(c, f)
        if dirt:
            low = smooth(0.6, 0.0, s.p[..., 1]) * dirt * (0.4 + 0.9 * cloud(s.p, 9, seed + 9))
            c = mix(c, rgb(0x5E4B36), np.clip(low, 0, 0.8))
        s.feel(seams(s, 0.0055 * folds * (fold - 0.5) + 0.0018 * folds * ridge + weave(s)), MATTE)
        return c
    return paint


def leather(color, worn=0.5, seed=5, edge=0.012):
    def paint(s):
        c = s.base(color)
        broad, fine = cloud(s.p, 9, seed), cloud(s.p, 60, seed + 1, 2)
        f = 1 + 0.34 * (broad - 0.5) + 0.16 * (fine - 0.5) + 0.10 * s.n[..., 1]
        c = shade(c, f)
        scuffs = smooth(0.62, 0.85, cloud(s.p, (28, 50, 28), seed + 2, 2)) * 0.35
        rim = smooth(edge, edge * 0.25, s.edge) * (0.35 + 0.8 * cloud(s.p, 35, seed + 4, 2))
        # Grain: small pads with creases between them, and a few long wrinkles.
        crease = np.abs(2 * noise(s.p, 105, seed + 5) - 1)
        wrinkle = np.abs(2 * cloud(s.p, (26, 60, 26), seed + 6, 2) - 1)
        worn_off = np.clip(scuffs + rim, 0, 0.75) * worn
        s.feel(0.0009 * smooth(0.0, 0.45, crease) + 0.0010 * smooth(0.0, 0.25, wrinkle) + 0.0022 * broad, 0.76 + 0.10 * fine + 0.10 * worn_off)
        return mix(c, np.clip(rgb(color) * 1.55 + 0.05, 0, 1) if isinstance(color, int) else c * 1.4,
                   np.clip(scuffs + rim, 0, 0.75) * worn)
    return paint


# The colours of metal here have light and shade painted in, so only a part of
# them is a mirror; all of it would make them black under a dark sky.
METAL = 0.55


def metal(color, seed=8, edge=0.008, rust=0.0, dent=42):
    def paint(s):
        up = s.n[..., 1] * 0.75 + s.n[..., 2] * 0.25
        sky = smooth(-0.15, 0.75, up)
        horizon = np.exp(-((up - 0.02) / 0.16) ** 2)
        f = 0.74 + 0.42 * sky - 0.17 * horizon + 0.20 * (cloud(s.p, 14, seed) - 0.5)
        scratch = smooth(0.70, 0.8, noise(s.p, (260, 24, 260), seed + 1)) * 0.10
        c = s.base(color) * (f + scratch)[..., None] * (1 + (sky[..., None] - 0.4) * np.array([-0.05, 0.0, 0.07]))
        rim = smooth(edge, edge * 0.3, s.edge) * (0.45 + 0.6 * cloud(s.p, 40, seed + 2, 2))
        c = mix(c, np.clip(rgb(color) * 1.30 + 0.12, 0, 1), rim * 0.8)
        if rust:
            rusty = smooth(0.55, 0.8, cloud(s.p, 22, seed + 6)) * rust
            c = mix(c, rgb(0x6E4326), rusty)
        # Forged: shallow dents of the hammer, and scratches that catch the light.
        dents = cloud(s.p, dent, seed + 7, 2)
        s.feel(0.016 / dent * dents - 0.0003 * scratch / 0.10, 0.40 + 0.14 * dents - 0.08 * rim, METAL)
        if rust:
            s.turn(rusty, rough=0.9, metal=0.0)
            s.h = s.h + 0.0008 * rusty * noise(s.p, 180, seed + 8)
        return c
    return paint


def skin(color, seed=11, flush=0.22):
    def paint(s):
        c = shade(s.base(color), 1 + 0.10 * (cloud(s.p, 18, seed) - 0.5) + 0.06 * s.n[..., 1])
        s.feel(0.0, 0.88)
        return mix(c, rgb(0xB5563F), flush * 0.4 * cloud(s.p, 30, seed + 2, 2))
    return paint


def hair(color, seed=14, strands=120, along="v"):
    def paint(s):
        across, run = (s.u * s.width, s.y) if along == "v" else (s.y, s.x)
        q = np.stack([across + 0.004 * np.sin(run * 40), run * 0.06, np.zeros_like(run)], -1)
        t = cloud(q, strands, seed, 2)
        broad = cloud(s.p, 14, seed + 1, 2)
        f = 0.80 + 0.62 * (t - 0.3) * 0.9 + 0.25 * (broad - 0.5) + 0.14 * s.n[..., 1]
        s.feel(0.95 / strands * t, 0.92 - 0.08 * t)
        return shade(s.base(color), f)
    return paint


def wood(color, seed=21):
    def paint(s):
        q = np.stack([s.x, s.y * 0.05, np.zeros_like(s.x)], -1)
        grain = cloud(q, 180, seed, 2)
        s.feel(0.0014 * grain, 0.78 - 0.14 * grain)
        return shade(s.base(color), 0.85 + 0.35 * grain)
    return paint


# --- things painted on top: layer(material, f, g, ...) ------------------------------

def layers(material, *more):
    def paint(s):
        c = material(s)
        for m in more:
            c = m(s, c)
        return c
    return paint


def band(color, start, end, from_end=False, line=0.004, axis="y"):
    """A stripe across the part, in metres from its beginning (or end)."""
    def paint(s, c):
        t, size = (s.y, s.height) if axis == "y" else (s.x, s.width)
        t = size - t if from_end else t
        inside = smooth(start - 0.001, start + 0.001, t) * smooth(end + 0.001, end - 0.001, t)
        new = shade(s.base(color), 1 + 0.35 * (cloud(s.p, 24, 31, 2) - 0.5))
        dark = np.maximum(np.exp(-((t - start + line * 0.4) / line) ** 2) if start > 0 else 0,
                          np.exp(-((t - end - line * 0.4) / line) ** 2))
        c = shade(c, 1 - 0.42 * dark * (1 - inside))
        s.h = s.h - 0.0008 * dark * (1 - inside)
        ribbon(s, inside, t)
        return mix(c, new, inside)
    return paint


def ribbon(s, on, across):
    """Sewn on: it stands out a little and has ribs of its own. On metal it is
    a rim of metal."""
    rib = max(0.005, 3.2 * s.texel)
    s.h = s.h + on * (0.0012 + 0.00035 * np.cos(across * 2 * np.pi / rib) * (s.metal < 0.1))
    s.turn(on * (s.metal < 0.1), rough=0.80)


def border(color, width, line=0.004):
    """A hem along all edges of a sheet."""
    def paint(s, c):
        inside = smooth(width + 0.001, width - 0.001, s.edge)
        dark = np.exp(-((s.edge - width - line * 0.4) / line) ** 2)
        c = shade(c, 1 - 0.42 * dark * (1 - inside))
        s.h = s.h - 0.0008 * dark * (1 - inside)
        ribbon(s, inside, s.edge)
        return mix(c, shade(s.base(color), 1 + 0.35 * (cloud(s.p, 24, 31, 2) - 0.5)), inside)
    return paint


def stitches(at, color=0xD8C49A, from_end=False, axis="y", dash=0.011, width=0.0016, strength=0.75):
    def paint(s, c):
        t, run, size = (s.y, s.x, s.height) if axis == "y" else (s.x, s.y, s.width)
        t = size - t if from_end else t
        on = np.exp(-((t - at) / width) ** 2) * smooth(0.35, 0.5, abs((run / dash) % 1.0 - 0.5) * 2 * 0.75 + 0.1)
        s.h = s.h - 0.0009 * np.exp(-((t - at) / max(width * 2.4, 1.6 * s.texel)) ** 2) + 0.0013 * on
        s.turn(on, rough=0.85, metal=0.0)
        return mix(shade(c, 1 - 0.25 * np.exp(-((t - at) / (width * 2.4)) ** 2)), rgb(color), on * strength)
    return paint


def groove(at, axis="y", from_end=False, width=0.003, depth=0.45):
    def paint(s, c):
        t, size = (s.y, s.height) if axis == "y" else (s.x, s.width)
        t = size - t if from_end else t
        s.h = s.h - 0.0040 * depth * np.exp(-((t - at) / max(width, 1.3 * s.texel)) ** 2)
        c = shade(c, 1 - depth * np.exp(-((t - at) / width) ** 2))
        return shade(c, 1 + depth * 0.45 * np.exp(-((t - at - width * 2) / width) ** 2))
    return paint


def studs(at, spacing, color=0xC9A24A, radius=0.006, axis="y", from_end=False):
    def paint(s, c):
        t, run, size = (s.y, s.x, s.height) if axis == "y" else (s.x, s.y, s.width)
        t = size - t if from_end else t
        r = np.hypot(t - at, (run % spacing) - spacing / 2)
        c = shade(c, 1 - 0.4 * np.exp(-((r - radius) / 0.0022) ** 2))
        lit = 1 + 0.45 * np.clip(-((run % spacing) - spacing / 2 + (t - at)) / radius, -1, 1)
        on = smooth(radius + 0.001, radius - 0.001, r)
        s.h = s.h + 0.45 * np.sqrt(np.maximum(radius**2 - r**2, 0))
        s.turn(on, rough=0.42, metal=METAL)
        return mix(c, shade(s.base(color), lit), on)
    return paint


def sewn_on(s, d, size):
    """A pocket or a patch; d: 1 at its edge, `size` metres from the middle."""
    step = max(0.05, 1.5 * s.texel / size)
    s.h = s.h + 0.0016 * smooth(1.0 + step / 2, 1.0 - step / 2, d) - 0.0008 * np.exp(-((d - 0.90) / (step * 0.6)) ** 2)


def wet(s, c, rough=0.14):
    """Smooth and shiny as it is: water, ale, the skin of a fruit."""
    s.feel(0.0, rough)
    return c


def gradient(low, high, dark=0.75):
    """Darker towards height `low`, a painter's trick that grounds a figure."""
    def paint(s, c):
        return shade(c, dark + (1 - dark) * smooth(low, high, s.p[..., 1]))
    return paint


# --- pictures -----------------------------------------------------------------------

def dabs(image, radius=1):
    """Kuwahara filter: noise becomes dabs of colour, edges stay."""
    k = radius + 1
    h, w = image.shape[:2]

    def box(a):
        a = np.pad(a, [(k, k), (k, k)] + [(0, 0)] * (a.ndim - 2), "edge")
        t = np.pad(a.cumsum(0).cumsum(1), [(1, 0), (1, 0)] + [(0, 0)] * (a.ndim - 2))
        return (t[k:, k:] - t[:-k, k:] - t[k:, :-k] + t[:-k, :-k]) / (k * k)

    gray = image.mean(2)
    mean = box(image)
    spread = box(gray * gray) - box(gray) ** 2
    result, best = None, None
    for r in (1, k):
        for c in (1, k):
            m, v = mean[r : r + h, c : c + w], spread[r : r + h, c : c + w]
            if result is None:
                result, best = m.copy(), v.copy()
            else:
                closer = v < best
                result[closer], best[closer] = m[closer], v[closer]
    return result


def spread(image, known, steps=12):
    """Continues the colours of the parts into the gaps between them."""
    image, known = image.copy(), known.copy()
    for _ in range(steps):
        total, count = np.zeros_like(image), np.zeros(known.shape)
        for axis in (0, 1):
            for d in (1, -1):
                k = np.roll(known, d, axis)
                total += np.roll(image, d, axis) * k[..., None]
                count += k
        new = ~known & (count > 0)
        image[new] = total[new] / count[new][:, None]
        known |= new
    image[~known] = image[known].mean(0) if known.any() else 0.5
    return image


def save_png(path, image):
    data = (np.clip(image, 0, 1) * 255 + 0.5).astype(np.uint8)
    h, w, channels = data.shape
    rows = data.reshape(h, w * channels).astype(np.int16)
    up = np.pad(rows, ((1, 0), (0, 0)))[:h]
    left = np.pad(rows, ((0, 0), (channels, 0)))[:, : w * channels]
    corner = np.pad(left, ((1, 0), (0, 0)))[:h]
    guess = left + up - corner
    a, b, c = abs(guess - left), abs(guess - up), abs(guess - corner)
    paeth = np.where((a <= b) & (a <= c), left, np.where(b <= c, up, corner))
    body = b"".join(b"\x04" + r.tobytes() for r in ((rows - paeth) & 255).astype(np.uint8))

    def chunk(kind, content):
        return struct.pack(">I", len(content)) + kind + content + struct.pack(">I", zlib.crc32(kind + content))
    with open(path, "wb") as f:
        f.write(b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", struct.pack(">IIBBBBB", w, h, 8, {3: 2, 4: 6}[channels], 0, 0, 0))
                + chunk(b"sRGB", b"\0") + chunk(b"IDAT", zlib.compress(body, 9)) + chunk(b"IEND", b""))
