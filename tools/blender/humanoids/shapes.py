"""Builds a model from curved grids: tubes (limbs, clothes, boots, straps) and
sheets (capes, hoods, aprons, plates).

Axes as in the game (Y up, front +Z, left +X). Every part is one rectangle of
the texture, so its paint knows for each texel where on the body it is. The
right-hand copy of a part and the back of a sheet use the same rectangle:
their texture coordinates are 10 higher here and one picture further to the
right in the file (it repeats), so that baking does not touch them.
"""

import math

import numpy as np

from rig import other, rot, unit


def spline(values, sub):
    """Rows through all given rows, `sub` steps between two of them."""
    values = np.asarray(values, float)
    if sub <= 1 or len(values) < 3:
        return values
    padded = np.vstack([2 * values[0] - values[1], values, 2 * values[-1] - values[-2]])
    out = []
    for i in range(1, len(padded) - 2):
        a, b, c, d = padded[i - 1 : i + 3]
        # Centripetal enough: slopes limited to the neighbouring differences.
        m1, m2 = (c - a) / 2, (d - b) / 2
        limit = 1.5 * abs(c - b)
        m1, m2 = np.clip(m1, -limit, limit), np.clip(m2, -limit, limit)
        for s in range(sub):
            t = s / sub
            out.append((2 * t**3 - 3 * t**2 + 1) * b + (t**3 - 2 * t**2 + t) * m1
                       + (3 * t**2 - 2 * t**3) * c + (t**3 - t**2) * m2)
    out.append(values[-1])
    return np.array(out)


class Part:
    def __init__(self, name, grid, faces, corners, paint, weight, detail, wrap, points=None, mirrored=False):
        self.name = name
        self.grid = grid          # [row, column, xyz]: what the paint sees.
        self.points = points      # Vertices (deduplicated).
        self.faces = faces        # Index tuples, counter-clockwise from outside.
        self.corners = corners    # One (u, v) per face corner, 0..1 in the part.
        self.paint, self.weight, self.detail = paint, weight, detail
        self.wrap = wrap
        self.mirrored = mirrored
        self.lightest = 0.0       # Baked shade never gets darker than this (0..1).
        self.source = self        # Whose rectangle it uses.
        across = np.linalg.norm(np.diff(grid, axis=1), axis=2).sum(1)
        along = np.linalg.norm(np.diff(grid, axis=0), axis=2).sum(0)
        self.width = max(np.percentile(across, 80), 0.012)
        self.height = max(along.mean(), 0.012)

    def triangles(self):
        return sum(len(f) - 2 for f in self.faces)


