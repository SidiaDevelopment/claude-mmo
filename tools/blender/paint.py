"""Small image toolbox for the textures: periodic noise, cells, strokes and a
painterly filter, on numpy arrays (numpy comes with Blender).

Everything wraps around at the borders, so every result tiles. Images are
float arrays [row, column] or [row, column, rgb] in display (sRGB) values
0..1; row 0 is the TOP of the picture, as in the PNG file and in glTF's UVs.
"""

import struct
import zlib

import numpy as np


# --- noise -------------------------------------------------------------------

def _frequencies(n):
    f = np.fft.fftfreq(n) * n
    return np.meshgrid(f, f)  # fx (columns), fy (rows)


def noise(n, seed, frequency, falloff=1.6, stretch=(1.0, 1.0)):
    """Periodic noise, 0..1, mean 0.5. `frequency` is the size of the largest
    features in repeats per picture; `stretch` > 1 makes them longer in x, y."""
    rng = np.random.default_rng(seed)
    fx, fy = _frequencies(n)
    f = np.hypot(fx * stretch[0], fy * stretch[1])
    amplitude = np.where(f > 0, np.maximum(f, 1e-6) / frequency, 1.0) ** -falloff
    amplitude *= 1.0 - np.exp(-(f / frequency) ** 4)
    amplitude[0, 0] = 0.0
    spectrum = np.fft.fft2(rng.standard_normal((n, n))) * amplitude
    out = np.fft.ifft2(spectrum).real
    return np.clip(0.5 + out / (out.std() * 5.0), 0.0, 1.0)


def blur(image, sigma):
    if image.ndim == 3:
        return np.stack([blur(image[..., c], sigma) for c in range(image.shape[2])], -1)
    fx, fy = _frequencies(image.shape[0])
    kernel = np.exp(-2.0 * (np.pi * sigma / image.shape[0]) ** 2 * (fx**2 + fy**2))
    return np.fft.ifft2(np.fft.fft2(image) * kernel).real


def warp(image, dx, dy):
    """Samples `image` at positions moved by dx, dy pixels."""
    n = image.shape[0]
    y, x = np.mgrid[0:n, 0:n]
    x, y = x + dx, y + dy
    x0, y0 = np.floor(x).astype(int), np.floor(y).astype(int)
    fx, fy = x - x0, y - y0
    if image.ndim == 3:
        fx, fy = fx[..., None], fy[..., None]
    at = lambda yy, xx: image[yy % n, xx % n]
    top = at(y0, x0) * (1 - fx) + at(y0, x0 + 1) * fx
    low = at(y0 + 1, x0) * (1 - fx) + at(y0 + 1, x0 + 1) * fx
    return top * (1 - fy) + low * fy


def smooth(low, high, x):
    t = np.clip((x - low) / (high - low), 0.0, 1.0)
    return t * t * (3.0 - 2.0 * t)


# --- cells -------------------------------------------------------------------

def scattered(columns, rows, seed, jitter, stagger=0.5):
    """Points of a jittered grid, in 0..1; odd rows are shifted."""
    rng = np.random.default_rng(seed)
    points = []
    for r in range(rows):
        for c in range(columns):
            x = c + 0.5 + stagger * (r % 2) + rng.uniform(-jitter, jitter)
            y = r + 0.5 + rng.uniform(-jitter, jitter)
            points.append((x / columns % 1.0, y / rows % 1.0))
    return np.array(points)


def cells(n, points, dx=0.0, dy=0.0):
    """Nearest point per pixel and the distance (in picture widths) to the
    border of its cell. dx, dy move the sampling, for uneven borders."""
    y, x = np.mgrid[0:n, 0:n] / n
    x, y = x + dx / n, y + dy / n
    best = np.full((n, n), 9.0)
    owner = np.zeros((n, n), int)
    for i, (px, py) in enumerate(points):
        ax, ay = x - px, y - py
        ax -= np.round(ax)
        ay -= np.round(ay)
        d = ax * ax + ay * ay
        closer = d < best
        best[closer] = d[closer]
        owner[closer] = i
    ox, oy = points[owner, 0], points[owner, 1]
    rx, ry = x - ox, y - oy
    rx -= np.round(rx)
    ry -= np.round(ry)
    border = np.full((n, n), 9.0)
    for i, (px, py) in enumerate(points):
        bx, by = px - ox, py - oy
        bx -= np.round(bx)
        by -= np.round(by)
        length = np.hypot(bx, by)
        other = (owner != i) & (length < 0.6)
        safe = np.where(length > 0, length, 1.0)
        d = length * 0.5 - (rx * bx + ry * by) / safe
        closer = other & (d < border)
        border[closer] = d[closer]
    return owner, np.maximum(border, 0.0)


# --- colour ------------------------------------------------------------------

def rgb(value):
    return np.array([(value >> 16 & 255) / 255, (value >> 8 & 255) / 255, (value & 255) / 255])


