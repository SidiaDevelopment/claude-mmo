"""The townsfolk: one body builder, dressed by a table.

Every person of `people.cast` in tools/blender/town_layout.json has an entry in
LOOKS below: face, hair, clothes, colours, extras. `build(id)` makes the model.
All of them share one skeleton, so that people with the same `moves` also share
their clips (chores.py). A child is built as an adult and then shrunk, legs and
arms more than the head (`Small`).
"""

import math
import zlib

import numpy as np

import bandit
import human as h
import merchant
import painting as pt
import player
from painting import layers, rgb
from rig import Skeleton, rot, smooth
from shapes import Model

LINEN, WOOL, STRAW = 0xDCCCA8, 0x8E7B5C, 0xC9A760
LEATHER, DARK, BLACK = 0x7A4F30, 0x553520, 0x3A2C22
GOLD, STEEL, IRON = 0xB08A3E, 0x9AA0A8, 0x6C727B
FAIR, ROSY, TAN, OLIVE, BROWN = 0xDFB08B, 0xDDA07C, 0xC98F66, 0xB98258, 0x8F5F40

# --- who looks how ---------------------------------------------------------------------
# moves: whose clips (chores.KINDS). wear: "tunic" (with trousers), "robe" or "dress".
# broad: shoulders and chest; belly: 0..1. `scale` is not in the model: the
# client is to draw the person that much larger or smaller (townsfolk.toml).

LOOKS = {
    "smith": dict(moves="man", scale=1.04, wear="tunic", broad=1.13, belly=0.35, skin=ROSY, hair=("bald", 0x33241C), beard=("full", 0.055), brow=0x33241C,
                  shirt=0xA8977A, sleeves="short", legs=0x453D38, boots=DARK, apron=("bib", 0x6B4329), belt=BLACK, soot=0.5, iris=0x5B4630),
    "smith_boy": dict(moves="man", scale=0.90, wear="tunic", broad=0.90, belly=0.0, skin=FAIR, hair=("thick", 0x5A3A22), brow=0x4A2E1A, young=0.6,
                      shirt=0xB58A3C, sleeves="rolled", legs=0x6A5A48, boots=LEATHER, apron=("waist", 0x7A5232), belt=DARK, iris=0x5C7A48),
    "baker": dict(moves="man", scale=0.98, wear="tunic", broad=1.03, belly=1.0, skin=ROSY, hair=("short", 0x7A5230), beard=("moustache", 0), brow=0x6A4528,
                  shirt=0xE2D8C2, sleeves="rolled", legs=0x7C6A54, boots=LEATHER, apron=("bib", 0xEDE4CE), scarf=0xB5402F, band=0xEDE4CE, hat=("baker", 0xEFE7D4), blush=0.7),
    "greengrocer": dict(moves="woman", scale=0.97, wear="dress", belly=0.25, skin=FAIR, hair=("bun", 0xB98A45), brow=0x8A6232, dress=0x669345, hem=0xE0C27A,
                        blouse=0xE6DABD, sleeves="rolled", bodice=0x4F7A38, apron=("skirt", 0xE6DABD, 0x669345), hat=("straw", STRAW, 0x4F7A38), iris=0x5C7A48),
    "weaver": dict(moves="woman", scale=1.02, wear="dress", belly=0.0, skin=OLIVE, hair=("braid", 0x2B1E1A), brow=0x2B1E1A, dress=0x5F5078, hem=0xD9B45C,
                   blouse=0x5F5078, sleeves="long", bodice=0x443859, shawl=(0xA2623F, 0xE0C27A, 0xC47A5E), iris=0x4A3424, pattern=0xD9B45C),
    "porter": dict(moves="man", scale=1.05, wear="tunic", broad=1.10, belly=0.15, skin=BROWN, hair=("short", 0x201815), stubble=0x2A1D18, brow=0x201815,
                   shirt=0xCDBB95, sleeves="short", vest=0x6E4A2C, legs=0x4B5A66, boots=DARK, sash=0xB5402F, hat=("knit", 0xB5402F), iris=0x3A2618),
    "netmaker": dict(moves="old", scale=0.93, wear="dress", belly=0.35, skin=TAN, hair=("bun", 0xB9B4AA), brow=0x9A958C, old=1.0, dress=0x5F6E7C, hem=0x7F8E9B,
                     blouse=0xCFC6B0, sleeves="long", shawl=(0x35506A, 0xA9B4BC, 0x4E6A84), apron=("skirt", 0xA79A82, 0x6E6450), band=0xA79A82, hat=("scarf", 0x7E8E9C)),
    "fisher": dict(moves="man", scale=1.01, wear="tunic", broad=1.02, belly=0.0, skin=TAN, hair=("short", 0x6E4626), beard=("short", 0.022), brow=0x5A3820,
                   shirt=0x466A86, stripes=0xA9ADA6, sleeves="long", legs=0x7A7160, boots=0x4A3626, tall_boots=True, belt=WOOL, hat=("knit", 0x35546C), scarf=0xCBB98F),
    "fishwife": dict(moves="woman", scale=0.99, wear="dress", belly=0.75, skin=ROSY, hair=("bun", 0x8A5A32), brow=0x6E4626, dress=0x3F7F82, hem=0xE2D3B4,
                     blouse=0xE2D3B4, sleeves="rolled", bodice=0x2F5C62, apron=("skirt", 0xD9D0BC, 0x466A86), hat=("scarf", 0xB5402F), blush=0.7),
    "captain": dict(moves="old", scale=1.02, wear="robe", broad=1.05, belly=0.35, skin=TAN, hair=("long", 0xD8D4CA), beard=("full", 0.095), brow=0xCFCBC2, old=0.8,
                    shirt=0x2F4663, coat=0xB08A3E, sleeves="long", legs=0x3E3A38, boots=BLACK, low=0.44, belt=BLACK, scarf=0xE2D3B4, hat=("felt", 0x26384F, GOLD), iris=0x4F86A8),
    "priest": dict(moves="man", scale=1.0, wear="robe", broad=0.98, belly=0.3, skin=FAIR, hair=("tonsure", 0x8A857C), brow=0x77726A, old=0.6,
                   shirt=0x4A3A33, sleeves="wide", low=0.10, boots=DARK, rope=0xD8C49A, collar=0xE8DFCC, cross=True),
    "washerwoman": dict(moves="woman", scale=0.98, wear="dress", belly=0.55, skin=FAIR, hair=("bun", 0x9A5A34), brow=0x7A4628, dress=0x7FA3BD, hem=0xE8DFCC,
                        blouse=0xEDE4CE, sleeves="rolled", bodice=0x55799A, apron=("skirt", 0xEFE8D6, 0x7FA3BD), hat=("coif", 0xEFE8D6), blush=0.6),
    "farmer": dict(moves="man", scale=1.0, wear="tunic", broad=1.02, belly=0.2, skin=TAN, hair=("short", 0xA97C42), beard=("short", 0.030), brow=0x8A6232,
                   shirt=0xD8C49A, vest=0x7B6A36, sleeves="rolled", legs=0x6A4E34, boots=LEATHER, scarf=0x4F7F62, hat=("straw", STRAW, 0x7A4F30), dirt=0.4),
    "farmwife": dict(moves="woman", scale=1.0, wear="dress", belly=0.2, skin=TAN, hair=("braid", 0xC79A55), brow=0x9A7238, dress=0xA8523A, hem=0xE0C27A,
                     blouse=0xE2D3B4, sleeves="rolled", bodice=0x6E4A2C, apron=("skirt", 0xCDB98E, 0x8A5D36), hat=("scarf", 0x6E8F76)),
    "miller": dict(moves="man", scale=1.03, wear="tunic", broad=1.08, belly=0.8, skin=FAIR, hair=("short", 0xC9C2B4), beard=("moustache", 0), brow=0xB5AE9F, old=0.4,
                   shirt=0xCFC5AE, sleeves="rolled", legs=0xA3967C, boots=0x8A7355, apron=("waist", 0xE6DDC8), hat=("beret", 0xB9AF9A, 0x8E8570), belt=LEATHER),
    "beekeeper": dict(moves="woman", scale=0.98, wear="dress", belly=0.1, skin=OLIVE, hair=("bun", 0x3A271C), brow=0x3A271C, dress=0xC79A3C, hem=0x6E4A2C,
                      blouse=0xEDE4CE, sleeves="long", bodice=0x8A5D36, hat=("veil", STRAW, 0xEFE8D6), iris=0x4A3424),
    "tanner": dict(moves="man", scale=1.01, wear="tunic", broad=1.05, belly=0.1, skin=OLIVE, hair=("short", 0x1F1815), beard=("goatee", 0.035), brow=0x1F1815,
                   shirt=0x6B7043, sleeves="rolled", legs=0x4A3B2E, boots=BLACK, apron=("bib", 0x8A4F2C), hat=("bandana", 0x4F7F62), belt=BLACK, iris=0x3A2618, crease=0.15),
    "woodcutter": dict(moves="man", scale=1.06, wear="tunic", broad=1.12, belly=0.05, skin=FAIR, hair=("thick", 0x8E4A25), beard=("full", 0.080), brow=0x7A3E1E,
                       shirt=0x4F7A45, sleeves="rolled", legs=0x5E4A36, boots=DARK, cowl=0x6E5A40, belt=DARK),
    "herbalist": dict(moves="woman", scale=0.98, wear="dress", belly=0.0, skin=FAIR, hair=("bun", 0x8D7A66), brow=0x6E5E4C, old=0.5, dress=0x7A6A50, hem=0x4F7F62,
                      blouse=0x7A6A50, sleeves="long", hood=(0x3F6B4E, 0x2F523B), satchel=True, belt=LEATHER, iris=0x5C8A5C),
    "innkeeper": dict(moves="woman", scale=1.03, wear="dress", belly=0.65, skin=ROSY, hair=("bun", 0xA8421F), brow=0x7E3418, dress=0x7E2F3A, hem=0xD9B45C,
                      blouse=0xEDE0C2, sleeves="rolled", bodice=0xB08A3E, apron=("skirt", 0xEDE4CE, 0x7E2F3A), keys=True, belt=DARK, blush=0.7),
    "clerk": dict(moves="man", scale=0.97, wear="robe", broad=0.92, belly=0.0, skin=FAIR, hair=("long", 0x4A3A30), beard=("goatee", 0.030), brow=0x3E3028,
                  shirt=0x6A2F4C, sleeves="wide", low=0.12, boots=BLACK, fur=0xCBB58E, hat=("plume", 0x33262E, GOLD), belt=BLACK, satchel=True, crease=0.12),
    "guard": dict(moves="man", scale=0.99, wear="tunic", broad=0.96, belly=0.0, woman=True, skin=FAIR, hair=("braid", 0xB07A3C), brow=0x8A5E2C,
                  shirt="mail", sleeves="long", legs=0x4B4640, boots=DARK, tabard=(0x3F6788, 0xE2D3B4), belt=DARK, sword=True, hat=("kettle", STEEL), gloves=0x5E3E27),
    "watchman": dict(moves="man", scale=1.02, wear="robe", broad=1.05, belly=0.15, skin=TAN, hair=("short", 0x6A625A), beard=("short", 0.026), brow=0x5A524A, old=0.5,
                     shirt=0x3E4A52, sleeves="long", low=0.30, legs=0x3A3632, boots=BLACK, cowl=0x5A3A34, belt=BLACK, lantern=True, hat=("kettle", IRON), gloves=0x3A2C22),
    "nils": dict(moves="child", scale=1.0, wear="tunic", broad=0.92, belly=0.45, skin=FAIR, hair=("thick", 0xC2984F), brow=0x9A7238, young=1.0,
                 shirt=0xB5402F, sleeves="rolled", legs=0x6E7F8C, boots=LEATHER, belt=WOOL, iris=0x3F78A0, blush=0.6),
    "pia": dict(moves="child", scale=0.95, wear="dress", belly=0.55, skin=OLIVE, hair=("tails", 0x3E2A1E), brow=0x3E2A1E, young=1.0, dress=0x4C7391, hem=0xEDE4CE,
                blouse=0xEDE4CE, sleeves="rolled", bodice=0x35546C, low=0.34, apron=("skirt", 0xEDE4CE, 0xB5402F), iris=0x4A3424, blush=0.6),
}