class Model:
    def __init__(self, name):
        self.name = name
        self.parts = []

    # --- adding ---

    def _add(self, name, grid, paint, weight, detail, wrap, mirror, thickness=None, back_too=True):
        if mirror == "only":  # Just the right-hand one, with its own rectangle.
            grid, mirror = grid * np.array([-1.0, 1.0, 1.0]), False
        rows, columns = grid.shape[:2]
        points, index = [], {}

        def vertex(p):
            key = tuple(np.round(p, 5))
            if key not in index:
                index[key] = len(points)
                points.append(np.array(p, float))
            return index[key]

        faces, corners = [], []

        def quad(ids, uvs):
            seen, face, uv = set(), [], []
            for i, c in zip(ids, uvs):
                if i not in seen:
                    seen.add(i)
                    face.append(i)
                    uv.append(c)
            if len(face) >= 3:
                faces.append(tuple(face))
                corners.append(uv)

        lengths = np.linalg.norm(np.diff(grid, axis=0), axis=2).mean(1)
        v = np.concatenate([[0], np.cumsum(lengths)])
        v = v / max(v[-1], 1e-9)
        widths = np.linalg.norm(np.diff(grid, axis=1), axis=2)
        widths = widths[np.argmax(widths.sum(1))]
        u = np.concatenate([[0], np.cumsum(widths)])
        u = u / max(u[-1], 1e-9)
        self._u, self._v = u, v
        ids = [[vertex(grid[r, c]) for c in range(columns)] for r in range(rows)]
        for r in range(rows - 1):
            for c in range(columns - 1):
                quad([ids[r][c], ids[r + 1][c], ids[r + 1][c + 1], ids[r][c + 1]],
                     [(u[c], v[r]), (u[c], v[r + 1]), (u[c + 1], v[r + 1]), (u[c + 1], v[r])])
        if thickness is None:
            # A closed tube: outside is where its volume says.
            volume = 0.0
            middle = grid.reshape(-1, 3).mean(0)
            for f in faces:
                for k in range(1, len(f) - 1):
                    volume += np.dot(points[f[0]] - middle, np.cross(points[f[k]] - middle, points[f[k + 1]] - middle))
            if volume < 0:
                faces = [f[::-1] for f in faces]
                corners = [c[::-1] for c in corners]
        else:
            normal = grid_normals(grid)
            back = grid - normal * thickness
            under = [[vertex(back[r, c]) for c in range(columns)] for r in range(rows)]
            for r in range(rows - 1 if back_too else 0):
                for c in range(columns - 1):
                    quad([under[r][c], under[r][c + 1], under[r + 1][c + 1], under[r + 1][c]],
                         [(u[c] + 10, v[r]), (u[c + 1] + 10, v[r]), (u[c + 1] + 10, v[r + 1]), (u[c] + 10, v[r + 1])])
            edge = ([(0, c) for c in range(columns)] + [(r, columns - 1) for r in range(1, rows)]
                    + [(rows - 1, c) for c in range(columns - 2, -1, -1)] + [(r, 0) for r in range(rows - 2, 0, -1)])
            for (r0, c0), (r1, c1) in zip(edge, edge[1:] + edge[:1]):
                uv0, uv1 = (u[c0] + 10, v[r0]), (u[c1] + 10, v[r1])
                quad([ids[r0][c0], ids[r1][c1], under[r1][c1], under[r0][c0]], [uv0, uv1, uv1, uv0])
        part = Part(name, grid, faces, corners, paint, weight, detail, wrap, np.array(points))
        part.u, part.v = u, v
        self.parts.append(part)
        if mirror:
            flip = np.array([-1.0, 1.0, 1.0])
            copy = Part(name + "'", grid, [f[::-1] for f in faces],
                        [[(a + 10, b) for a, b in c[::-1]] for c in corners], paint, weight, detail, wrap,
                        part.points * flip, True)
            copy.source = part
            self.parts.append(copy)
        return part

    def tube(self, name, rings, paint, weight, n=16, sub=1, detail=1.0, mirror=False, front=(0, 0, 1),
             level=False, shape=None, start=0.5, caps=(True, True)):
        """rings: (x, y, z, half width, half depth[, back depth[, squareness]]).
        `level` rings are horizontal, others square to their path; `front` is
        the side where depth counts (or function(center) -> side); the seam is
        opposite of it. shape:
        function(point, angle, share of length) -> point."""
        rows = []
        for ring in rings:
            ring = list(ring)
            if len(ring) == 5:
                ring.append(ring[4])
            if len(ring) == 6:
                ring.append(2.0)
            rows.append(ring)
        rows = spline(rows, sub)
        centers = rows[:, :3]
        tangents = np.gradient(centers, axis=0) if not level else np.tile([0, 1.0, 0], (len(rows), 1))
        if not level:
            # Repeated centres (caps, hems) keep the direction of the path.
            good = np.linalg.norm(tangents, axis=1) > 1e-6
            whole = centers[-1] - centers[0]
            for i in range(len(rows)):
                if not good[i]:
                    near = [j for j in range(len(rows)) if good[j]]
                    tangents[i] = tangents[min(near, key=lambda j: abs(i - j))] if near else whole
        grid = np.zeros((len(rows), n + 1, 3))
        for i, (row, tangent) in enumerate(zip(rows, tangents)):
            t = unit(tangent)
            f = np.asarray(front(centers[i]) if callable(front) else front, float)
            f = unit(f - t * np.dot(f, t))
            x = np.cross(f, t) if not level else np.array([1.0, 0, 0])
            if i == 0:
                sign = -1.0 if x[0] < 0 else 1.0
            x = x * sign
            _, _, _, rx, rf, rb, p = row
            for c in range(n + 1):
                a = 2 * math.pi * ((c % n) / n - start)
                s, k = math.sin(a), math.cos(a)
                depth = rf if k > 0 else rb
                grid[i, c] = (centers[i] + x * rx * math.copysign(abs(s) ** (2 / p), s)
                              + f * depth * math.copysign(abs(k) ** (2 / p), k))
        if shape:
            for i in range(len(rows)):
                for c in range(n + 1):
                    a = 2 * math.pi * ((c % n) / n - start)
                    grid[i, c] = shape(grid[i, c], a, i / (len(rows) - 1))
        if caps[0] or caps[1]:
            ends = []
            if caps[0]:
                ends.append(np.repeat(grid[:1, :-1].mean(1, keepdims=True), n + 1, 1))
            ends.append(grid)
            if caps[1]:
                ends.append(np.repeat(grid[-1:, :-1].mean(1, keepdims=True), n + 1, 1))
            grid = np.concatenate(ends)
        return self._add(name, grid, paint, weight, detail, True, mirror)

    def sheet(self, name, function, nu, nv, thickness, paint, weight, detail=1.0, mirror=False, around=None, back_too=True):
        """function(u, v) -> point, u and v from 0 to 1. The outside is the
        side away from `around` (the middle of the body at that height).
        `back_too`: whether its inside can be seen."""
        grid = np.array([[function(c / nu, r / nv) for c in range(nu + 1)] for r in range(nv + 1)], float)
        middle = np.array(around if around is not None else (0, grid[..., 1].mean(), 0), float)
        if (grid_normals(grid) * (grid - middle)).sum() < 0:
            grid = grid[:, ::-1]
        return self._add(name, grid, paint, weight, detail, False, mirror, thickness, back_too)

    def block(self, name, center, size, paint, weight, turned=(0, 0, 0), bevel=0.25, detail=1.0, mirror=False, n=8):
        """A box with rounded edges, `size` in x, y, z."""
        x, y, z = (s / 2 for s in size)
        b = min(x, y, z) * bevel
        m = rot(*turned)
        middle = np.array(center, float)
        rows = [(-y, x - b, z - b), (-y + b, x, z), (y - b, x, z), (y, x - b, z - b)]
        # Corners of a rounded rectangle.
        def outline(hx, hz):
            c = b * 0.9
            return [(hx - c, -hz), (hx, -hz + c), (hx, hz - c), (hx - c, hz),
                    (-hx + c, hz), (-hx, hz - c), (-hx, -hz + c), (-hx + c, -hz), (hx - c, -hz)]
        if n < 8:
            outline_ = lambda hx, hz: [(hx, -hz), (hx, hz), (-hx, hz), (-hx, -hz), (hx, -hz)]
        else:
            outline_ = outline
        grid = [[middle + m @ np.array([0, -y, 0])] * len(outline_(1, 1))]
        for h, hx, hz in rows:
            grid.append([middle + m @ np.array([a, h, c]) for a, c in outline_(hx, hz)])
        grid.append([middle + m @ np.array([0, y, 0])] * len(grid[0]))
        return self._add(name, np.array(grid), paint, weight, detail, True, mirror)

    def ball(self, name, center, radii, paint, weight, n=12, rows=7, turned=(0, 0, 0), detail=1.0, mirror=False, shape=None):
        m = rot(*turned)
        grid = np.zeros((rows + 1, n + 1, 3))
        for r in range(rows + 1):
            b = math.pi * r / rows
            for c in range(n + 1):
                a = 2 * math.pi * ((c % n) / n - 0.5)
                p = np.array([math.sin(b) * math.sin(a), -math.cos(b), math.sin(b) * math.cos(a)]) * radii
                if shape:
                    p = shape(p)
                grid[r, c] = np.asarray(center) + m @ p
        grid[0], grid[-1] = grid[0, 0], grid[-1, 0]
        return self._add(name, grid, paint, weight, detail, True, mirror)

    # --- the texture's layout ---

    def pack(self, size=1024, gap=3):
        """Gives every part's rectangle its place, as large as fits."""
        own = [p for p in self.parts if p.source is p]

        def attempt(density):
            boxes = []
            for p in own:
                w = max(8, round(p.width * density * p.detail))
                h = max(8, round(p.height * density * p.detail))
                turned = h > w * 1.6 and h > size * 0.35
                boxes.append([p, h, w, True] if turned else [p, w, h, False])
            boxes.sort(key=lambda b: (-b[2], -b[1]))
            # Skyline: the lowest place where it fits.
            sky = [(0, 0, size)]
            for box in boxes:
                w, h = box[1] + 2 * gap, box[2] + 2 * gap
                best = None
                for i, (x, _, _) in enumerate(sky):
                    if x + w > size:
                        break
                    y, reach = 0, x
                    for sx, sy, sw in sky[i:]:
                        if reach >= x + w:
                            break
                        y = max(y, sy)
                        reach = sx + sw
                    if y + h <= size and (best is None or y < best[1]):
                        best = (x, y)
                if best is None:
                    return None
                x, y = best
                box += [x + gap, y + gap]
                new = []
                for sx, sy, sw in sky:
                    if sx < x:
                        new.append((sx, sy, min(sw, x - sx)))
                    if sx + sw > x + w:
                        cut = max(sx, x + w)
                        new.append((cut, sy, sx + sw - cut))
                new.append((x, y + h, w))
                sky = sorted(new)
            return boxes

        low, high = 50.0, 4000.0
        for _ in range(24):
            middle = (low + high) / 2
            if attempt(middle):
                low = middle
            else:
                high = middle
        for p, w, h, turned, x, y in attempt(low):
            p.box = (x, y, w, h, turned)
        self.density, self.size = low, size

    def texture_uv(self, part, u, v):
        """The place in the picture (0..1, from the top left as in glTF)."""
        shift = 0
        while u > 5:
            u, shift = u - 10, shift + 1
        x, y, w, h, turned = part.source.box
        if turned:
            u, v = v, u
        return ((x + 0.5 + u * (w - 1)) / self.size + shift, (y + 0.5 + v * (h - 1)) / self.size)

    def triangles(self):
        return sum(p.triangles() for p in self.parts)