def ramp(t, *colors):
    """Colours evenly spread over t = 0..1."""
    colors = np.array([rgb(c) for c in colors])
    t = np.clip(t, 0.0, 1.0) * (len(colors) - 1)
    i = np.minimum(t.astype(int), len(colors) - 2)
    f = (t - i)[..., None]
    f = f * f * (3 - 2 * f)
    return colors[i] * (1 - f) + colors[i + 1] * f


def mix(a, b, t):
    if np.ndim(t) == 2 and not {np.ndim(a), np.ndim(b)} <= {0, 2}:
        t = t[..., None]  # Colours, not single numbers.
    return a * (1 - t) + b * t


def times(image, factor):
    return image * (factor[..., None] if np.ndim(factor) == 2 else factor)


def relief(height, strength, cavity=1.0, size=12.0):
    """A brightness factor as if painted from a height map: light from the
    upper left, hollows darker, raised edges lighter."""
    gx = (np.roll(height, -1, 1) - np.roll(height, 1, 1)) * 0.5
    gy = (np.roll(height, -1, 0) - np.roll(height, 1, 0)) * 0.5
    light = np.clip(-(gx * 0.6 + gy) * strength * 40.0, -1.0, 1.0) * 0.16
    hollow = np.clip((height - blur(height, size)) * cavity, -0.5, 0.3)
    return 1.0 + light + hollow


def painterly(image, radius):
    """Kuwahara filter: flattens noise into dabs of colour, keeps edges."""
    k = radius + 1
    n = image.shape[0]

    def box(values):
        padded = np.pad(values, [(k, k), (k, k)] + [(0, 0)] * (values.ndim - 2), "wrap")
        total = padded.cumsum(0).cumsum(1)
        total = np.pad(total, [(1, 0), (1, 0)] + [(0, 0)] * (values.ndim - 2))
        size = n + 2 * k - k + 1
        return (total[k:, k:] - total[:-k, k:] - total[k:, :-k] + total[:-k, :-k])[:size, :size] / (k * k)

    gray = image.mean(2)
    mean = box(image)
    spread = box(gray * gray) - box(gray) ** 2
    result, best = None, None
    # Window (r, c) covers padded rows r..r+k-1; the pixel is at row i + k.
    for r in (1, k):
        for c in (1, k):
            m, s = mean[r : r + n, c : c + n], spread[r : r + n, c : c + n]
            if result is None:
                result, best = m.copy(), s.copy()
            else:
                closer = s < best
                result[closer], best[closer] = m[closer], s[closer]
    return result


def neutral(image, target):
    """Scales so that the mean of the linear values is `target`: such textures
    are tinted by vertex colours, which divide by the same number."""
    linear = to_linear(np.clip(image, 0, 1))
    for _ in range(6):
        linear = np.clip(linear * target / linear.mean(), 0, 1)
    return to_srgb(linear)


def to_linear(c):
    return np.where(c <= 0.04045, c / 12.92, ((c + 0.055) / 1.055) ** 2.4)


def to_srgb(c):
    return np.where(c <= 0.0031308, c * 12.92, 1.055 * np.maximum(c, 1e-9) ** (1 / 2.4) - 0.055)


# --- strokes -----------------------------------------------------------------