def build(who):
    look = dict(LOOKS[who])
    s = Skeleton(long_skirt=True)
    m = Model("folk_" + who)
    m.glow_color = (1.0, 0.62, 0.22)
    dress = look["wear"] == "dress"
    trunk = (womans if dress else mans)(look)
    lower = skirt_rings(look)
    at_trunk, at_skirt = h.surface(trunk), h.surface(lower)

    head(m, look, dress or look.get("woman"))
    body(m, look, trunk, lower)
    hands(m, s, look)
    arms(m, s, look, dress)
    if not dress and look["wear"] == "tunic":
        h.trousers(m, layers(pt.cloth(look["legs"], folds=0.7, dirt=0.35 + look.get("dirt", 0), seed=104), pt.gradient(0.3, 0.95, 0.85)))
    elif look["wear"] == "robe" and look.get("legs"):
        h.trousers(m, pt.cloth(look["legs"], folds=0.6, seed=104))
    boots = pt.leather(look.get("boots", DARK), seed=105, worn=0.5)
    if look.get("tall_boots"):
        h.boots(m, boots, top=0.45, cuff=pt.leather(0x6A4E36, seed=106))
    else:
        h.boots(m, boots, top=0.36 if look["wear"] == "tunic" else 0.40, size=0.93 if dress else 1.0, shaft=0.96)

    if look.get("vest"):
        vest(m, at_trunk, look)
    if look.get("bodice"):
        bodice(m, at_trunk, look)
    if look.get("tabard"):
        tabard(m, at_trunk, at_skirt, *look["tabard"])
    if look.get("apron"):
        apron(m, at_trunk, at_skirt, look)
    waist(m, at_trunk, at_skirt, look)
    neck(m, at_trunk, look)
    extras(m, at_trunk, at_skirt, look)
    hair(m, look)
    beard(m, look)
    hat(m, look)
    for part in m.parts:  # Skulls are round on top, whatever is drawn over them.
        e = {"head": 0.0, "hair": 0.012, "cloth": 0.024}.get(part.name)
        if e is None:
            continue
        y = part.points[:, 1]
        if part.name == "hair" and look.get("hat") and look["hat"][0] in ("knit", "baker", "beret", "plume", "kettle"):
            part.points[:, [0, 2]] *= 1 - 0.14 * smooth(1.700, 1.730, y)[:, None]  # Pressed flat.
            continue
        r = np.clip(np.hypot(part.points[:, 0], part.points[:, 2] + 0.010) / (0.128 + e), 0, 1)
        rounded = 1.706 + (0.102 + e) * np.sqrt(1 - r**2)
        part.points[:, 1] = y + np.maximum(rounded - y, 0) * smooth(1.752, 1.780, y)
    return m, s


# --- the body ----------------------------------------------------------------------------

def shaped(rings, broad=1.0, belly=0.0, slope=0.070):
    out = []
    for x, y, z, rx, front, back, p in rings:
        k = 1 + (broad - 1) * float(smooth(1.0, 1.25, y)) * float(smooth(1.47, 1.40, y))
        round_ = belly * math.exp(-(((y - 1.09) / 0.115) ** 2))
        ridge = slope * math.exp(-(((y - 1.458) / 0.022) ** 2))  # From the neck to the sleeves.
        out.append((x, y, z, rx * k + ridge + 0.036 * round_, front * (1 + (k - 1) * 0.6) + 0.066 * round_, back * (1 + (k - 1) * 0.6) + 0.012 * round_, p))
    return out


def caped(look):
    return any(look.get(cape) for cape in ("cowl", "hood", "fur", "shawl"))


def slope(look):
    return 0.0 if caped(look) else 0.070


def mans(look):
    return shaped(player.TRUNK, look.get("broad", 1.0), look["belly"], slope(look))


def womans(look):
    return shaped(merchant.TRUNK, 0.95, look["belly"] * 0.8 - 0.25, slope(look))


def skirt_rings(look):
    """The outside of what hangs from the waist, top to bottom."""
    if look["wear"] == "tunic":
        rows = [(1.060, 0.143, 0.104, 0.099), (0.985, 0.164, 0.119, 0.122), (0.910, 0.186, 0.138, 0.146), (0.830, 0.200, 0.153, 0.163),
                (0.750, 0.210, 0.165, 0.176), (0.665, 0.218, 0.174, 0.186)]
        low = look.get("low", 0.665)
    elif look["wear"] == "robe":
        rows = [(1.080, 0.146, 0.108, 0.100), (0.985, 0.176, 0.128, 0.132), (0.880, 0.202, 0.154, 0.164), (0.750, 0.218, 0.174, 0.186), (0.610, 0.230, 0.188, 0.202),
                (0.490, 0.240, 0.198, 0.212), (0.350, 0.250, 0.210, 0.224), (0.220, 0.260, 0.222, 0.236), (0.100, 0.270, 0.234, 0.248)]
        low = look.get("low", 0.10)
    else:
        rows = [(y, a * 0.97, f * 0.97, b * 0.97) for _, y, _, a, f, b, _ in merchant.SKIRT]
        low = look.get("low", 0.115)
    if look["wear"] == "dress":
        rows = [(1.082, rows[0][1] - 0.024, rows[0][2] - 0.024, rows[0][3] - 0.024)] + rows[1:]
    k = look["belly"]
    rows = [(y, a + 0.022 * k * w, f + 0.058 * k * w, b + 0.012 * k * w) for y, a, f, b in rows for w in [math.exp(-(((y - 1.07) / 0.20) ** 2))]]
    if low > rows[-1][0]:
        ys = [r[0] for r in rows][::-1]
        end = (low, *(float(np.interp(low, ys, [r[i] for r in rows][::-1])) for i in (1, 2, 3)))
        rows = [r for r in rows if r[0] > low + 0.03] + [end]
    return h.full([(0, y, 0.0, a, f, b, 2.2) for y, a, f, b in rows])


