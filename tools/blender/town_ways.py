"""The ways of the townsfolk through the town: as people walk, not as a grid has it.

A way is made in four steps:

1. A search over cells of 0.5 m finds the cheapest way. Every place has a price per metre
   (`price`): streets are cheap, places close to a wall or a stall dear, water is closed.
2. It is pulled taut: of its cells only those stay as corners that make the whole cheaper.
3. The corners move to where the way is cheapest, and those that no longer help go.
4. Every corner becomes an arc, as wide as there is room.

The same price decides everywhere, so that a way that was pulled taut does not leave the
street or brush along a wall for a few saved centimetres.
"""

import heapq
import math

import numpy as np

FINE = 0.125  # Metres between two samples of the room and of the price.
BODY = 0.4  # Radius of a player, as the game's own check has it: never less than that.
LEAST = 0.41  # The same with something for rounding: in gates and between things.
COMFORT = 1.15  # Metres from the middle of a person to a wall where nobody minds it.
RAILING = 0.7  # The same on bridges and on the pier, which are there to be walked on.
SHORE = 0.2  # From the middle of a person to the cells with water, which reach up to 0.25 m beyond it.
WASHED = 0.25  # How high above still water the waves come: there one walks only if one must.
GRASS = 0.7  # What a metre beside the streets costs more than one on them.
TURN = 0.5  # Metres that one goes farther to save a turn of one radian (squared).
CORNER = 0.25  # Metres that every corner costs.
ARC = 3.0  # Metres before a corner where its arc begins, if there is room.
SHARP = math.radians(14)  # Turn from one piece of an arc to the next, at most.
PIECE = 0.4  # Length of a piece of an arc, about.
CLOSED = 1e4  # Price where nobody can walk.


