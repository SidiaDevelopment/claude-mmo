"""Paints an animal's texture. The colours are computed for the places on the
animal, not in the flat picture: brush strokes run across the seams of the
texture coordinates, so the seams cannot be seen."""

import struct
import zlib

import numpy as np

from form import unit


def rgb(value):
    return np.array([(value >> s & 255) / 255 for s in (16, 8, 0)])


def ramp(t, *colors):
    """t 0..1 -> colours spread evenly over it."""
    t = np.clip(np.asarray(t, float), 0, 1) * (len(colors) - 1)
    i = np.minimum(t.astype(int), len(colors) - 2)
    table = np.array([rgb(c) for c in colors])
    f = (t - i)[..., None]
    return table[i] * (1 - f) + table[i + 1] * f


def mix(a, b, t):
    t = np.asarray(t, float)[..., None]
    return a * (1 - t) + b * t


def smooth(low, high, x):
    t = np.clip((np.asarray(x, float) - low) / (high - low), 0, 1)
    return t * t * (3 - 2 * t)


def noise(p, size, seed=0):
    """Soft noise in space, about 0..1; `size`: metres per feature."""
    q = np.asarray(p, float) / size + 100.0
    i = np.floor(q).astype(np.int64)
    f = q - i
    f = f * f * (3 - 2 * f)
    out = 0.0
    for corner in np.ndindex(2, 2, 2):
        c = i + np.array(corner)
        h = (c[..., 0] * 73856093 ^ c[..., 1] * 19349663 ^ c[..., 2] * 83492791 ^ seed * 2654435) & 0x7FFFFFFF
        h = (h * 1103515245 + 12345) & 0x7FFFFFFF
        h = ((h ^ (h >> 13)) * 1274126177) & 0x7FFFFFFF
        weight = np.prod(np.where(np.array(corner) == 1, f, 1 - f), -1)
        out = out + weight * (h % 65536) / 65535
    return out


class Texels:
    """Where on the animal each pixel of the texture lies."""

    def __init__(self, size, p, n, tip, faces, kinds, uvs):
        self.size = size
        self.kind_names = sorted(set(kinds))
        rows, cols, pos, nor, tips, kind = [], [], [], [], [], []
        for f, k, uv in zip(faces, kinds, uvs):
            for a in range(1, len(f) - 1):
                i = [f[0], f[a], f[a + 1]]
                t = uv[[0, a, a + 1]] * size
                t[:, 1] = size - t[:, 1]  # Picture rows go down.
                lo = np.maximum(np.floor(t.min(0) - 1.5).astype(int), 0)
                hi = np.minimum(np.ceil(t.max(0) + 1.5).astype(int), size)
                x, y = np.meshgrid(np.arange(lo[0], hi[0]) + 0.5, np.arange(lo[1], hi[1]) + 0.5)
                e1, e2 = t[1] - t[0], t[2] - t[0]
                det = e1[0] * e2[1] - e1[1] * e2[0]
                if abs(det) < 1e-6 or x.size == 0:
                    continue
                dx, dy = x - t[0, 0], y - t[0, 1]
                b = (dx * e2[1] - dy * e2[0]) / det
                c = (dy * e1[0] - dx * e1[1]) / det
                w = np.stack([1 - b - c, b, c], -1)
                # A little over the edge, for filtering.
                height = abs(det) / np.array([np.linalg.norm(t[2] - t[1]), np.linalg.norm(e2), np.linalg.norm(e1)])
                inside = (w * height > -0.75).all(-1)
                w = w[inside]
                rows.append((y[inside] - 0.5).astype(int))
                cols.append((x[inside] - 0.5).astype(int))
                pos.append(w @ p[i])
                nor.append(w @ n[i])
                tips.append(w @ tip[i])
                kind.append(np.full(len(w), self.kind_names.index(k)))
        self.row, self.col = np.concatenate(rows), np.concatenate(cols)
        self.p, self.n = np.concatenate(pos), unit(np.concatenate(nor))
        self.tip, self.kind = np.concatenate(tips), np.concatenate(kind)
        self.color = np.full((len(self.p), 3), 0.5)

    def of(self, *names):
        known = [self.kind_names.index(n) for n in names if n in self.kind_names]
        return np.isin(self.kind, known)

    def strokes(self, where, starts, directions, normals, length, width, colors, rng, contrast=0.16, cell=0.02, depth=0.014,
                sharp=0.55):
        """Tapered brush strokes, painted in the given order. Every stroke is
        darker at its root and lighter at its end. length, width: per stroke."""
        where = np.nonzero(where)[0]
        p, n = self.p[where], self.n[where]
        keys = np.floor(p / cell).astype(np.int64) + 512
        code = keys[:, 0] << 20 | keys[:, 1] << 10 | keys[:, 2]
        order = np.argsort(code)
        code = code[order]
        first = {}
        starts_of = np.nonzero(np.r_[True, code[1:] != code[:-1]])[0]
        for a, b in zip(starts_of, np.r_[starts_of[1:], len(code)]):
            first[int(code[a])] = order[a:b]
        color = self.color[where]
        for s, d, m, l, w, c in zip(starts, directions, normals, length, width, colors):
            side = np.cross(m, d)
            samples = s + d * np.linspace(0, l, max(2, int(l / cell * 1.5) + 1))[:, None]
            boxes = set()
            for off in (-w, 0, w):
                for q in np.floor((samples + side * off) / cell).astype(np.int64) + 512:
                    boxes.add(int(q[0] << 20 | q[1] << 10 | q[2]))
            hits = [first[b] for b in boxes if b in first]
            if not hits:
                continue
            i = np.concatenate(hits)
            q = p[i] - s
            u, v = q @ d / l, q @ side
            shape = w * 0.5 * np.clip(np.minimum(u * 5 + 0.35, 1), 0, 1) * np.clip((1 - u) * 1.7, 0, 1)
            ok = (u > 0) & (u < 1) & (np.abs(v) < shape) & (np.abs(q @ m) < depth) & (n[i] @ m > 0.1)
            if not ok.any():
                continue
            i, u, v, shape = i[ok], u[ok], v[ok], shape[ok]
            edge = np.clip((1 - np.abs(v) / shape) / sharp, 0, 1)
            light = 1 - contrast + 2 * contrast * u + 0.10 * (v / shape)
            cover = (edge * np.clip(u * 6, 0, 1) * 0.92)[:, None]
            color[i] = color[i] * (1 - cover) + np.clip(c * light[:, None], 0, 1) * cover
        self.color[where] = color

    def picture(self, path):
        """Writes the PNG; the gaps between the pieces take on the colour of
        their surroundings."""
        n = self.size
        image, have = np.zeros((n, n, 3)), np.zeros((n, n))
        np.add.at(image, (self.row, self.col), self.color)
        np.add.at(have, (self.row, self.col), 1)
        image /= np.maximum(have, 1)[..., None]
        have = (have > 0).astype(float)
        mean = self.color.mean(0)
        for _ in range(24):
            total, count = np.zeros_like(image), np.zeros_like(have)
            for dy, dx in ((0, 1), (0, -1), (1, 0), (-1, 0), (1, 1), (1, -1), (-1, 1), (-1, -1)):
                h = np.roll(have, (dy, dx), (0, 1))
                total += np.roll(image, (dy, dx), (0, 1)) * h[..., None]
                count += h
            new = (have == 0) & (count > 0)
            image[new] = total[new] / count[new][:, None]
            have[new] = 1
        image[have == 0] = mean
        data = (np.clip(image, 0, 1) * 255 + 0.5).astype(np.uint8)
        raw = b"".join(b"\0" + row.tobytes() for row in data)

        def chunk(name, body):
            return struct.pack(">I", len(body)) + name + body + struct.pack(">I", zlib.crc32(name + body))

        with open(path, "wb") as f:
            f.write(b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", struct.pack(">IIBBBBB", n, n, 8, 2, 0, 0, 0))
                    + chunk(b"sRGB", b"\0") + chunk(b"IDAT", zlib.compress(raw, 9)) + chunk(b"IEND", b""))