def mail(s):
    """Rings of steel, seen as a pattern."""
    c = pt.metal(0x838A92, seed=108)(s)
    x, y = s.x / 0.013, s.y / 0.011
    row = np.floor(y)
    r = np.hypot((x + 0.5 * (row % 2)) % 1.0 - 0.5, y % 1.0 - 0.5)
    s.feel(0.0024 * np.exp(-((r - 0.38) / 0.15) ** 2), 0.46, pt.METAL)
    return pt.shade(c, 1.10 - 0.55 * np.exp(-((r - 0.10) / 0.16) ** 2) + 0.12 * np.exp(-((r - 0.40) / 0.10) ** 2))


def shirt_paint(look, seed, fold=(16, 3.5, 16)):
    color = look.get("blouse", look.get("shirt"))
    if color == "mail":
        return mail
    more = []
    if look.get("stripes"):
        more.append(lambda s, c: pt.mix(c, rgb(look["stripes"]), 0.85 * (np.sin(s.p[..., 1] * 2 * np.pi / 0.062) > 0.45)))
    if look.get("soot"):
        more.append(lambda s, c: pt.mix(c, rgb(0x3A322C), look["soot"] * pt.smooth(0.5, 0.8, pt.cloud(s.p, 7, 109))))
    return layers(pt.cloth(color, folds=0.6, fold_scale=fold, seed=seed), *more)


def body(m, look, trunk, lower):
    dress = look["wear"] == "dress"
    bare = pt.skin(look["skin"])

    def opening(s, c):
        """Skin above the collar, and in a short slit below it."""
        x, y, z = abs(s.p[..., 0]), s.p[..., 1], s.p[..., 2]
        line = 1.385 + 0.5 * np.clip(0.06 - z, 0, 0.12) + 1.2 * np.clip(x - 0.055, 0, 1) if dress else 1.440 + 0.25 * np.clip(0.05 - z, 0, 0.1) + np.clip(x - 0.070, 0, 1)
        if not dress and look["wear"] == "tunic":
            line = np.where(z > 0, np.minimum(line, 1.350 + 2.6 * x), line)
        c = pt.shade(c, 1 - 0.35 * np.exp(-((y - line) / 0.004) ** 2))
        return s.cover(c, bare, pt.smooth(line - 0.001, line + 0.001, y))

    seams = [opening] if not look.get("shirt") == "mail" else []
    if look.get("coat"):
        seams.append(lambda s, c: buttons(s, c, look["coat"]))
    m.tube("trunk", trunk, layers(shirt_paint(look, 102), *seams), h.TORSO, n=20, level=True, caps=(True, False), detail=0.9)

    color = look.get("dress", look.get("shirt"))
    low = lower[-1][1]
    deep = 0.016 if low < 0.5 else 0.009

    def ripple(p, a, t):
        amount = float(smooth(1.02, 0.45, p[1])) if low < 0.5 else float(smooth(0.98, 0.70, p[1]))
        if look.get("apron"):
            amount *= 0.3 + 0.7 * float(smooth(0.6, 1.1, abs((a + math.pi) % (2 * math.pi) - math.pi)))
        out = np.array([p[0], 0, p[2]]) / max(math.hypot(p[0], p[2]), 1e-6)
        return p + out * amount * (deep * math.sin(8 * a) + 0.3 * deep * math.sin(13 * a + 1))
    _, y, _, a, f, b, q = lower[-1]
    inside = [(0, y - 0.006, 0, a - 0.006, f - 0.006, b - 0.006, q), (0, y + 0.075, 0, a - 0.026, f - 0.026, b - 0.026, q)]
    more = [pt.gradient(low, 1.0, 0.80)]
    if look.get("hem"):
        more.insert(0, pt.band(look["hem"], 0.105, 0.135, from_end=True))
    if look.get("pattern"):
        more.insert(0, lambda s, c: diamonds(s, c, look["pattern"]))
    if look.get("coat"):
        more.insert(0, pt.band(look["coat"], 0.090, 0.106, from_end=True))
        more.insert(0, lambda s, c: buttons(s, c, look["coat"]))
    if look.get("stripes"):
        more.insert(0, lambda s, c: pt.mix(c, rgb(look["stripes"]), 0.85 * (np.sin(s.p[..., 1] * 2 * np.pi / 0.062) > 0.45)))
    cloth = mail if color == "mail" else pt.cloth(color, folds=0.65, fold_scale=(18, 1.8, 18), seed=103, dirt=0.18 + look.get("dirt", 0) * 0.5)
    m.tube("skirt", lower + inside, layers(cloth, *more), h.SKIRT, n=26, level=True, shape=ripple, caps=(False, False), detail=0.85)


def buttons(s, c, color):
    """A coat closed in front: a dark seam, a border and brass buttons beside it."""
    x, y, front = s.p[..., 0], s.p[..., 1], s.p[..., 2] > 0
    c = pt.shade(c, 1 - 0.5 * np.exp(-((x - 0.004) / 0.004) ** 2) * front)
    s.h = s.h + 0.0022 * pt.smooth(0.006, 0.0, x) * pt.smooth(-0.075, -0.070, x) * front
    for side in (-0.045, 0.045):
        r = np.hypot(x - side, (y % 0.085) - 0.0425)
        c = pt.shade(c, 1 - 0.35 * np.exp(-((r - 0.012) / 0.003) ** 2) * front * (y < 1.40))
        on = pt.smooth(0.0115, 0.0095, r) * front * (y < 1.40)
        s.h = s.h + 0.5 * np.sqrt(np.maximum(0.0115**2 - r**2, 0)) * on
        s.turn(on, rough=0.42, metal=pt.METAL)
        c = pt.mix(c, rgb(color) * 1.15, on)
    return c


def diamonds(s, c, color):
    y = s.height - s.y - 0.200
    x = (s.x / 0.075) % 1.0 - 0.5
    d = abs(x) * 2 + abs(y) / 0.040
    on = pt.smooth(1.0, 0.92, d) * pt.smooth(0.50, 0.58, d)
    s.h = s.h + 0.0008 * on
    return pt.mix(c, rgb(color), on * 0.9)


def head(m, look, woman):
    young, old = look.get("young", 0.0), look.get("old", 0.0)
    own = np.random.default_rng(zlib.crc32(m.name.encode())).uniform(-1, 1, 5)  # Nobody has the same face.
    face = h.face(look["skin"], iris=look.get("iris", 0x4A6E8C), brow=look["brow"], stubble=look.get("stubble"), blush=look.get("blush", 0.45),
                  brow_width=0.0030 if woman else 0.0050 - 0.0012 * young, brow_tilt=0.10 - 0.12 * old, smile=0.0036,
                  lips=0xB4544C if woman else 0xA8644F, eye=(1.40 if woman else 1.18) + 0.05 * own[3] + 0.22 * young - 0.08 * old, eyeshadow=0.25 + 0.3 * old,
                  crease=max(look.get("crease", 0.0), 0.28 * old))
    broad = look["belly"] if not young else 0.3
    h.head(m, face, wide=(0.965 if woman else 1.0) + 0.045 * broad + 0.020 * own[0], jaw=(0.875 if woman else 1.0) + 0.09 * broad + 0.040 * own[1] - 0.05 * young,
           nose=(0.78 if woman else 1.0) + 0.13 * own[2] - 0.30 * young + 0.12 * old, soft=1.0 if woman or young else 0.3 + 0.5 * broad, deep=0.8 if woman or young else 1.0)


def hands(m, s, look):
    paint = pt.leather(look["gloves"], seed=107, worn=0.35) if look.get("gloves") else pt.skin(look["skin"])
    for side, open_ in (("_l", 0.55), ("_r", 0.22)):  # The right one can hold a tool.
        h.hand(m, s, paint, side, open_=open_)


