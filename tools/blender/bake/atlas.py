"""Places rectangles in the light map, fills gaps, reads and checks .hdr."""

import numpy as np

PADDING = 3  # Free texels on every side of a rectangle.


def pack(sizes, width):
    """Skyline packing of squares. sizes: {id: texels}. Returns {id: (x, y)}
    from the top left, without padding, and the height."""
    skyline = np.zeros(width, int)
    places = {}
    for name in sorted(sizes, key=lambda n: (-sizes[n], n)):
        full = sizes[name] + 2 * PADDING
        assert full <= width, name
        windows = np.lib.stride_tricks.sliding_window_view(skyline, full).max(1)
        x = int(windows.argmin())
        y = int(windows[x])
        skyline[x : x + full] = y + full
        places[name] = (x + PADDING, y + PADDING)
    return places, int(skyline.max())


def fit(sizes, step=128, largest=4096):
    """The smallest nearly square atlas."""
    best = None
    low = max(sizes.values()) + 2 * PADDING
    for width in range(-(-low // step) * step, largest + 1, step):
        places, height = pack(sizes, width)
        height = -(-height // step) * step
        if height <= largest and (best is None or width * height < best[0]):
            best = (width * height, width, height, places)
    assert best, "the light map is too full: lower the densities"
    return best[1:]


def fill(image, good, places, sizes):
    """Continues the good texels into all others, inside each rectangle and
    its padding, never from one object into another."""
    for name, (x, y) in places.items():
        area = (slice(y - PADDING, y + sizes[name] + PADDING), slice(x - PADDING, x + sizes[name] + PADDING))
        color, have = image[area].copy(), good[area].copy()
        if not have.any():
            print(f"BAKE nothing visible of {name}", flush=True)
            color[:] = 0.0
            image[area] = color
            continue
        while not have.all():
            total = np.zeros_like(color)
            weight = np.zeros(have.shape)
            padded = np.pad(np.where(have[..., None], color, 0), ((1, 1), (1, 1), (0, 0)))
            count = np.pad(have.astype(float), 1)
            h, w = have.shape
            for dy in (0, 1, 2):
                for dx in (0, 1, 2):
                    f = 1.0 if 1 in (dy, dx) else 0.7
                    total += padded[dy : dy + h, dx : dx + w] * f
                    weight += count[dy : dy + h, dx : dx + w] * f
            new = ~have & (weight > 0)
            color[new] = total[new] / weight[new][:, None]
            have |= new
        image[area] = color


def sample(image, u, v):
    """Bilinear, like the engine: (0, 0) is the top left corner."""
    h, w = image.shape[:2]
    x, y = np.asarray(u) * w - 0.5, np.asarray(v) * h - 0.5
    x0, y0 = np.floor(x).astype(int), np.floor(y).astype(int)
    fx, fy = (x - x0)[..., None], (y - y0)[..., None]
    at = lambda yy, xx: image[yy.clip(0, h - 1), xx.clip(0, w - 1)]
    return ((at(y0, x0) * (1 - fx) + at(y0, x0 + 1) * fx) * (1 - fy)
            + (at(y0 + 1, x0) * (1 - fx) + at(y0 + 1, x0 + 1) * fx) * fy)


def read_hdr(path):
    """A Radiance file as [row from the top, column, rgb]; independent of
    Blender, to check what Blender wrote."""
    with open(path, "rb") as f:
        data = f.read()
    end = data.index(b"\n\n") + 2
    line_end = data.index(b"\n", end)
    order = data[end:line_end].split()
    assert order[0] == b"-Y" and order[2] == b"+X", order
    h, w = int(order[1]), int(order[3])
    at = line_end + 1
    raw = np.frombuffer(data, np.uint8)
    out = np.zeros((h, w, 4), np.uint8)
    for y in range(h):
        if not (raw[at] == 2 and raw[at + 1] == 2 and raw[at + 2] < 128):
            out[y] = raw[at : at + 4 * w].reshape(w, 4)
            at += 4 * w
            continue
        at += 4
        for c in range(4):
            x = 0
            while x < w:
                n = int(raw[at])
                if n > 128:
                    out[y, x : x + n - 128, c] = raw[at + 1]
                    x, at = x + n - 128, at + 2
                else:
                    out[y, x : x + n, c] = raw[at + 1 : at + 1 + n]
                    x, at = x + n, at + 1 + n
    scale = np.where(out[..., 3] > 0, np.ldexp(1.0, out[..., 3].astype(int) - 136), 0.0)
    return (out[..., :3] * scale[..., None]).astype(np.float32)