def grid_normals(grid):
    across = np.gradient(grid, axis=1)
    along = np.gradient(grid, axis=0)
    n = np.cross(along, across)
    length = np.linalg.norm(n, axis=2, keepdims=True)
    return n / np.maximum(length, 1e-9)


def resample(part, width, height):
    """The part's surface at every texel: positions and normals, [row, column]."""
    grid = part.grid
    normal = grid_normals(grid)
    if part.wrap:
        # np.gradient knows nothing of the seam.
        ring = np.concatenate([grid[:, -2:-1], grid, grid[:, 1:2]], 1)
        normal = grid_normals(ring)[:, 1:-1]
        axis = grid.mean(1, keepdims=True)
        if ((grid - axis) * normal).sum() < 0:
            normal = -normal
    s = np.linspace(0, 1, width)
    t = np.linspace(0, 1, height)
    ci = np.clip(np.searchsorted(part.u, s, "right") - 1, 0, len(part.u) - 2)
    ri = np.clip(np.searchsorted(part.v, t, "right") - 1, 0, len(part.v) - 2)
    fc = (s - part.u[ci]) / np.maximum(part.u[ci + 1] - part.u[ci], 1e-9)
    fr = (t - part.v[ri]) / np.maximum(part.v[ri + 1] - part.v[ri], 1e-9)
    fc, fr = np.clip(fc, 0, 1)[None, :, None], np.clip(fr, 0, 1)[:, None, None]

    def at(a):
        return ((a[ri][:, ci] * (1 - fc) + a[ri][:, ci + 1] * fc) * (1 - fr)
                + (a[ri + 1][:, ci] * (1 - fc) + a[ri + 1][:, ci + 1] * fc) * fr)

    n = at(normal)
    n /= np.maximum(np.linalg.norm(n, axis=2, keepdims=True), 1e-9)
    return at(grid), n, s, t


__all__ = ["Model", "Part", "spline", "resample", "grid_normals", "other"]