def arms(m, s, look, dress):
    cloth = shirt_paint(look, 110, (13, 9, 13))
    sleeves = look["sleeves"]
    k = (0.92 if dress else 1.0) * (1 + 0.6 * (look.get("broad", 1.0) - 1))
    top = [(-0.30, 0.010, 0.020), (-0.22, 0.028, 0.042), (-0.10, 0.042, 0.056), (0.05, 0.053, 0.064), (0.20, 0.061, 0.069)]
    if caped(look):  # Slim where the cape covers it.
        top = [(t, a * f, b * f) for (t, a, b), f in zip(top, (0.55, 0.55, 0.60, 0.70, 0.82))]
    top = [(t, a * k, b * k) for t, a, b in top]
    if sleeves == "short":
        rings = top + [(0.38, 0.068 * k, 0.072 * k), (0.50, 0.071 * k, 0.074 * k), (0.51, 0.060 * k, 0.062 * k)]
        bare = [(0.40, 0.054 * k, 0.057 * k), (0.62, 0.056 * k, 0.058 * k), (0.86, 0.050 * k, 0.051 * k), (1.0, 0.048 * k, 0.049 * k), (1.18, 0.050 * k, 0.053 * k),
                (1.45, 0.045 * k, 0.047 * k), (1.80, 0.035, 0.037), (2.03, 0.031, 0.035)]
    elif sleeves == "rolled":
        puff = 1.10 if dress else 1.0
        rings = top + [(0.42, 0.066 * k * puff, 0.069 * k * puff), (0.72, 0.062 * k * puff, 0.064 * k * puff), (0.98, 0.056 * k, 0.058 * k), (1.10, 0.056 * k, 0.058 * k),
                       (1.12, 0.064 * k, 0.066 * k), (1.24, 0.063 * k, 0.065 * k), (1.26, 0.050 * k, 0.052 * k)]
        bare = [(1.16, 0.047 * k, 0.049 * k), (1.40, 0.045 * k, 0.047 * k), (1.80, 0.035, 0.037), (2.03, 0.031, 0.035)]
    elif sleeves == "wide":
        rings = top + [(0.42, 0.064, 0.067), (0.72, 0.062, 0.066), (1.0, 0.063, 0.068), (1.25, 0.069, 0.077), (1.55, 0.080, 0.094), (1.82, 0.090, 0.112), (1.84, 0.084, 0.106), (1.60, 0.050, 0.056)]
        bare = [(1.40, 0.040, 0.042), (1.80, 0.034, 0.036), (2.02, 0.029, 0.033)]
    else:
        rings = top + [(0.42, 0.062 * k, 0.065 * k), (0.72, 0.057 * k, 0.059 * k), (1.0, 0.053 * k, 0.055 * k), (1.25, 0.052 * k, 0.054 * k), (1.60, 0.046, 0.048),
                       (1.78, 0.042, 0.045), (1.80, 0.048, 0.051), (1.93, 0.048, 0.051), (1.95, 0.034, 0.037)]
        bare = None
    trim = {"long": 0.034, "wide": 0.050}.get(sleeves)
    colors = look.get("coat") or look.get("hem") or look.get("fur")
    if trim and colors and look.get("shirt") != "mail":
        cloth = layers(cloth, pt.band(colors, 0.095 if sleeves == "wide" else 0.018, (0.095 if sleeves == "wide" else 0.018) + trim * 0.6, from_end=True))
    h.arm_tube(m, "sleeve", s, rings, cloth, caps=(True, False))
    skin = pt.skin(look["skin"]) if not look.get("gloves") else pt.leather(look["gloves"], seed=107)
    if bare:
        h.arm_tube(m, "forearm", s, bare, skin, caps=(False, False))
    m.ball("wrist", tuple(s.at["wrist_l"]), (0.0285, 0.028, 0.0325), skin, "wrist_", n=10, rows=6, mirror=True)
    for part in m.parts:
        if part.name.startswith(("wrist", "palm", "forearm")):
            part.lightest = 0.72
        elif part.name.startswith("sleeve"):
            part.lightest = 0.62


# --- clothes over it ------------------------------------------------------------------------

def around(at_trunk, rows, square=2.35):
    """Level rings a little outside of the trunk: rows of (height, distance)."""
    rings = []
    for y, e in rows:
        right, front, back = (at_trunk(a, y, e) for a in (90, 0, 180))
        rings.append((0, y, 0, right[0], front[2], -back[2], square))
    return rings


def vest(m, at_trunk, look):
    """Open in front, down over the hips."""
    under = rgb(look["shirt"])

    def open_(s, c):
        x, y, front = abs(s.p[..., 0]), s.p[..., 1], s.p[..., 2] > 0
        gap = 0.022 + 0.10 * np.clip(y - 1.12, 0, 1)
        c = pt.shade(c, 1 - 0.45 * np.exp(-((x - gap) / 0.004) ** 2) * front)
        shirt = pt.smooth(gap, gap - 0.002, x) * front
        s.turn(shirt, rough=pt.MATTE, h=pt.weave(s))
        s.h = s.h - 0.0030 * shirt
        return pt.mix(c, pt.shade(s.base(under), 0.80 + 0.3 * pt.cloud(s.p, 12, 111)), shirt)
    m.tube("vest", around(at_trunk, ((1.030, 0.002), (1.036, 0.013), (1.120, 0.011), (1.220, 0.011), (1.310, 0.011), (1.362, 0.012), (1.370, 0.002))),
           layers(pt.leather(look["vest"], seed=112, worn=0.4), pt.stitches(0.014), pt.stitches(0.014, from_end=True), open_), h.TORSO, n=20, level=True, caps=(False, False))
    shoulder_strap(m, at_trunk, pt.leather(look["vest"], seed=113, worn=0.4), 0.108, 0.062, (1.355, 1.355))


def shoulder_strap(m, at_trunk, paint, x0, wide, low=(1.330, 1.330), out=0.014):
    """Lies on the body from one height in front over the shoulder to another behind."""
    ys = np.linspace(1.30, 1.478, 60)
    widest = np.array([at_trunk(90, y, out)[0] for y in ys])

    def strap(u, v):
        x = x0 + wide * (u - 0.5) - 0.010 * math.sin(math.pi * v)
        top = float(np.interp(-x, -widest[np.argmax(widest):], ys[np.argmax(widest):])) - 0.0005
        k = 1 - abs(2 * v - 1)
        start = low[0] if v < 0.5 else low[1]
        y = start + (top - start) * math.sin(k * math.pi / 2)
        a, b = (0.0, 90.0) if v <= 0.5 else (180.0, 90.0)
        for _ in range(24):
            middle = (a + b) / 2
            if at_trunk(middle, y, out)[0] < x:
                a = middle
            else:
                b = middle
        p = at_trunk(a, y, out)
        return (x, y + 0.004 * math.sin(math.pi * u), p[2])
    m.sheet("strap", strap, 2, 13, 0.012, paint, h.TORSO, mirror=True, around=(x0, 1.36, 0), back_too=False)


def bodice(m, at_trunk, look):
    m.tube("bodice", around(at_trunk, ((1.045, 0.002), (1.050, 0.012), (1.110, 0.009), (1.170, 0.010), (1.230, 0.010), (1.268, 0.012), (1.278, 0.002)), 2.2),
           layers(pt.cloth(look["bodice"], folds=0.35, seed=114), merchant.laces, pt.stitches(0.016), pt.stitches(0.016, from_end=True)),
           h.TORSO, n=20, level=True, caps=(False, False))
    shoulder_strap(m, at_trunk, pt.cloth(look["bodice"], folds=0.3, seed=115), 0.098, 0.036, (1.262, 1.262), out=0.011)


def panel(at_trunk, at_skirt, top, low, wide_top, wide_low, out=0.016, facing=0, waist=1.03):
    """A cloth in front (or behind, facing=180) that follows chest and skirt.
    Widths are half angles in degrees at the waist and below it."""
    def at(u, v):
        y = top + (low - top) * v
        a = (u - 0.5) * 2
        wide = float(np.interp(y, [low, waist, top], [wide_low, (wide_top + wide_low) / 2, wide_top]))
        p, q = at_trunk(facing + a * wide, max(y, 0.95), out), at_skirt(facing + a * wide, min(y, 1.06), out + 0.004)
        k = float(smooth(waist + 0.05, waist - 0.05, y))
        r = p * (1 - k) + q * k
        # Whichever stands out further carries it.
        far = max(abs(p[2]) if y > 0.95 else 0.0, abs(q[2]) if y < 1.06 else 0.0) if abs(a) < 0.99 else abs(r[2])
        r[2] = math.copysign(max(abs(r[2]), far), r[2])
        r[1] = y - 0.020 * a * a * float(smooth(0.5, 1, v))
        return r
    return at


def apron(m, at_trunk, at_skirt, look):
    kind, color, *rest = look["apron"]
    leather = kind == "bib" and rgb(color).sum() < 1.9 or kind == "waist" and rgb(color).sum() < 1.6
    trim = rest[0] if rest else None
    paint = pt.leather(color, seed=116, worn=0.55) if leather else pt.cloth(color, folds=0.5, seed=117, dirt=0.15)
    more = [pt.border(trim, 0.012)] if trim else [pt.stitches(0.014, axis="x"), pt.stitches(0.014, axis="x", from_end=True), pt.stitches(0.014, from_end=True)]
    if look.get("soot"):
        more.append(lambda s, c: pt.shade(c, 1 - 0.35 * pt.smooth(0.45, 0.8, pt.cloud(s.p, 9, 118))))
    if kind == "bib":
        m.sheet("apron", panel(at_trunk, at_skirt, 1.350, 0.47, 34, 46), 9, 14, 0.010, layers(paint, *more, pocket), h.SKIRT, detail=0.95)
        shoulder_strap(m, at_trunk, paint, 0.074, 0.030, (1.335, 1.10), out=0.016)
    elif kind == "waist":
        m.sheet("apron", panel(at_trunk, at_skirt, 1.030, 0.50, 58, 50, waist=1.02), 9, 9, 0.010, layers(paint, *more, pocket), h.SKIRT, detail=0.95)
    else:
        low = max(0.36, look.get("low", 0) + 0.09)

        def at(u, v):
            y = 1.070 + (low - 1.070) * v
            a = (u - 0.5) * 2
            p = at_skirt(a * (37 + 5 * float(smooth(0, 0.5, v))), y - 0.030 * a * a * v, 0.018 + 0.002 * float(smooth(0.1, 1, v)))
            return p + np.array([0, 0, 0.006 * math.sin(a * 6) * v])
        m.sheet("apron", at, 9, 9, 0.008, layers(paint, *more, pocket), h.SKIRT, detail=0.95)