def scatter(rng, p, normals, faces, count, density=lambda c: np.ones(len(c))):
    """Random places on the triangles: points and normals."""
    tri = np.array([[f[0], f[k], f[k + 1]] for f in faces for k in range(1, len(f) - 1)])
    a, b, c = p[tri[:, 0]], p[tri[:, 1]], p[tri[:, 2]]
    area = np.linalg.norm(np.cross(b - a, c - a), axis=1) * density((a + b + c) / 3)
    pick = rng.choice(len(tri), count, p=area / area.sum())
    u, v = rng.random(count), rng.random(count)
    over = u + v > 1
    u[over], v[over] = 1 - u[over], 1 - v[over]
    share = np.stack([1 - u - v, u, v], -1)[..., None]
    return (p[tri[pick]] * share).sum(1), unit((normals[tri[pick]] * share).sum(1))


def coat(texels, p, normals, faces, color, flow, long, count, rng, dense=None, jitter=0.10):
    """The fur: thousands of strokes that lie over each other like shingles,
    from the tail forwards. color(p, n), flow(p) and long(p) (metres) describe
    the animal."""
    at, n = scatter(rng, p, normals, faces, count, dense or (lambda c: 1.0 / long(c) ** 1.2))
    d = flow(at) + rng.normal(0, 0.16, at.shape)
    d = unit(d - n * (d * n).sum(1, keepdims=True))
    l = long(at) * rng.uniform(0.7, 1.35, count)
    c = color(at, n) * (1 + rng.normal(0, jitter, count)[:, None])
    # Those further along the fur are covered by those before them.
    order = np.argsort(-along(at, flow) + rng.normal(0, 0.05, count))
    at = at - d * l[:, None] * 0.3
    where = texels.of("fur", "tuft", "jaw")
    texels.strokes(where, at[order], d[order], n[order], l[order], l[order] * rng.uniform(0.16, 0.30, count), c[order], rng)


def hair(texels, locks, color, body, rng, each=11):
    """Strokes on the tufts, from their roots to their ends."""
    s, d, n, l, w = [], [], [], [], []
    for root, way, up, length, width in locks:
        side = np.cross(up, way)
        for k in range(each):
            x = rng.uniform(-0.5, 0.5)
            start = rng.uniform(-0.05, 0.5)
            s.append(root + side * width * x * (1 - 0.5 * start) + way * length * start)
            d.append(unit(way - side * x * 0.30 * width / length + rng.normal(0, 0.05, 3)))
            n.append(up)
            l.append(length * rng.uniform(0.4, 0.65))
            w.append(width * rng.uniform(0.20, 0.34))
    s, d, n, l, w = (np.array(v) for v in (s, d, n, l, w))
    c = color(s, body.normal(s)) * (1 + rng.normal(0, 0.10, len(s))[:, None])
    texels.strokes(texels.of("tuft"), s, d, n, l, w, c, rng, contrast=0.13, depth=0.03)


def along(p, flow):
    """How far back on the animal a place is."""
    return -p[:, 2] - 0.6 * p[:, 1]
