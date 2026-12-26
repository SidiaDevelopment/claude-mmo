"""Things the townsfolk hold, at the joint `hand_r` like the weapons
(weapons.py): the origin is in the fist, the stick runs along +Y (the
thumb's side, to the working end), what cuts or strikes faces +Z.
"""

import math

import numpy as np

import painting as pt
from chores import BROOM
from painting import layers
from shapes import Model
from weapons import ONE

ASH, OAK, IRON, STEEL, STRAW = 0x9A7248, 0x6E4A2B, 0x5A5D64, 0x9AA0A8, 0xB9904E


def shaft(m, low, high, thick=0.015, color=ASH, bend=0.0, n=8):
    ys = np.linspace(low, high, 6)
    m.tube("shaft", [(0, y, bend * math.sin(3 * (y - low) / (high - low)), thick, thick) for y in ys], pt.wood(color, seed=201), ONE, n=n, front=(0, 0, 1))


def hammer():
    m = Model("tool_hammer")
    shaft(m, -0.075, 0.300, 0.0155)
    iron = pt.metal(IRON, seed=202)
    m.block("head", (0, 0.285, 0.005), (0.050, 0.050, 0.135), iron, ONE, bevel=0.35)
    m.block("face", (0, 0.285, 0.080), (0.060, 0.060, 0.030), iron, ONE, bevel=0.35)
    return m


def axe():
    m = Model("tool_axe")
    shaft(m, -0.100, 0.440, 0.0155, bend=0.012)
    steel = pt.metal(STEEL, seed=203)
    m.block("eye", (0, 0.405, 0.000), (0.042, 0.075, 0.065), pt.metal(IRON, seed=204), ONE, bevel=0.35)

    def side(x):
        def at(u, v):
            z = 0.025 + 0.120 * v
            half = 0.030 + 0.050 * v**1.6
            return (x * (1 - v) * 0.018, 0.405 + (u - 0.5) * 2 * half - 0.018 * v, z + 0.010 * (1 - (2 * u - 1) ** 2) * v)
        return at
    for x in (1, -1):
        m.sheet("blade", side(x), 4, 4, 0.002, steel, ONE, around=(-x * 0.2, 0.40, 0.08), back_too=False)
    return m


def saw():
    """A bow saw: the blade below, the bow above."""
    m = Model("tool_saw")
    wood = pt.wood(OAK, seed=205)
    m.tube("grip", [(0, -0.055, 0, 0.016, 0.016), (0, 0.060, 0, 0.016, 0.016)], wood, ONE, n=8)
    m.tube("bow", [(0, 0.030, 0.010, 0.013, 0.013), (0, 0.070, -0.110, 0.013, 0.013), (0, 0.220, -0.175, 0.013, 0.013), (0, 0.520, -0.175, 0.013, 0.013), (0, 0.670, -0.110, 0.013, 0.013), (0, 0.705, 0.040, 0.013, 0.013)],
           wood, ONE, n=6, front=(1, 0, 0))
    m.block("blade", (0, 0.375, 0.030), (0.008, 0.660, 0.045), layers(pt.metal(STEEL, seed=206), teeth), ONE, n=4)
    return m


def teeth(s, c):
    gap = (s.p[..., 2] > 0.040) * ((s.p[..., 1] / 0.016) % 1.0 > 0.5)
    s.h = s.h - 0.0010 * gap
    return pt.shade(c, 1 - 0.45 * gap)


def broom():
    """A bundle of twigs on a stick."""
    m = Model("tool_broom")
    shaft(m, -0.220, BROOM - 0.30, 0.0155)

    def twigs(s):
        twig = pt.noise(np.stack([s.u * 46, s.v * 2.2, s.u * 0], -1), 1.0, 207)
        s.feel(0.0050 * twig, 0.80)
        return pt.shade(s.base(STRAW), 0.70 + 0.65 * twig)
    end = BROOM
    m.tube("twigs", [(0, end - 0.400, 0, 0.020, 0.020), (0, end - 0.385, 0, 0.032, 0.030), (0, end - 0.300, 0, 0.044, 0.034), (0, end - 0.120, 0, 0.078, 0.042), (0, end, 0, 0.098, 0.046)], twigs, ONE, n=14, level=True)
    for y, r in ((end - 0.360, 0.038), (end - 0.300, 0.047)):
        m.tube("cord", [(0, y - 0.010, 0, r - 0.006, r * 0.80), (0, y - 0.004, 0, r, r * 0.88), (0, y + 0.006, 0, r + 0.001, r * 0.88), (0, y + 0.012, 0, r - 0.004, r * 0.80)], pt.cloth(0x6E4A2B, seed=208), ONE, n=12, level=True)
    return m