def pocket(s, c):
    x, y = s.p[..., 0], s.p[..., 1]
    d = np.maximum(abs(x) / 0.075, abs(y - 0.80) / 0.055)
    pt.sewn_on(s, d, 0.065)
    c = pt.shade(c, 1 - 0.30 * np.exp(-((d - 1.0) / 0.035) ** 2) + 0.05 * (d < 1))
    return pt.shade(c, 1 - 0.18 * (d < 0.97) * pt.smooth(0.836, 0.852, y))


def tabard(m, at_trunk, at_skirt, color, sign):
    """The town's colours, front and back: a bridge over waves."""
    def arms_(s, c):
        x, y = abs(s.p[..., 0]), s.p[..., 1]
        r = np.hypot(x, y - 1.165)
        on = pt.smooth(0.062, 0.060, r) * pt.smooth(0.036, 0.038, r) * (y > 1.165)
        on = np.maximum(on, (abs(y - 1.236) < 0.009) * (x < 0.080))
        for k in (1.135, 1.105):
            on = np.maximum(on, (abs(y - k - 0.006 * np.sin(s.p[..., 0] * 2 * np.pi / 0.040)) < 0.006) * (x < 0.070))
        pt.ribbon(s, on, s.y)
        return pt.mix(c, pt.shade(s.base(sign), 0.95 + 0.2 * (pt.cloud(s.p, 30, 119) - 0.5)), on * 0.95)
    paint = layers(pt.cloth(color, folds=0.6, fold_scale=(18, 2, 18), seed=120), pt.border(sign, 0.014), arms_)
    for facing in (0, 180):
        m.sheet("tabard", panel(at_trunk, at_skirt, 1.375, 0.56, 42, 52, out=0.014, facing=facing), 9, 13, 0.009, paint, h.SKIRT, detail=0.95)
    shoulder_strap(m, at_trunk, pt.cloth(color, folds=0.4, seed=121), 0.100, 0.076, (1.360, 1.360), out=0.015)


def waist(m, at_trunk, at_skirt, look):
    body_ = at_trunk

    def at_trunk(a, y, out=0.0):  # Whatever stands out further, body or skirt.
        p, q = body_(a, y, out), at_skirt(a, y, out)
        return max((p, q), key=lambda r: r[0] ** 2 + r[2] ** 2) if y < 1.085 else p
    over = 0.012 if look.get("apron") or look.get("tabard") else 0.0
    if look.get("band"):  # Strings of an apron.
        m.tube("band", around(at_trunk, ((1.024, 0.002), (1.028, 0.022), (1.044, 0.024), (1.060, 0.020), (1.064, 0.002))), pt.cloth(look["band"], folds=0.8, fold_scale=(8, 40, 8), seed=156), h.TORSO, n=20, level=True, caps=(False, False))
    if look.get("belt"):
        dark = pt.leather(look["belt"], seed=122, worn=0.5)
        m.tube("belt", around(at_trunk, ((1.016, 0.002), (1.020, 0.013 + over), (1.044, 0.015 + over), (1.066, 0.011 + over), (1.070, 0.001))), dark, h.TORSO, n=20, level=True, caps=(False, False))
        front = at_trunk(0, 1.043, 0.019 + over)
        m.block("buckle", (0, 1.043, front[2]), (0.056, 0.050, 0.014), pt.metal(GOLD, seed=123), h.TORSO, bevel=0.5)
    for key, tone in (("sash", 1.0), ("rope", 1.0)):
        if look.get(key):
            fat = 0.024 if key == "sash" else 0.016
            low, high = (1.005, 1.075) if key == "sash" else (1.035, 1.063)
            paint = pt.cloth(look[key], folds=1.0, fold_scale=(8, 40, 8), seed=124) if key == "sash" else twisted(look[key])
            mid = (low + high) / 2
            m.tube(key, around(at_trunk, ((low, 0.002), (low + 0.005, fat * 0.8), (mid, fat), (high - 0.005, fat * 0.8), (high, 0.002))), paint, h.TORSO, n=20, level=True, caps=(False, False))
            long = 0.26 if key == "sash" else 0.40
            for i, x in enumerate((0.085, 0.112)):
                width = 0.045 if key == "sash" else 0.020
                m.sheet(f"tail{i}", lambda u, v, x=x, i=i: (x + (u - 0.5) * width, 1.045 - (long - 0.05 * i) * v, at_trunk(30, 1.045, 0.028)[2] + 0.050 * v + 0.014 * i),
                        2, 5, 0.008, paint, h.SKIRT)


def twisted(color):
    def paint(s):
        strand = np.sin((s.x + s.y * 1.2) * 2 * np.pi / 0.020)
        s.feel(0.0016 * strand, 0.88)
        return pt.shade(s.base(color), 0.92 + 0.22 * strand)
    return paint


def neck(m, at_trunk, look):
    if look.get("scarf"):
        fold = lambda p, a, t: p + np.array([0, 0.006 * math.sin(3 * a + 1.0), 0]) * (0.3 + math.sin(math.pi * t))
        weight = lambda k, p: {"neck": 0.35, "chest": 0.65} if p[1] > 1.455 else {"chest": 1.0}
        paint = pt.cloth(look["scarf"], folds=0.9, fold_scale=(8, 34, 8), seed=125)
        m.tube("scarf", h.full([(0, 1.412, -0.004, 0.110, 0.104, 0.106), (0, 1.425, -0.004, 0.120, 0.116, 0.114), (0, 1.452, -0.006, 0.104, 0.106, 0.102),
                                (0, 1.480, -0.010, 0.086, 0.090, 0.088), (0, 1.494, -0.012, 0.072, 0.072, 0.076), (0, 1.490, -0.012, 0.060, 0.060, 0.064), (0, 1.465, -0.012, 0.052, 0.050, 0.056)]),
               paint, weight, n=16, level=True, shape=fold, caps=(False, False))
        m.ball("knot", (0, 1.418, 0.116), (0.024, 0.020, 0.018), paint, "chest", n=8, rows=5)
        for k in (1, -1):
            m.sheet("end", lambda u, v, k=k: (k * (0.010 + 0.026 * v) + (u - 0.5) * (0.020 + 0.036 * v), 1.412 - 0.075 * v, 0.124 + 0.012 * v), 2, 3, 0.006, paint, "chest")
    if look.get("collar"):
        m.tube("collar", h.full([(0, 1.436, -0.010, 0.092, 0.082, 0.090), (0, 1.450, -0.010, 0.078, 0.074, 0.080), (0, 1.486, -0.012, 0.068, 0.068, 0.074), (0, 1.488, -0.012, 0.058, 0.058, 0.062)]),
               pt.cloth(look["collar"], folds=0.2, seed=126), lambda k, p: {"neck": 0.5, "chest": 0.5}, n=16, level=True, caps=(False, False))
    if look.get("shawl"):
        merchant.shawl(m, at_trunk, *look["shawl"])
        m.parts[[p.name for p in m.parts].index("shawl")].lightest = 0.55
    if look.get("cowl") or look.get("hood") or look.get("fur"):
        shoulders(m, look)