class Canvas:
    """A picture to paint strokes on; later strokes cover earlier ones. They
    continue at the opposite border: with `wrap` "x" only sideways, with
    False not at all."""

    def __init__(self, n, color=None, wrap=True):
        self.n, self.wrap = n, wrap
        self.color = np.zeros((n, n, 3)) if color is None else np.array(color, float)
        self.alpha = np.zeros((n, n))
        self.height = np.zeros((n, n))

    def stroke(self, x, y, angle, length, width, color, tip=None, shape="blade", bend=0.0,
               rib=0.0, height=1.0, dome=0.0, dark_base=0.0, opacity=1.0):
        """From (x, y) in pixels towards `angle` (0 = right, 90 degrees = up).

        shape: "blade" tapers to the end, "leaf" is widest before the middle,
        "dab" is an ellipse, "line" keeps its width. `height` is how high the
        stroke lies, `dome` how much its middle stands out."""
        n = self.n
        reach = length + width + abs(bend) * length + 2
        c, s = np.cos(angle), -np.sin(angle)
        x_low, x_high = int(x + min(0, c * length) - reach * 0.6), int(x + max(0, c * length) + reach * 0.6) + 1
        y_low, y_high = int(y + min(0, s * length) - reach * 0.6), int(y + max(0, s * length) + reach * 0.6) + 1
        if self.wrap is not True:
            y_low, y_high = max(y_low, 0), min(y_high, n)
        if not self.wrap:
            x_low, x_high = max(x_low, 0), min(x_high, n)
        if x_low >= x_high or y_low >= y_high:
            return
        rows, cols = np.arange(y_low, y_high), np.arange(x_low, x_high)
        gx, gy = np.meshgrid(cols + 0.5 - x, rows + 0.5 - y)
        along = (gx * c + gy * s) / length
        across = gx * -s + gy * c - bend * length * along * along
        a = np.clip(along, 0, 1)
        if shape == "blade":
            half = width * 0.5 * np.minimum(1.0, (1 - a) * 1.6) * np.minimum(1.0, 0.6 + a * 2)
        elif shape == "leaf":
            half = width * 0.5 * np.sin(np.pi * a**0.75) ** 0.8
        elif shape == "dab":
            half = width * np.sqrt(np.maximum(a * (1 - a), 0))
        else:
            half = np.full_like(a, width * 0.5)
        inside = np.clip(half - np.abs(across) + 0.5, 0, 1)
        inside *= (along > 0) & (along < 1)
        inside *= opacity
        color = np.asarray(color, float)
        paint = np.broadcast_to(color, gx.shape + (3,)).copy()
        if tip is not None:
            paint = paint * (1 - a[..., None]) + np.asarray(tip, float) * a[..., None]
        if rib:
            side = np.where(across > 0, 1.0, 1.0 - rib * 0.5)
            line = np.clip(1.2 - np.abs(across) / max(width * 0.05, 0.8), 0, 1)
            paint = paint * side[..., None] * (1 + rib * line[..., None])
        if dark_base:
            paint = paint * (1 - dark_base * (1 - a[..., None]) ** 2)
        lies = height
        if dome:
            lies = height + dome * np.sqrt(np.clip(1 - (across / np.maximum(half, 0.5)) ** 2, 0, 1))
        index = np.ix_(rows % n, cols % n)
        cover = inside[..., None]
        self.color[index] = self.color[index] * (1 - cover) + paint * cover
        self.alpha[index] = np.maximum(self.alpha[index], inside)
        self.height[index] = self.height[index] * (1 - inside) + lies * inside

    def cutout(self, spread=24):
        """RGBA with the colours continued outside the painted part, so that
        smaller mip levels have no dark seams."""
        weight = (self.alpha > 0.5).astype(float)
        color, total = self.color * weight[..., None], weight.copy()
        filled = np.where(weight[..., None] > 0, self.color, 0)
        have = weight > 0
        for sigma in (1.5, 4, 10, spread, spread * 4):
            w = blur(total, sigma)
            c = blur(color, sigma)
            new = ~have & (w > 0.02)
            filled[new] = (c[new] / w[new][..., None])
            have |= new
        if not have.all():
            filled[~have] = filled[have].mean(0)
        return np.dstack([np.clip(filled, 0, 1), self.alpha])


# --- files -------------------------------------------------------------------

def normals(height, metres, strength=1.0):
    """Normal map (as colours) of a height in metres on a picture that covers
    `metres`. X to the right, Y UP in the picture (glTF, OpenGL)."""
    step = 2 * metres / height.shape[0]
    x = (np.roll(height, 1, 1) - np.roll(height, -1, 1)) / step * strength
    y = (np.roll(height, -1, 0) - np.roll(height, 1, 0)) / step * strength
    n = np.dstack([x, y, np.ones_like(x)])
    return n / np.linalg.norm(n, axis=2, keepdims=True) * (127 / 255) + 128 / 255


def save_height(path, height):
    """Grey, 8 bits, linear."""
    data = (np.clip(height, 0, 1) * 255 + 0.5).astype(np.uint8)
    lines = data.astype(np.int16)
    up = (lines - np.pad(lines, ((1, 0), (0, 0)))[: len(lines)]) & 255
    _write(path, data.shape[1], data.shape[0], 8, 0, b"".join(b"\2" + row.astype(np.uint8).tobytes() for row in up), b"")


def save_png(path, image, color=True):
    """color: False for numbers that are not colours. 8 bits per channel, RGB or RGBA; the same input gives the same file."""
    data = (np.clip(image, 0, 1) * 255 + 0.5).astype(np.uint8)
    h, w, channels = data.shape
    rows = data.reshape(h, w * channels).astype(np.int16)
    left = np.pad(rows, ((0, 0), (channels, 0)))[:, : w * channels]
    up = np.pad(rows, ((1, 0), (0, 0)))[:h]
    upper_left = np.pad(left, ((1, 0), (0, 0)))[:h]
    guess = left + up - upper_left
    a, b, c = abs(guess - left), abs(guess - up), abs(guess - upper_left)
    paeth = np.where((a <= b) & (a <= c), left, np.where(b <= c, up, upper_left))
    choices = np.stack([(rows - p) & 255 for p in (left, up, paeth)])
    cost = np.minimum(choices, 256 - choices).sum(2)
    pick = cost.argmin(0)
    out = bytearray()
    for r in range(h):
        out.append((1, 2, 4)[pick[r]])
        out += choices[pick[r], r].astype(np.uint8).tobytes()
    _write(path, w, h, 8, {3: 2, 4: 6}[channels], bytes(out), b"\0" if color else b"")


def _write(path, w, h, bits, kind, body, srgb):
    def chunk(name, content):
        return struct.pack(">I", len(content)) + name + content + struct.pack(">I", zlib.crc32(name + content))
    header = struct.pack(">IIBBBBB", w, h, bits, kind, 0, 0, 0)
    with open(path, "wb") as f:
        f.write(b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", header) + (chunk(b"sRGB", srgb) if srgb else b"")
                + chunk(b"IDAT", zlib.compress(body, 9)) + chunk(b"IEND", b""))