def fork():
    m = Model("tool_fork")
    shaft(m, -0.250, BROOM - 0.26, 0.0155)
    iron = pt.metal(IRON, seed=209)
    m.tube("socket", [(0, BROOM - 0.32, 0, 0.018, 0.018), (0, BROOM - 0.315, 0, 0.021, 0.021), (0, BROOM - 0.255, 0, 0.018, 0.018)], iron, ONE, n=8, level=True)
    for i, x in enumerate((-0.075, 0.0, 0.075)):
        m.tube(f"tine{i}", [(x * 0.2, BROOM - 0.265, 0, 0.010, 0.010), (x * 0.9, BROOM - 0.235, 0.008, 0.010, 0.010), (x, BROOM - 0.180, 0.018, 0.009, 0.009), (x, BROOM - 0.080, 0.016, 0.008, 0.008), (x, BROOM, -0.004, 0.002, 0.002)],
               iron, ONE, n=6, front=(0, 0, 1))
    return m


def cup():
    """A wooden beaker with two hoops, held round the middle."""
    m = Model("tool_cup")

    def staves(s):
        c, joint = pt.wood(OAK, seed=210)(s), np.exp(-((((s.u * 11) % 1.0) - 0.5) / 0.07) ** 2)
        s.h = s.h - 0.0016 * joint
        return pt.shade(c, 1 - 0.30 * joint)
    m.tube("beaker", [(0, -0.062, 0, 0.032, 0.032), (0, -0.060, 0, 0.037, 0.037), (0, 0.000, 0, 0.036, 0.036), (0, 0.070, 0, 0.041, 0.041), (0, 0.072, 0, 0.035, 0.035), (0, 0.040, 0, 0.032, 0.032)],
           staves, ONE, n=14, level=True, caps=(True, False))
    m.tube("ale", [(0, 0.036, 0, 0.033, 0.033), (0, 0.044, 0, 0.033, 0.033)], lambda s: pt.wet(s, s.base(0xC9A050)), ONE, n=10, level=True, detail=0.5)
    for y, r in ((-0.045, 0.0375), (0.050, 0.0405)):
        m.tube("hoop", [(0, y - 0.007, 0, r - 0.003, r - 0.003), (0, y - 0.006, 0, r + 0.002, r + 0.002), (0, y + 0.006, 0, r + 0.0025, r + 0.0025), (0, y + 0.007, 0, r - 0.003, r - 0.003)], pt.metal(0x8A8F98, seed=211), ONE, n=14, level=True, caps=(False, False))
    return m


def rod():
    """2.6 m of hazel, with a line that hangs from its tip to the water."""
    m = Model("tool_rod")
    m.tube("rod", [(0, -0.300, 0, 0.0165, 0.0165), (0, 0.300, 0, 0.0145, 0.0145), (0, 1.000, 0.010, 0.0115, 0.0115), (0, 1.700, 0.035, 0.0085, 0.0085), (0, 2.300, 0.090, 0.005, 0.005)],
           layers(pt.wood(ASH, seed=212), pt.band(0x553520, 0.20, 0.42)), ONE, n=7, front=(0, 0, 1))
    # The rod slants up by 27 degrees in `fish`: down is this way in its axes.
    down = np.array([0.0, -math.sin(math.radians(27)), math.cos(math.radians(27))])
    tip = np.array([0.0, 2.295, 0.089])
    m.tube("line", [(*(tip + down * t), 0.0022, 0.0022) for t in (0.0, 0.9, 1.8)], lambda s: s.base(0xD8D4C4), ONE, n=3, front=(1, 0, 0), detail=0.4)
    m.ball("float", tuple(tip + down * 1.80), (0.022, 0.022, 0.030), lambda s: pt.mix(s.base(0xE8DFCC), pt.rgb(0xB5402F), (s.v > 0.5) * 1.0), ONE, n=8, rows=6)
    return m


ALL = ("hammer", "axe", "saw", "broom", "fork", "cup", "rod")