def shoulders(m, look):
    """A cape over the shoulders with the hood (up or thrown back), or a fur collar."""
    fur = look.get("fur")
    color = fur or look.get("cowl") or look["hood"][0]
    paint = pt.hair(color, strands=130) if fur else layers(pt.cloth(color, folds=0.8, fold_scale=(12, 5, 12), seed=127), pt.band(int_shade(color, 0.7), 0.012, 0.026, from_end=True))

    def shape(p, a, t):
        low = float(smooth(1.42, 1.28, p[1]))
        k = 1 + 0.022 * math.sin(6 * a + 0.7) * low
        return np.array([p[0] * k, p[1] - 0.030 * low * math.cos(a) ** 2 * (not fur), p[2] * k])
    if fur:
        rings = [(0, 1.500, -0.012, 0.080, 0.074, 0.084), (0, 1.508, -0.010, 0.106, 0.098, 0.108), (0, 1.490, -0.006, 0.150, 0.124, 0.134, 2.1), (0, 1.468, -0.004, 0.218, 0.142, 0.152, 2.2),
                 (0, 1.420, -0.003, 0.266, 0.156, 0.164, 2.3), (0, 1.372, -0.003, 0.280, 0.164, 0.170, 2.3), (0, 1.366, -0.003, 0.266, 0.152, 0.158, 2.3)]
    else:
        rings = [(0, 1.505, 0.000, 0.080, 0.080, 0.088), (0, 1.520, 0.000, 0.104, 0.112, 0.112), (0, 1.500, 0.000, 0.146, 0.132, 0.140, 2.1), (0, 1.478, -0.002, 0.224, 0.142, 0.154, 2.2),
                 (0, 1.432, -0.003, 0.288, 0.156, 0.168, 2.25), (0, 1.350, -0.003, 0.312, 0.170, 0.182, 2.3), (0, 1.290, -0.003, 0.320, 0.176, 0.188, 2.3), (0, 1.286, -0.003, 0.310, 0.166, 0.178, 2.3),
                 (0, 1.350, -0.003, 0.284, 0.156, 0.168, 2.3)]
    m.tube("cowl", h.full(rings), paint, lambda k, p: k.cowl(p, 0.10 + 0.78 * float(smooth(0.10, -0.08, p[2]))), n=24, level=True, shape=shape, caps=(False, False))
    m.parts[-1].lightest = 0.45
    if look.get("cowl"):
        # The hood lies on the back.
        m.tube("hood", h.full([(0, 1.545, -0.100, 0.055, 0.020, 0.022), (0, 1.550, -0.120, 0.104, 0.046, 0.052), (0, 1.505, -0.150, 0.116, 0.050, 0.060), (0, 1.440, -0.172, 0.082, 0.040, 0.046),
                               (0, 1.375, -0.182, 0.034, 0.020, 0.024), (0, 1.350, -0.184, 0.004, 0.004, 0.004)]),
               pt.cloth(color, folds=1.0, fold_scale=(14, 14, 14), seed=128), "chest", n=14, level=True)


def int_shade(color, k):
    r, g, b = (int(max(0, min(255, (color >> s & 255) * k))) for s in (16, 8, 0))
    return r << 16 | g << 8 | b


def extras(m, at_trunk, at_skirt, look):
    gold = pt.metal(GOLD, seed=129)
    if look.get("cross"):
        z = at_trunk(0, 1.23, 0.012)[2]
        wood = pt.metal(0xC29A4A, seed=130)
        m.block("cross", (0, 1.220, z), (0.018, 0.090, 0.012), wood, h.TORSO, bevel=0.4)
        m.block("bar", (0, 1.236, z), (0.056, 0.018, 0.012), wood, h.TORSO, bevel=0.4)
        cord = lambda u, v: at_trunk((v - 0.5) * 2 * 40, 1.265 + 0.155 * abs(v - 0.5) * 2, 0.007) + np.array([0, 0.008 * (u - 0.5), 0])
        m.sheet("cord", cord, 1, 12, 0.005, pt.leather(BLACK, seed=131), h.TORSO, back_too=False)
    if look.get("satchel"):
        p = at_trunk(-90, 0.985, 0.075)
        leather, dark = pt.leather(LEATHER, seed=132, worn=0.6), pt.leather(DARK, seed=133)
        m.block("satchel", (p[0], 0.885, 0.015), (0.070, 0.170, 0.210), layers(leather, pt.stitches(0.03)), "hips", bevel=0.45)
        m.block("flap", (p[0] - 0.004, 0.925, 0.015), (0.078, 0.095, 0.220), layers(dark, pt.stitches(0.016)), "hips", bevel=0.4)

        def loop(u, v):
            a = 360 * v
            y = 1.215 - 0.215 * math.cos(math.radians(a - 100)) * 0.95 + 0.030 * (u - 0.5)
            return at_trunk(a, float(np.clip(y, 0.98, 1.43)), 0.026)
        m.sheet("strap", loop, 1, 24, 0.008, dark, h.TORSO, around=(0, 1.2, 0), back_too=False)
        if look["wear"] == "dress":  # Herbs look out of it.
            for i, (x, z) in enumerate(((0.0, -0.05), (0.02, 0.01), (-0.015, 0.06), (0.01, 0.09))):
                h.lock(m, f"herb{i}", [(p[0] + x, 0.955, z), (p[0] + x * 1.6, 1.000, z * 1.15), (p[0] + x * 2.4, 1.050, z * 1.4)], 0.018, 0.010, pt.cloth((0x669345, 0x7F9E55, 0x8E6FA0, 0x4F7A38)[i], seed=134 + i), "hips",
                       front=(0, 0, 1))
    if look.get("keys"):
        p = at_skirt(52, 0.95, 0.034)
        m.tube("ring", [(p[0], 0.985 + 0.030 * math.cos(a), p[2] + 0.030 * math.sin(a), 0.005, 0.005) for a in np.linspace(0, 2 * math.pi, 9)], pt.metal(IRON, seed=138), "hips", n=5, front=(1, 0, 0))
        for i, z in enumerate((-0.022, 0.0, 0.022)):
            m.block(f"key{i}", (p[0] + 0.004 * i, 0.905, p[2] + z), (0.010, 0.100 - 0.012 * i, 0.012), gold if i == 1 else pt.metal(IRON, seed=139), "hips", turned=(z * 500, 0, 0), bevel=0.3)
    if look.get("sword"):
        m.block("sheath", (0.232, 0.790, -0.066), (0.026, 0.500, 0.052), layers(pt.leather(DARK, seed=140, worn=0.5), pt.band(GOLD, 0.0, 0.03), pt.band(GOLD, 0.0, 0.04, from_end=True)), "hips", turned=(16, 0, 4), bevel=0.5)
        o = np.array([0.232, 0.760, -0.075]) + rot(16, 0, 4) @ np.array([0, 0.292, 0])
        up = rot(16, 0, 4)
        m.block("guard", o, (0.026, 0.020, 0.150), gold, "hips", turned=(16, 0, 4), bevel=0.4)
        m.block("grip", o + up @ np.array([0, 0.060, 0]), (0.026, 0.105, 0.028), pt.leather(LEATHER, seed=141), "hips", turned=(16, 0, 4), bevel=0.4)
        m.ball("pommel", o + up @ np.array([0, 0.122, 0]), (0.018, 0.018, 0.018), gold, "hips", n=8, rows=5)
    if look.get("lantern"):
        x, y, z = 0.262, 0.830, 0.030
        iron = pt.metal(0x4A4C52, seed=142)
        for dy, size in ((-0.066, 0.092), (0.062, 0.092)):
            m.block("frame", (x, y + dy, z), (size, 0.018, size), iron, "hips", bevel=0.4)
        for i, (a, b) in enumerate(((1, 1), (1, -1), (-1, 1), (-1, -1))):
            m.block(f"post{i}", (x + a * 0.036, y, z + b * 0.036), (0.012, 0.120, 0.012), iron, "hips", n=4, detail=0.5)
        m.tube("roof", h.full([(x, y + 0.070, z, 0.048, 0.048, 0.048, 3.0), (x, y + 0.105, z, 0.022, 0.022, 0.022, 3.0), (x, y + 0.112, z, 0.012, 0.012)]), iron, "hips", n=8, level=True)
        m.block("light", (x, y - 0.004, z), (0.058, 0.112, 0.058), lambda s: s.base(0xFFC060), "hips", n=4, detail=0.3)
        m.parts[-1].glow = True
        m.tube("handle", [(x, y + 0.108 + 0.052 * math.sin(a), z + 0.034 * math.cos(a), 0.005, 0.005) for a in np.linspace(0, math.pi, 7)], iron, "hips", n=5, front=(1, 0, 0))
        m.block("hook", (x - 0.040, y + 0.180, z), (0.100, 0.020, 0.024), pt.leather(BLACK, seed=143), "hips", bevel=0.4)


# --- hair, beards, hats ------------------------------------------------------------------------

def skull(m):
    """function(angle, height) -> half width and depth of the bare head."""
    grid = m.head_grid[:-1]
    heights = grid[:, 0, 1]
    half, ahead, behind = abs(grid).max(1)[:, 0], grid[:, :, 2].max(1), -grid[:, :, 2].min(1)
    ahead = np.where(heights > 1.60, np.interp(heights, [1.60, 1.69, 1.735, 1.76, 1.778, 1.789], [0.10, 0.105, 0.103, 0.088, 0.064, 0.034]), ahead)
    return lambda y: tuple(float(np.interp(y, heights, k)) for k in (half, ahead, behind))


def dome(m, name, paint, back, side, front, out=0.012, top=1.826, waves=0.003, n=26, high=1.7925, full=0.010, part=0.0, thick=0.010):
    """A cover of the head down to three heights: nape, over the ears, brow."""
    at_skull = skull(m)

    def at(u, v):
        a = (0.5 - u) * 2 * math.pi
        f = 0.5 + 0.5 * math.cos(a)
        low = back + (side - back) * float(smooth(0.12, 0.45, f)) + (front - side) * float(smooth(0.55, 0.86, f)) + part * math.exp(-((a / 0.28) ** 2))
        t = (1 - v) ** 0.75
        y = low + (high - low) * math.sin(t * math.pi / 2)
        rx, zf, zb = at_skull(y)
        if t > 0.999:
            return (0, top, -0.010)
        e = out + full * math.sin(t * math.pi) + waves * math.sin(a * 9 + 6 * t)
        s, c = math.sin(a), math.cos(a)
        return ((rx + e) * s, y + (top - high) * t, ((zf if c > 0 else zb) + e) * c - 0.002)
    return m.sheet(name, at, n, 7, thick, paint, "head", around=(0, 1.66, 0), back_too=False)