class Ways:
    """Cheapest ways on the checked ground."""

    def __init__(self, town, check):
        from town_design import GATHER, SEA_EDGE, SPAWN, STREAM, WATER
        from town_export import PIER, on_the_shore
        from town_layout import RADIUS, W, H, X0, Z0, STEP, away, blur
        assert BODY >= RADIUS
        g = town.ground
        self.x0, self.z0 = X0, Z0
        shape = round((H - 1) * STEP / FINE) + 1, round((W - 1) * STEP / FINE) + 1
        self.fx, self.fz = np.meshgrid(X0 + FINE * np.arange(shape[1]), Z0 + FINE * np.arange(shape[0]))

        # Where feet cannot go: solid things. The check knows the town only; the game also has what
        # lies on the beach and on the pier.
        beach = [{"x": x, "z": z, "hx": hx, "hz": hz, "yaw": yaw} for _, x, z, hx, hz, _, yaw in on_the_shore(SEA_EDGE)]
        beach += [{"x": p[1], "z": p[2], "yaw": 0.0, **({"r": p[3]} if p[0] == "cylinder" else {"hx": p[3], "hz": p[4]})} for p in PIER]
        self.solids = town.solids + beach
        room = np.full(shape, 9.0)
        for s in self.solids:
            r = (s["r"] if "r" in s else math.hypot(s["hx"], s["hz"])) + 2.0
            w = self._window(s["x"], s["z"], r)
            room[w] = np.minimum(room[w], away(s, self.fx[w], self.fz[w]))
        # Ground that is too steep or too deep; the woods and what is outside the map.
        steep = ~check.ground_ok
        room = np.minimum(room, self._from_cells(steep | (check.room <= 0), shape))
        # As the game does, the inner corners of the stairs that such cells make are filled by half.
        p = np.pad(steep, 1)
        for left in (True, False):
            for above in (True, False):
                inner = ~steep & (p[1:-1, :-2] if left else p[1:-1, 2:]) & (p[:-2, 1:-1] if above else p[2:, 1:-1])
                room = np.minimum(room, self._from_cells(inner, shape, (left, above)))
        # Water that one could wade through, but not where a deck lies above it.
        wet = g.stream_away < STREAM["water_width"] / 2
        wet |= g.pond < 0.97
        wet |= (self._rows(Z0, STEP, H) >= SEA_EDGE) & (g.h < WATER)
        deck = g.decks() > g.h + 0.05
        cells = lambda a: a[:-1, :-1] | a[1:, :-1] | a[:-1, 1:] | a[1:, 1:]  # noqa: E731
        self.wet = cells(wet & ~deck) & ~cells(deck)
        self.dry_room = self._from_cells(self.wet, shape)
        self.room = np.minimum(room, self.dry_room + BODY - SHORE)

        # The price of a metre.
        street = blur((g.street | deck).astype(float), 0.5 / STEP)
        street = np.clip((self._finer(street) - 0.4) / 0.5, 0, 1)
        comfort = np.where(self._finer(deck.astype(float)) > 0.5, RAILING, COMFORT)
        tight = np.clip((comfort - self.room) / (comfort - BODY), 0, 1)
        self.price = (1 + GRASS * (1 - street)) * (1 + 5 * tight ** 2)
        washed = (self._rows(Z0, STEP, H) >= SEA_EDGE) & (g.h < WATER + WASHED) & ~deck
        self.price *= 1 + 3 * self._finer(washed.astype(float))
        gather = np.hypot(self.fx - GATHER[0], self.fz - GATHER[1]) < GATHER[2] + 0.3
        self.price = np.where(gather, self.price * 60, self.price)
        self.price = np.where(self.room < LEAST - 0.005, CLOSED, self.price)

        # The cells of the search: their middles, from which the ways begin and end.
        k = 2
        n, m = (check.reached.shape[0] // k) * k, (check.reached.shape[1] // k) * k
        self.x, self.z = (a[: len(a) // k * k].reshape(-1, k).mean(1) for a in (check.cx[0], check.cz[:, 0]))
        gx, gz = np.meshgrid(self.x, self.z)
        reached = check.reached[:n, :m].reshape(n // k, k, m // k, k).all(3).all(1)
        cost = self._look(self.price, gx, gz)
        self.ok = reached & (cost < CLOSED / 4) & (self._look(self.room, gx, gz) >= LEAST)
        self.cost = cost
        self.known = {}
        self.ok = self._reached(self.cell(*SPAWN)[0])

    # --- maps

    @staticmethod
    def _rows(start, step, n):
        return (start + step * np.arange(n))[:, None]

    def _window(self, x, z, r):
        i, j = (x - self.x0) / FINE, (z - self.z0) / FINE
        r = r / FINE
        return np.s_[max(math.floor(j - r), 0):max(math.ceil(j + r) + 1, 0), max(math.floor(i - r), 0):max(math.ceil(i + r) + 1, 0)]

    def _from_cells(self, closed, shape, corner=None, reach=1.75):
        """Distance to the nearest closed cell of 0.25 m, or to the half of it at one corner:
        (left, above)."""
        out = np.full(shape, 9.0)
        cell = round(0.25 / FINE)
        n = math.ceil(reach / FINE)
        rows, columns = closed.shape
        for dj in range(-n, n + cell + 1):
            for di in range(-n, n + cell + 1):
                # A sample this far from the first corner of a cell.
                if corner is None:
                    d = math.hypot(max(-di, di - cell, 0), max(-dj, dj - cell, 0)) * FINE
                else:
                    d = _from_half(di if corner[0] else cell - di, dj if corner[1] else cell - dj, cell) * FINE
                if d > reach:
                    continue
                # Samples (j * cell + dj, i * cell + di) of all cells (j, i) that are inside.
                j0, i0 = max(0, -(dj // cell)), max(0, -(di // cell))
                j1, i1 = min(rows, (shape[0] - 1 - dj) // cell + 1), min(columns, (shape[1] - 1 - di) // cell + 1)
                part = out[j0 * cell + dj:(j1 - 1) * cell + dj + 1:cell, i0 * cell + di:(i1 - 1) * cell + di + 1:cell]
                np.minimum(part, np.where(closed[j0:j1, i0:i1], d, 9.0), out=part)
        return out

    @staticmethod
    def _finer(a):
        """From samples every 0.25 m to one every FINE."""
        k = round(0.25 / FINE)
        rows, columns = ((n - 1) * k + 1 for n in a.shape)
        a = np.stack([np.interp(np.arange(columns) / k, np.arange(a.shape[1]), r) for r in a])
        return np.stack([np.interp(np.arange(rows) / k, np.arange(a.shape[0]), c) for c in a.T], 1)

    def _look(self, field, x, z):
        i = np.clip((x - self.x0) / FINE, 0, field.shape[1] - 1.001)
        j = np.clip((z - self.z0) / FINE, 0, field.shape[0] - 1.001)
        a, b = i.astype(int), j.astype(int)
        u, v = i - a, j - b
        return (field[b, a] * (1 - u) + field[b, a + 1] * u) * (1 - v) + (field[b + 1, a] * (1 - u) + field[b + 1, a + 1] * u) * v

    def _along(self, field, p, q):
        """`field` on straight pieces from p[n] to q[n]: values[n, sample], and their lengths."""
        long = np.hypot(*(q - p).T)
        t = np.linspace(0, 1, max(int(long.max(initial=0) / FINE) + 2, 3))
        at = p[:, None, :] + (q - p)[:, None, :] * t[None, :, None]
        return self._look(field, at[..., 0], at[..., 1]), long

    def prices(self, p, q):
        """What the straight pieces from p[n] to q[n] cost."""
        out = np.empty(len(p))
        for k in range(0, len(p), 400):
            values, long = self._along(self.price, p[k:k + 400], q[k:k + 400])
            out[k:k + 400] = values.mean(1) * long
        return out

    # --- the search

    def _reached(self, start):
        """The cells that one gets to with dry feet."""
        out, todo = np.zeros_like(self.ok), [start]
        out[start] = True
        while todo:
            j, i = todo.pop()
            for q in ((j + 1, i), (j - 1, i), (j, i + 1), (j, i - 1)):
                if 0 <= q[0] < out.shape[0] and 0 <= q[1] < out.shape[1] and self.ok[q] and not out[q]:
                    out[q] = True
                    todo.append(q)
        return out

    def cell(self, x, z):
        """The nearest cell where a way can begin, and how far it is."""
        j, i = np.searchsorted(self.z, z), np.searchsorted(self.x, x)
        s = np.s_[max(j - 8, 0):j + 8, max(i - 8, 0):i + 8]
        d = np.where(self.ok[s], np.hypot(*np.meshgrid(self.x[s[1]] - x, self.z[s[0]] - z)), np.inf)
        a, b = np.unravel_index(np.argmin(d), d.shape)
        return (int(a + s[0].start), int(b + s[1].start)), float(d[a, b])

    def place(self, cell):
        return float(self.x[cell[1]]), float(self.z[cell[0]])

    def find(self, a, b):
        """The cells from a to b, or None."""
        best, last, todo = {a: 0.0}, {}, [(0.0, a)]
        ok, cost = self.ok, self.cost
        while todo:
            _, at = heapq.heappop(todo)
            if at == b:
                out = [b]
                while out[-1] != a:
                    out.append(last[out[-1]])
                return out[::-1]
            here = best[at]
            for dj in (-1, 0, 1):
                for di in (-1, 0, 1):
                    q = (at[0] + dj, at[1] + di)
                    if (dj or di) and 0 <= q[0] < ok.shape[0] and 0 <= q[1] < ok.shape[1] and ok[q] and ok[at[0] + dj, at[1]] and ok[at[0], at[1] + di]:
                        c = here + (1.414 if dj and di else 1.0) * (cost[q] + cost[at]) / 2
                        if c < best.get(q, math.inf) - 1e-9:
                            best[q], last[q] = c, at
                            heapq.heappush(todo, (c + math.hypot(q[0] - b[0], q[1] - b[1]), q))
        return None

    def between(self, p, q):
        """The way from one place to another as a line of points, or None. The way back is
        the same line."""
        a, b = self.cell(*p)[0], self.cell(*q)[0]
        key = min(a, b), max(a, b)
        if key not in self.known:
            cells = self.find(*key)
            self.known[key] = None if cells is None else self.smooth(np.array([self.place(c) for c in cells]))
        line = self.known[key]
        return line if line is None or key[0] == a else line[::-1]

    # --- its shape

    def smooth(self, p):
        return [(float(x), float(z)) for x, z in self.arcs(self.settle(self.taut(p)))]

    def taut(self, p):
        """The cheapest line whose corners are all among the points p."""
        n = len(p)
        best, last = np.full(n, np.inf), np.zeros(n, int)
        best[0] = 0
        for i in range(n - 1):
            q = p[i + 1:]
            c = best[i] + CORNER + self.prices(np.broadcast_to(p[i], q.shape), q)
            better = c < best[i + 1:]
            best[i + 1:][better], last[i + 1:][better] = c[better], i
        out = [n - 1]
        while out[-1]:
            out.append(int(last[out[-1]]))
        return p[out[::-1]]

    def settle(self, p):
        """Moves the corners to where the way is cheapest, and drops those that do not help."""
        ring = [(r * math.cos(a), r * math.sin(a)) for r in (0.06, 0.2, 0.6) for a in np.arange(12) * math.pi / 6]
        moves = np.array([(0.0, 0.0)] + ring)
        for _ in range(60):
            changed = False
            k = 1
            while k < len(p) - 1:
                before, after = p[k - 1], p[k + 1]
                tries = p[k] + moves
                many = lambda a: np.broadcast_to(a, tries.shape)  # noqa: E731
                cost = self.prices(many(before), tries) + self.prices(tries, many(after)) + CORNER
                near = p[max(k - 2, 0):k], p[k + 1:k + 3]
                cost += np.array([self._bends(np.vstack([near[0], t, near[1]])) for t in tries])
                without = self.prices(before[None], after[None])[0] + self._bends(np.vstack(near))
                m = int(np.argmin(cost))
                if without <= cost[m]:
                    p, changed = np.delete(p, k, 0), True
                    continue
                if m and cost[m] < cost[0] - 1e-4:
                    p[k], changed = tries[m], True
                k += 1
            if not changed:
                break
        return p

    @staticmethod
    def _bends(p):
        d = np.diff(p, axis=0)
        a = np.arctan2(d[:, 0], d[:, 1])
        turn = (np.diff(a) + math.pi) % (2 * math.pi) - math.pi
        return TURN * float((turn ** 2).sum())

    def arcs(self, p):
        """Rounds every corner."""
        if len(p) < 3:
            return p
        d = np.diff(p, axis=0)
        long = np.hypot(*d.T)
        ahead = d / long[:, None]
        turn = np.array([abs((math.atan2(*b) - math.atan2(*a) + math.pi) % (2 * math.pi) - math.pi) for a, b in zip(ahead, ahead[1:])])
        # Two corners share the piece between them; the sharper one gets more of it.
        need = np.maximum(turn, 0.05)
        out = [p[0]]
        for k in range(1, len(p) - 1):
            t = need[k - 1]
            before = long[k - 1] * (0.85 if k == 1 else t / (t + need[k - 2]))
            after = long[k] * (0.85 if k == len(p) - 2 else t / (t + need[k]))
            size = min(before, after, ARC)
            while True:
                a, b = p[k] - ahead[k - 1] * size, p[k] + ahead[k] * size
                pieces = max(math.ceil(turn[k - 1] / SHARP * 1.5), min(math.ceil(size * 2 / PIECE), math.ceil(turn[k - 1] / math.radians(5))), 2)
                s = np.linspace(0, 1, pieces + 1)[:, None]
                arc = (1 - s) ** 2 * a + 2 * s * (1 - s) * p[k] + s ** 2 * b
                corner = self.prices(np.array([a, p[k]]), np.array([p[k], b])).sum()
                # The inside of a corner may be a little tighter than the corner, but not much.
                if self.prices(arc[:-1], arc[1:]).sum() <= corner * 1.04 or size < 0.15:
                    break
                size *= 0.85
            out += list(arc)
        out = np.array(out + [p[-1]])
        # Where one arc ends the next one may begin.
        keep = np.concatenate([[True], np.hypot(*np.diff(out[:-1], axis=0).T) > 0.02, [True]])
        return out[keep]

    # --- looking at the result

    def samples(self, line, step=0.1):
        out = [np.array(line[:1])]
        for a, b in zip(line, line[1:]):
            n = max(int(math.dist(a, b) / step) + 1, 1)
            out.append(np.array(a) + (np.array(b) - a) * (np.arange(1, n + 1) / n)[:, None])
        return np.vstack(out)

    def least_room(self, line):
        """How near the way comes to anything, measured at the things themselves."""
        from town_layout import away
        p = self.samples(line, 0.05)
        low, high = p.min(0) - 2, p.max(0) + 2
        room = self._look(self.room, p[:, 0], p[:, 1])
        for s in self.solids:
            if low[0] < s["x"] + 12 and s["x"] - 12 < high[0] and low[1] < s["z"] + 12 and s["z"] - 12 < high[1]:
                room = np.minimum(room, away(s, p[:, 0], p[:, 1]))
        return room

    def problems(self, line):
        """What is wrong with a way, in words."""
        room, p = self.least_room(line), self.samples(line, 0.05)
        out = []
        if room.min() < BODY + 0.002:
            k = int(np.argmin(room))
            out.append(f"has only {room[k]:.2f} m at ({p[k, 0]:.1f}, {p[k, 1]:.1f})")
        out += [f"turns by {turn:.0f} degrees at ({x:.1f}, {z:.1f})" for turn, x, z in turns(line) if turn > 35]
        return out

    def is_wet(self, line):
        """Whether a way leads through water."""
        p = np.array(line)
        return bool((self._along(self.dry_room, p[:-1], p[1:])[0] <= 0).any())


def _from_half(x, z, size):
    """Distance from the triangle (0, 0), (size, 0), (0, size)."""
    if min(x, z) >= 0 and x + z <= size:
        return 0.0
    within = lambda v: min(max(v, 0), size)  # noqa: E731
    t = within((x - z + size) / 2)  # The nearest place on the long side.
    return min(math.hypot(x - within(x), z), math.hypot(x, z - within(z)), math.hypot(x - t, z - size + t))


def turns(line, ends=1.0):
    """(degrees, x, z) of every point but those within `ends` metres of an end."""
    long = [math.dist(a, b) for a, b in zip(line, line[1:])]
    at, whole = 0.0, sum(long)
    out = []
    for k in range(1, len(line) - 1):
        at += long[k - 1]
        if ends < at < whole - ends:
            a, b, c = line[k - 1:k + 2]
            turn = math.atan2(c[0] - b[0], c[1] - b[1]) - math.atan2(b[0] - a[0], b[1] - a[1])
            out.append((abs(math.degrees((turn + math.pi) % (2 * math.pi) - math.pi)), *b))
    return out