def hair(m, look):
    kind, color = look["hair"]
    kind_of_hat = look["hat"][0] if look.get("hat") else None
    covered = kind_of_hat in ("scarf", "coif", "bandana", "veil")
    paint = pt.hair(color, strands=160)
    if kind == "thick" and not look.get("hat"):
        player.haircut(m, color, crown=0.016)
    elif kind in ("short", "thick"):
        flat = kind_of_hat == "bandana"  # Nothing may come through the cloth.
        dome(m, "hair", paint, 1.530, 1.625, 1.735, out=0.009, top=1.800 if flat else 1.826, full=0.004 if flat else 0.010)
        if not covered and kind_of_hat not in ("knit", "baker", "beret"):
            for i, x in enumerate((-0.060, -0.022, 0.018, 0.058)):
                z = 0.108 * math.sqrt(1 - (x / 0.14) ** 2)
                h.lock(m, f"fringe{i}", [(x * 0.8, 1.778, z * 0.75), (x, 1.758, z), (x * 1.15 + 0.008, 1.722, z + 0.008)], 0.024, 0.010, paint)
    elif kind == "long":
        dome(m, "hair", paint, 1.500, 1.590, 1.735, out=0.013)
        for i, x in enumerate((-0.080, -0.042, 0.0, 0.042, 0.080)):
            z = -0.118 * math.sqrt(1 - (x / 0.118) ** 2)
            h.lock(m, f"nape{i}", [(x, 1.640, z - 0.010), (x * 1.08, 1.570, z - 0.020), (x * 1.12, 1.510, z - 0.018), (x * 1.18, 1.455 + 0.014 * (i % 2), z - 0.030)], 0.032, 0.014, paint)
        h.lock(m, "side", [(0.100, 1.720, 0.030), (0.114, 1.660, 0.018), (0.114, 1.590, 0.006), (0.106, 1.520, -0.004)], 0.026, 0.013, paint, mirror=True)
    elif kind in ("bald", "tonsure"):
        at_skull = skull(m)
        top = 1.700 if kind == "bald" else 1.752
        reach = math.radians(112 if kind == "bald" else 180)

        def ring(u, v):
            a = math.pi + (0.5 - u) * 2 * reach
            f = 0.5 + 0.5 * math.cos(a)
            low = 1.545 + 0.070 * float(smooth(0.12, 0.45, f)) + 0.095 * float(smooth(0.55, 0.88, f))
            y = top + (low - top) * v
            rx, zf, zb = at_skull(y)
            e = 0.002 + 0.013 * math.sin(math.pi * min(1.0, 0.12 + 0.80 * v)) + 0.003 * math.sin(a * 11)
            s, c = math.sin(a), math.cos(a)
            return ((rx + e) * s, y, ((zf if c > 0 else zb) + e) * c - 0.002)
        m.sheet("hair", ring, 24, 5, 0.008, paint, "head", around=(0, 1.66, 0), back_too=False)
    else:
        merchant.hairdo(m, color, ribbon=look.get("hem", 0xB5604A), bun=kind == "bun" and not covered and not look.get("hood"), lift=0.014 if look.get("hat") or look.get("hood") else 0.040)
        if kind == "braid":
            for k in range(7):
                t = k / 6
                z = -0.128 - 0.055 * math.sin(math.pi * min(1, t * 1.2)) - 0.012 * (look["wear"] == "dress")
                m.ball(f"braid{k}", (0.010 * (-1) ** k, 1.590 - 0.052 * k, z), (0.032 - 0.0022 * k, 0.034, 0.027 - 0.001 * k), paint, "head" if k < 2 else {"neck": 0.4, "chest": 0.6} if k < 3 else "chest",
                       n=8, rows=5, turned=(0, 0, 24 * (-1) ** k))
            h.lock(m, "tuft", [(0, 1.250, -0.170), (0, 1.215, -0.172), (0.004, 1.180, -0.170)], 0.022, 0.016, paint, "chest")
        elif kind == "tails":
            for k in range(4):
                m.ball(f"tail{k}", (0.118 + 0.012 * math.sin(k * 1.1), 1.620 - 0.044 * k, -0.052 - 0.006 * k), (0.027 - 0.002 * k, 0.029, 0.026 - 0.002 * k), paint, "head", n=8, rows=5, mirror=True)
            m.ball("bow", (0.121, 1.648, -0.050), (0.030, 0.014, 0.030), pt.cloth(0xB5402F, seed=144), "head", n=8, rows=4, mirror=True)
        elif kind == "curls":
            h.lock(m, "lock", [(0.098, 1.690, 0.060), (0.112, 1.610, 0.070), (0.108, 1.530, 0.095), (0.116, 1.440, 0.140), (0.108, 1.370, 0.158)], 0.026, 0.016, paint, lambda k, p: k.head(p), mirror=True)


def beard(m, look):
    if not look.get("beard"):
        return
    kind, length = look["beard"]
    color = look["hair"][1]
    paint = pt.hair(color, strands=190)
    at_skull = skull(m)
    if kind in ("full", "short", "goatee"):
        reach = math.radians(100 if kind != "goatee" else 34)

        def at(u, v):
            a = (u - 0.5) * 2 * reach
            side = min(1.0, abs(a) / math.radians(100))
            top = 1.573 + 0.075 * float(smooth(0.18, 0.95, side))
            low = 1.522 - length * (1 - float(smooth(0.05, 0.62, side))) + 0.075 * float(smooth(0.45, 1.0, side))
            y = top + (low - top) * v
            on = max(y, 1.540)
            rx, zf, _ = at_skull(on)
            down = max(0.0, 1.540 - y) / max(length + 0.018, 0.02)
            e = 0.003 + (0.016 if kind == "full" else 0.009) * math.sin(math.pi * min(1.0, 0.10 + 0.85 * v)) + 0.002 * math.sin(a * 13 + v * 5)
            k = 1 - 0.55 * down
            s, c = math.sin(a), math.cos(a)
            return ((rx + e) * s * k, y, (min(zf, 0.107) + e) * c * (1 - 0.18 * down) - 0.004 * down)
        m.sheet("beard", at, 16 if kind != "goatee" else 8, 6, 0.012, paint, "head", around=(0, 1.58, 0), back_too=True, detail=1.2)
    if kind in ("moustache", "full", "goatee"):
        big = 1.25 if kind == "moustache" else 0.9
        h.lock(m, "moustache", [(0.003, 1.604, 0.113), (0.022, 1.602, 0.113), (0.042, 1.592, 0.103), (0.056, 1.590 if kind == "moustache" else 1.578, 0.092)], 0.010 * big, 0.0085 * big, paint, mirror=True, front=(0, 0, 1))


def hat(m, look):
    if look.get("hood"):
        bandit.hood(m, None, *look["hood"])
    if not look.get("hat"):
        return
    kind, color, *rest = look["hat"]
    cloth = pt.cloth(color, folds=0.6, fold_scale=(14, 10, 14), seed=145)
    if kind in ("beret", "plume", "baker"):
        if kind == "baker":
            foot = np.array([0.0, 1.745, -0.010])

            def puffy(p, a, t):
                k = 1 + 0.035 * math.sin(8 * a) * float(smooth(1.785, 1.815, p[1]))
                return np.array([p[0] * k, p[1], (p[2] - foot[2]) * k + foot[2]])
            m.tube("cap", h.full([(0, 1.735, -0.010, 0.100, 0.108, 0.116), (0, 1.730, -0.010, 0.120, 0.128, 0.137), (0, 1.780, -0.010, 0.119, 0.127, 0.135), (0, 1.788, -0.010, 0.112, 0.118, 0.126),
                                  (0, 1.812, -0.014, 0.148, 0.150, 0.160), (0, 1.842, -0.018, 0.150, 0.152, 0.164), (0, 1.868, -0.022, 0.112, 0.114, 0.124), (0, 1.878, -0.024, 0.040, 0.040, 0.044)]),
                   cloth, "head", n=24, level=True, shape=puffy, caps=(False, True))
        else:
            merchant.cap(m, pt.metal(GOLD, seed=146), color, rest[0], feathered=kind == "plume")
    elif kind in ("straw", "felt", "veil"):
        straw = kind != "felt"
        wide = {"straw": 0.262, "veil": 0.250, "felt": 0.222}[kind]
        tilt = rot(-5, 0, 0)

        def shape(p, a, t):
            q = p - (0, 1.75, 0)
            r = math.hypot(q[0], q[2])
            edge = float(smooth(0.13, wide, r))
            if straw:
                q[1] += edge * (0.012 * math.sin(3 * a + 1) - 0.030)
            else:
                q[1] += edge * (0.075 * math.sin(a) ** 2 - 0.010)   # Turned up at the sides.
                q[0] *= 1 - 0.14 * edge
            return tilt @ q + (0, 1.75, 0)

        def plaits(s):
            plait = np.sin(np.hypot(s.p[..., 0], s.p[..., 2]) * 2 * np.pi / 0.016 + s.p[..., 1] * 380)
            # The straws of each plait slant across it.
            s.feel(0.0011 * plait + 0.0004 * np.sin((s.x + s.y) * 2 * np.pi / max(0.009, 4 * s.texel)), 0.70)
            return pt.shade(s.base(color), 0.90 + 0.16 * plait + 0.22 * (pt.cloud(s.p, 45, 147, 2) - 0.5))
        crown = [(0.119, 1.752), (0.117, 1.800), (0.104, 1.845), (0.066, 1.868), (0.020, 1.873)] if straw else [(0.119, 1.752), (0.114, 1.815), (0.104, 1.862), (0.070, 1.880), (0.020, 1.874)]
        rings = [(0, 1.744, -0.008, 0.108, 0.114, 0.122), (0, 1.742, -0.008, wide, wide, wide + 0.006), (0, 1.752, -0.008, wide, wide, wide + 0.006), (0, 1.754, -0.008, 0.190, 0.196, 0.202)]
        rings += [(0, y, -0.008, r, r + 0.006, r + 0.014) for r, y in crown]
        m.tube("hat", h.full(rings), plaits if straw else pt.cloth(color, folds=0.2, seed=148), "head", n=24, level=True, shape=shape, caps=(False, True))
        band = rest[0] if kind != "veil" else 0x7A4F30
        m.tube("hatband", h.full([(0, 1.756, -0.008, 0.112, 0.118, 0.126), (0, 1.757, -0.008, 0.1225, 0.1285, 0.1365), (0, 1.784, -0.008, 0.1215, 0.1275, 0.1355), (0, 1.785, -0.008, 0.112, 0.118, 0.126)]),
               pt.metal(band, seed=149) if band == GOLD else pt.cloth(band, folds=0.2, seed=149), "head", n=24, level=True, shape=lambda p, a, t: tilt @ (p - (0, 1.75, 0)) + (0, 1.75, 0), caps=(False, False))
        if kind == "veil":
            # A cloth from the brim to the shoulders, open before the face.
            def fall(u, v):
                a = math.pi + (0.5 - u) * 2 * math.radians(128)
                r = 0.185 + 0.045 * v + 0.007 * math.sin(a * 9) * (0.3 + v)
                return (math.sin(a) * r * 1.05, 1.742 - 0.300 * v, math.cos(a) * r - 0.010)
            m.sheet("veil", fall, 22, 5, 0.007, pt.cloth(rest[0], folds=0.7, fold_scale=(26, 4, 26), seed=150), lambda k, p: k.head(np.array([p[0], p[1] + 0.02, 0])), around=(0, 1.6, 0))
    elif kind == "knit":
        def ribs(s):
            rib = np.sin(s.u * 2 * np.pi * 44)
            s.feel(0.0018 * rib + 0.0004 * np.sin(s.y * 2 * np.pi / 0.011), pt.MATTE)
            return pt.shade(s.base(color), 0.94 + 0.13 * rib + 0.15 * (pt.cloud(s.p, 20, 151) - 0.5))
        m.tube("knit", h.full([(0, 1.722, -0.012, 0.098, 0.106, 0.114), (0, 1.718, -0.012, 0.120, 0.127, 0.138), (0, 1.735, -0.012, 0.124, 0.131, 0.142), (0, 1.756, -0.012, 0.120, 0.127, 0.138),
                               (0, 1.758, -0.012, 0.109, 0.117, 0.127), (0, 1.800, -0.016, 0.104, 0.108, 0.122), (0, 1.840, -0.026, 0.074, 0.070, 0.092), (0, 1.862, -0.040, 0.034, 0.030, 0.046)]),
               ribs, "head", n=20, level=True, caps=(False, True))
    elif kind in ("scarf", "bandana", "coif"):
        paint = pt.cloth(color, folds=0.7, fold_scale=(18, 14, 18), seed=152)
        low = {"scarf": (1.500, 1.600, 1.738), "bandana": (1.640, 1.690, 1.722), "coif": (1.525, 1.612, 1.742)}[kind]
        dome(m, "cloth", paint, *low, out=0.018, top=1.816, waves=0.002, full=0.010, thick=0.012)
        if kind != "coif":
            y = 1.560 if kind == "scarf" else 1.672
            m.ball("knot", (0, y, -0.142), (0.026, 0.020, 0.020), paint, "head", n=8, rows=5)
            for k in (1, -1):
                m.sheet("end", lambda u, v, k=k: (k * (0.012 + 0.045 * v) + (u - 0.5) * (0.024 + 0.030 * v), y - 0.100 * v, -0.146 - 0.030 * v), 2, 3, 0.006, paint, "head", around=(0, y, 0))
        else:
            # A frill along the edge, a soft bag behind.
            m.ball("bag", (0, 1.690, -0.105), (0.098, 0.092, 0.066), paint, "head", n=14, rows=8)
            m.sheet("frill", lambda u, v: frill(m, u, v), 28, 1, 0.006, pt.cloth(color, folds=0.3, seed=153), "head", around=(0, 1.66, -0.06))
    elif kind == "kettle":
        steel = pt.metal(color, seed=154, rust=0.10 if color != STEEL else 0.0)
        slope = rot(-4, 0, 0)
        m.tube("helmet", h.full([(0, 1.738, -0.006, 0.108, 0.114, 0.122), (0, 1.712, -0.006, 0.186, 0.196, 0.202), (0, 1.718, -0.006, 0.190, 0.200, 0.206), (0, 1.750, -0.006, 0.124, 0.130, 0.138),
                                 (0, 1.790, -0.008, 0.119, 0.125, 0.133), (0, 1.830, -0.010, 0.098, 0.102, 0.110), (0, 1.858, -0.012, 0.056, 0.058, 0.064), (0, 1.868, -0.012, 0.014, 0.014, 0.016)]),
               layers(steel, lambda s, c: pt.shade(c, 1 + 0.30 * np.exp(-((s.p[..., 0]) / 0.006) ** 2) * (s.p[..., 1] > 1.76))), "head", n=24, level=True,
               shape=lambda p, a, t: slope @ (p - (0, 1.75, 0)) + (0, 1.75, 0), caps=(False, True))
        m.sheet("chin", lambda u, v: chin_strap(m, u, v), 1, 14, 0.005, pt.leather(DARK, seed=155), "head", around=(0, 1.62, 0), back_too=False)


def frill(m, u, v):
    a = (0.5 - u) * 2 * math.radians(118)
    f = 0.5 + 0.5 * math.cos(a)
    low = 1.525 + 0.087 * float(smooth(0.12, 0.45, f)) + 0.130 * float(smooth(0.55, 0.86, f))
    rx, zf, zb = skull(m)(low)
    e = 0.022 + 0.012 * v + 0.006 * math.sin(a * 16) * v
    s, c = math.sin(a), math.cos(a)
    return ((rx + e) * s, low - 0.004 - 0.016 * v, ((zf if c > 0 else zb) + e) * c)


def chin_strap(m, u, v):
    """From ear to ear under the chin."""
    a = (v - 0.5) * math.pi
    y = 1.735 - 0.222 * math.cos(a) ** 0.8
    rx = skull(m)(max(y, 1.55))[0]
    return ((rx + 0.007) * math.sin(a) ** 1 if abs(a) > 1.2 else 0.098 * math.sin(a), y, 0.020 + 0.030 * math.cos(a) + 0.016 * (u - 0.5))


# --- children ------------------------------------------------------------------------------------

class Small:
    """An adult's shape made a child's of seven: 1.25 m, short legs, big head."""
    LEGS, TRUNK, HEAD, ARM, WIDE = 0.62, 0.70, 0.93, 0.70, 0.76

    def __init__(self, skeleton):
        self.shoulder = {side: skeleton.at["upper_arm_" + side].copy() for side in "lr"}

    def height(self, y):
        hip, throat = 0.935, 1.470
        return (min(y, hip) * self.LEGS + min(max(y - hip, 0.0), throat - hip) * self.TRUNK + max(y - throat, 0.0) * self.HEAD)

    def body(self, p):
        k = self.WIDE + (self.HEAD + 0.02 - self.WIDE) * float(smooth(1.47, 1.56, p[1]))
        return np.array([p[0] * k, self.height(p[1]), p[2] * k])

    def arm(self, p):
        at = self.shoulder["l" if p[0] > 0 else "r"]
        return self.body(at) + (p - at) * self.ARM

    def apply(self, model, skeleton, weights):
        i = 0
        for part in model.parts:
            for k, p in enumerate(part.points):
                arm = sum(w for n, w in weights[i].items() if n.startswith(("upper_arm", "forearm", "wrist", "hand")))
                part.points[k] = self.body(p) * (1 - arm) + self.arm(p) * arm if arm else self.body(p)
                i += 1
        for name, p in list(skeleton.at.items()):
            skeleton.at[name] = self.arm(p) if name.startswith(("forearm", "wrist", "hand")) else self.body(p)
        skeleton.small = self
