"""The people of the new town: who lives there, what they do where, and their ways.

SPOTS are places where something is done: beside a building (its id, then x and z in the
building's own axes and the direction to face there), or anywhere on the map (None, x, z,
direction). PEOPLE say who goes to which spot from what hour on. `build_people` works out
heights and walking routes on the ground that town_layout.py has checked, and complains.
Fixed NPCs, who never leave their post, are in town_design.NPCS and not here.
"""

import base64
import json
import math
import os
import tomllib

import numpy as np

# id: (building, x, z, facing, activity, belongs to, under a roof)
SPOTS = {
    # Trades
    "anvil": ("forge", 1.75, 1.0, 180, "hammer", "mark `anvil` of the forge", True),
    "bellows": ("forge", 3.2, -0.6, 200, "work_bellows", "mark `fire_1` of the forge", True),
    "forge_water": (None, -1.7, -81.5, 170, "fetch_water", "tub_water by the forge", False),
    "forge_yard": (None, -4.2, -81.0, 200, "carry", "hand_cart by the forge", False),
    "gate_well": (None, 11.2, -79.0, 170, "fetch_water", "well at the gate", False),
    "sawhorse": ("woodcutter", -4.4, 2.9, 180, "saw", "saw-horse in the yard", False),
    "chopping": ("woodcutter", -0.5, 3.2, 180, "chop_wood", "chopping block in the yard", False),
    "wood_shed": ("woodcutter", 0.4, -0.6, 0, "stand", "the shed's roof", True),
    "oven": ("bakehouse", -4.45, 3.7, 180, "bake", "mark `fire_1` of the bakehouse", False),
    "bakehouse_door": ("bakehouse", -1.2, 3.8, 0, "carry", "door of the bakehouse", False),
    "sell_bread": (None, -8.5, -15.45, 0, "sell", "stall_baker", True),
    "sell_vegetables": (None, -12.6, -15.4, 0, "sell", "stall_vegetables", True),
    "sell_cloth": (None, 14.95, -23.6, -90, "sell", "stall_cloth", True),
    "sell_fish": (None, 15.15, -9.6, -90, "sell", "stall_fish on the square", True),
    "quay_fish": (None, 0.4, 28.95, 0, "sell", "stall_fish on the quay", True),
    "loom": ("weaver", 1.6, 5.2, 0, "spin", "bench before the weaver's house", False),
    "vats": ("tannery_vats", 3.5, 0.0, -90, "stir", "tannery_vats", False),
    "frames": (None, 47.4, 25.9, 0, "scrape_hide", "tannery_frames", False),
    "tannery_porch": ("tannery", -1.6, 3.8, 0, "stand", "eaves of the tannery", True),
    "mill_door": ("mill", 0.0, 4.6, 0, "carry", "door of the mill", False),
    "mill_gallery": ("mill", 1.56, 3.35, 25, "stand", "under the gallery round the mill", True),
    "mill_sacks": (None, 52.4, -61.2, 20, "lift_sacks", "sacks_a by the mill", False),
    # Harbour
    "crane_quay": (None, 18.0, 34.6, 60, "carry", "quay_crane", False),
    "warehouse_door": ("warehouse", 0.0, 7.6, 180, "carry", "door of the warehouse", False),
    "drop_market": (None, -4.4, -11.9, 180, "carry", "market row", False),
    "nets": (None, -14.4, 48.4, 180, "mend_net", "net_rack on the beach", False),
    "nets_quay": (None, -43.2, 35.2, 0, "mend_net", "net_rack on the quay", False),
    "nets_home": ("netmaker", -1.2, 2.6, 0, "mend_net", "doorway of the net maker", True),
    "pier_end": (None, 8.5, 68.8, 20, "fish", "end of the pier", False),
    "boathouse": ("boathouse", 0.0, -1.0, 0, "tar_boat", "inside the boathouse", True),
    "fish_rack": (None, -37.8, 29.3, 180, "hang_fish", "fish_rack at the huts", False),
    "smoke": ("smokehouse", 0.0, 3.0, 180, "tend_fire", "door of the smokehouse", False),
    "harbour_look": (None, 9.4, 36.6, 0, "look_out", "bollard at the head of the pier", False),
    # Water and washing
    "stream_wash": (None, 27.2, -13.5, 120, "wash", "tub_washing by the stream", False),
    "laundry_row": (None, -27.1, -21.0, -90, "hang_laundry", "laundry behind the western row", False),
    "laundry_tavern": (None, 16.6, -46.2, 180, "hang_laundry", "laundry in the tavern's yard", False),
    # Farm and gardens
    "cabbages": (None, 54.7, -19.9, 180, "tend_garden", "row_cabbages of the farm", False),
    "pumpkins": (None, 55.9, -13.4, 180, "tend_garden", "row_pumpkins of the farm", False),
    "chickens": (None, 58.0, -38.6, 40, "feed_animals", "chickens in the farm yard", False),
    "barn": ("barn", 0.0, 6.2, 180, "pitch_hay", "door of the barn", False),
    "barn_inside": ("barn", 0.0, 5.3, 180, "inside", "behind the doors of the barn", True),
    "farm_bench": ("farmhouse", 3.3, 5.2, 0, "sit", "bench before the farmhouse", False),
    "bees": (None, 40.9, 2.9, 200, "tend_bees", "beehives", False),
    "herb_bed": (None, -33.4, -62.6, 0, "tend_garden", "patches of the herb garden", False),
    "stream_herbs": (None, 25.4, -26.2, 60, "gather", "bank of the stream", False),
    # Church
    "altar": ("church", 0.0, 10.45, 180, "pray", "door of the church", True),
    "graves": (None, -52.0, -36.9, -90, "pray", "graves", False),
    "churchyard_sweep": (None, -47.0, -28.4, 0, "sweep", "churchyard path", False),
    "church_bench": (None, -41.0, -19.0, 180, "sit", "bench_back at Church Place", False),
    "vicar_roses": (None, -32.2, -43.4, 0, "tend_garden", "flower bed of the vicarage", False),
    # Square and tavern
    "tavern_sweep": ("tavern", -1.4, 5.7, 0, "sweep", "door of the tavern", False),
    "tavern_serve": ("tavern", 0.1, 6.4, 90, "serve", "the tavern's tables", False),
    "seat_1": ("tavern", 1.9, 5.25, 0, "drink", "bench on the tavern's terrace", False),
    "seat_2": ("tavern", 1.9, 7.1, 180, "drink", "bench on the tavern's terrace", False),
    "seat_3": ("tavern", 4.8, 5.25, 0, "drink", "bench on the tavern's terrace", False),
    "seat_4": ("tavern", 4.8, 7.1, 180, "drink", "bench on the tavern's terrace", False),
    "table_square": (None, 9.75, -33.95, 130, "drink", "table_round before the tavern", False),
    "tavern_inside": ("tavern", -0.9, 5.2, 180, "inside", "door of the tavern", True),
    "notice_board": (None, 1.4, -28.7, 188, "read", "notice_board", False),
    "hall_door": ("town_hall", 0.0, 6.3, 0, "stand", "porch of the town hall", True),
    "fountain_bench": (None, 6.6, -16.6, 180, "chat", "bench_stone at the fountain", False),
    "balcony_bench": (None, 2.0, 1.6, 0, "sit", "bench_back on the Sea Terrace", False),
    "balcony_rail": (None, -8.0, -1.6, 0, "look_out", "railing of the balcony", False),
    "hall_bench_n": ("market_hall", 0.0, -2.0, 0, "sit", "bench in the market hall", True),
    "hall_bench_s": ("market_hall", 0.6, 2.0, 180, "sit", "bench in the market hall", True),
    "hall_east": ("market_hall", 3.4, 0.0, -90, "chat", "market hall", True),
    "hall_play": ("market_hall", -0.4, 0.4, 45, "play", "market hall", True),
    # Children
    "maypole": (None, -9.3, -5.3, 220, "play", "maypole", False),
    "maypole_2": (None, -12.0, -7.8, 40, "play", "maypole", False),
    "school": ("schoolhouse", -1.55, 4.9, 180, "inside", "door of the school house", True),
    "beach_play": (None, -2.5, 46.0, 0, "play", "the beach", False),
    "terrace_play": (None, -7.0, 3.4, 90, "play", "Sea Terrace", False),
    # Watch
    "gate_post": (None, 8.0, -96.0, 180, "guard", "the way through the gate", False),
    "gate_arch": ("gate", 1.7, 1.6, -90, "guard", "under the gate's arch", True),
    "lamp_gate": (None, 8.4, -94.4, 60, "light_lamp", "lamp_iron at the gate", False),
    "lamp_square": (None, 11.2, -30.1, 180, "light_lamp", "lamp_iron on the square", False),
    "lamp_balcony": (None, 7.8, -2.1, 0, "light_lamp", "lamp_double on the balcony", False),
    "lamp_quay": (None, 10.8, 35.8, 0, "light_lamp", "lamp_iron on the quay", False),
    "lamp_quay_west": (None, -20.8, 35.8, 0, "light_lamp", "lamp_iron on the quay", False),
    "lamp_church": (None, -49.6, -22.8, 180, "light_lamp", "lamp_iron at the churchyard", False),
}
# What quest logs and the editor call each spot, as it stands in a sentence.
NAMES = {
    "anvil": "the anvil of the forge",
    "bellows": "the bellows of the forge",
    "forge_water": "the water tub by the forge",
    "forge_yard": "the yard of the forge",
    "gate_well": "the well at the gate",
    "sawhorse": "the saw-horse of the woodcutter",
    "chopping": "the chopping block of the woodcutter",
    "wood_shed": "the shed of the woodcutter",
    "oven": "the oven of the bakehouse",
    "bakehouse_door": "the door of the bakehouse",
    "sell_bread": "the baker's stall",
    "sell_vegetables": "the vegetable stall",
    "sell_cloth": "the cloth stall",
    "sell_fish": "the fish stall on the square",
    "quay_fish": "the fish stall on the quay",
    "loom": "the bench before the weaver's house",
    "vats": "the tannery vats",
    "frames": "the drying frames of the tannery",
    "tannery_porch": "the porch of the tannery",
    "mill_door": "the door of the mill",
    "mill_gallery": "the gallery of the mill",
    "mill_sacks": "the sacks by the mill",
    "crane_quay": "the harbour crane",
    "warehouse_door": "the door of the warehouse",
    "drop_market": "the market row",
    "nets": "the net rack on the beach",
    "nets_quay": "the net rack on the quay",
    "nets_home": "the net maker's doorway",
    "pier_end": "the end of the pier",
    "boathouse": "the boathouse",
    "fish_rack": "the fish rack at the huts",
    "smoke": "the smokehouse",
    "harbour_look": "the head of the pier",
    "stream_wash": "the washing place by the stream",
    "laundry_row": "the washing lines behind the western row",
    "laundry_tavern": "the washing lines of the tavern",
    "cabbages": "the cabbage field",
    "pumpkins": "the pumpkin field",
    "chickens": "the chicken yard",
    "barn": "the door of the barn",
    "barn_inside": "the inside of the barn",
    "farm_bench": "the bench before the farmhouse",
    "bees": "the beehives",
    "herb_bed": "the herb garden",
    "stream_herbs": "the bank of the stream",
    "altar": "the church",
    "graves": "the graves",
    "churchyard_sweep": "the churchyard path",
    "church_bench": "the bench at Church Place",
    "vicar_roses": "the vicar's roses",
    "tavern_sweep": "the door of the tavern",
    "tavern_serve": "the tavern's tables",
    "seat_1": "the first bench of the tavern",
    "seat_2": "the second bench of the tavern",
    "seat_3": "the third bench of the tavern",
    "seat_4": "the fourth bench of the tavern",
    "table_square": "the round table before the tavern",
    "tavern_inside": "the inside of the tavern",
    "notice_board": "the notice board",
    "hall_door": "the door of the town hall",
    "fountain_bench": "the bench by the fountain",
    "balcony_bench": "the bench on the balcony",
    "balcony_rail": "the railing of the balcony",
    "hall_bench_n": "the northern bench of the market hall",
    "hall_bench_s": "the southern bench of the market hall",
    "hall_east": "the eastern side of the market hall",
    "hall_play": "the middle of the market hall",
    "maypole": "the maypole",
    "maypole_2": "the other side of the maypole",
    "school": "the school house",
    "beach_play": "the beach",
    "terrace_play": "Sea Terrace",
    "gate_post": "the gate post",
    "gate_arch": "the arch of the gate",
    "lamp_gate": "the lamp at the gate",
    "lamp_square": "the lamp on the square",
    "lamp_balcony": "the lamp on the balcony",
    "lamp_quay": "the eastern lamp on the quay",
    "lamp_quay_west": "the western lamp on the quay",
    "lamp_church": "the lamp at the churchyard",
}
# Where several do something beside each other: metres to the left of the spot, one for each.
BESIDE = {"hall_play": (0.0, -1.1), "gate_arch": (0.0, -1.6), "farm_bench": (-0.58, -0.16)}  # The doghouse stands before the other end of the bench.
# The middle of each seat board in the model's axes: x, z, degrees, half its length. `on_the_seat` puts whoever
# sits there onto the nearest one; `seat_problems` looks at the models whether it is true.
BOARDS = {
    "bench": [(0, 0, 0, 0.8)], "bench_back": [(0, 0, 0, 0.8)], "bench_stone": [(0, 0, 0, 0.75)],
    "market_hall": [(0, -2.6, 0, 1.3), (0, 2.6, 0, 1.3)],
    # On both sides of the two tables on the terrace.
    "tavern": [(x + s * 0.72 * math.sin(math.radians(turn)), z + s * 0.72 * math.cos(math.radians(turn)), turn, 0.9) for x, z, turn in ((2.2, 6.1, 4), (5.2, 6.0, -6)) for s in (-1, 1)],
}
SEAT_HEIGHTS = (0.22, 0.68)  # Above the ground; the client looks for seats between these as well.

# Everyone: name, role, home (building, which of its doors), colour in the picture, and the day:
# (from hour, spot or "home"). `rain` is where they go when it rains; in a storm at night all go home.
PEOPLE = {
    "smith": dict(name="Bram Holt", role="blacksmith", home=("forge", 0), day=[(6, "forge_water"), (6.5, "anvil"), (12, "table_square"), (13, "anvil"), (17, "forge_yard"), (18.5, "seat_1"), (21, "home")], rain="anvil"),
    "smith_boy": dict(name="Wat", role="smith's apprentice", home=("cooper", 1), day=[(6, "gate_well"), (6.5, "bellows"), (12, "forge_water"), (13, "bellows"), (17.5, "maypole_2"), (20, "home")], rain="bellows"),
    "baker": dict(name="Osric Crumb", role="baker", home=("baker_home", 0), day=[(3.5, "oven"), (8, "sell_bread"), (14, "bakehouse_door"), (15, "seat_3"), (17, "home")], rain="sell_bread"),
    "greengrocer": dict(name="Greta Leek", role="greengrocer", home=("chandler", 0), day=[(7, "sell_vegetables"), (12, "fountain_bench"), (13, "sell_vegetables"), (18, "balcony_bench"), (20, "home")], rain="sell_vegetables"),
    "weaver": dict(name="Ysolde Twill", role="weaver", home=("weaver", 0), day=[(7, "loom"), (10, "sell_cloth"), (16, "loom"), (19, "home")], rain="sell_cloth"),
    "porter": dict(name="Peer Stout", role="porter", home=("carter", 1), day=[(7, "crane_quay"), (8, "warehouse_door"), (9, "drop_market"), (10, "crane_quay"), (12, "seat_2"), (13, "crane_quay"), (14, "drop_market"), (15.5, "warehouse_door"), (18, "seat_2"), (22, "home")],
                   rain="hall_east", loop=["crane_quay", "warehouse_door", "drop_market"], carries="crate or sack"),
    "netmaker": dict(name="Old Jonna", role="net maker", home=("netmaker", 0), day=[(8, "nets"), (12, "nets_home"), (14, "nets_quay"), (18, "home")], rain="nets_home"),
    "fisher": dict(name="Finn Marlow", role="fisherman", home=("hut_1", 0), day=[(5, "pier_end"), (9, "fish_rack"), (11, "boathouse"), (16, "pier_end"), (19, "balcony_rail"), (21, "home")], rain="boathouse"),
    "fishwife": dict(name="Maren Marlow", role="fishwife", home=("hut_1", 0), day=[(6, "smoke"), (8, "sell_fish"), (14, "quay_fish"), (18, "home")], rain="sell_fish"),
    "captain": dict(name="Captain Aldous", role="old captain", home=("sea_captain", 0), day=[(9, "balcony_rail"), (11, "hall_bench_s"), (14, "harbour_look"), (17, "table_square"), (21, "home")], rain="hall_bench_s"),
    "priest": dict(name="Father Anselm", role="priest", home=("vicarage", 0), day=[(6, "altar"), (8, "churchyard_sweep"), (10, "graves"), (12, "vicar_roses"), (15, "church_bench"), (17, "altar"), (19, "home")], rain="altar"),
    "washerwoman": dict(name="Edda Sud", role="washerwoman", home=("widow", 0), day=[(7, "stream_wash"), (10, "laundry_tavern"), (12, "fountain_bench"), (13, "stream_wash"), (15, "laundry_row"), (18, "home")], rain="hall_bench_n"),
    "farmer": dict(name="Joost Barley", role="farmer", home=("farmhouse", 0), day=[(5, "barn"), (8, "cabbages"), (12, "farm_bench"), (13, "pumpkins"), (17, "barn"), (19, "home")], rain="barn_inside"),
    "farmwife": dict(name="Lise Barley", role="farmer", home=("farmhouse", 0), day=[(6, "chickens"), (9, "pumpkins"), (12, "farm_bench"), (14, "cabbages"), (17, "chickens"), (19, "home")], rain="home"),
    "miller": dict(name="Corwin Grist", role="miller", home=("mill", 0), day=[(6, "mill_sacks"), (9, "bakehouse_door"), (10, "mill_door"), (14, "mill_sacks"), (18, "seat_3"), (21, "home")], rain="mill_gallery", carries="sack of flour"),
    "beekeeper": dict(name="Mina Comb", role="beekeeper", home=("beekeeper", 0), day=[(8, "bees"), (11, "stream_herbs"), (14, "bees"), (18, "home")], rain="home"),
    "tanner": dict(name="Rulf Hyde", role="tanner", home=("tannery", 0), day=[(7, "vats"), (10, "frames"), (14, "vats"), (18, "seat_4"), (21, "home")], rain="tannery_porch"),
    "woodcutter": dict(name="Hake Birch", role="woodcutter", home=("wood_cottage", 0), day=[(6, "chopping"), (10, "sawhorse"), (12, "gate_well"), (13, "sawhorse"), (15, "chopping"), (18, "home")], rain="wood_shed"),
    "herbalist": dict(name="Sanna Rue", role="herb woman", home=("herbalist", 0), day=[(6, "stream_herbs"), (9, "herb_bed"), (15, "church_bench"), (17, "herb_bed"), (19, "home")], rain="home"),
    "innkeeper": dict(name="Dorte Keg", role="innkeeper", home=("tavern", 0), day=[(8, "tavern_sweep"), (11, "tavern_serve"), (14, "tavern_inside"), (17, "tavern_serve"), (23, "home")], rain="tavern_inside"),
    "clerk": dict(name="Emmerich Quill", role="town clerk", home=("tailor", 0), day=[(8, "notice_board"), (9, "hall_door"), (12, "balcony_bench"), (13, "hall_door"), (17, "seat_1"), (18, "home")], rain="hall_door"),
    "guard": dict(name="Berta Pike", role="gate guard", home=("cobbler", 0), day=[(6, "gate_post"), (12, "gate_arch"), (13, "gate_post"), (18, "table_square"), (20, "home")], rain="gate_arch"),
    "watchman": dict(name="Ivo Lantern", role="night watchman", home=("harbourmaster", 0), day=[(17.5, "lamp_gate"), (18.4, "lamp_square"), (19, "lamp_balcony"), (19.4, "lamp_quay"), (19.8, "lamp_quay_west"), (20.2, "lamp_church"), (21, "gate_arch"), (6, "home")],
                     rain="gate_arch", loop=["gate_arch", "lamp_square", "lamp_balcony", "lamp_quay", "lamp_quay_west", "lamp_church"], carries="lantern", night=True),
    "nils": dict(name="Nils", role="child", home=("ropemaker", 0), day=[(8, "school"), (12, "maypole"), (15, "beach_play"), (18, "home")], rain="hall_play"),
    "pia": dict(name="Pia", role="child", home=("ferryman", 0), day=[(8, "school"), (12, "maypole_2"), (15, "terrace_play"), (18, "home")], rain="hall_play"),
}
# The cat needs no job: it walks from place to place and sits. In the rain it sits in the market hall.
ANIMALS = {"mouser": dict(name="Mouser", role="cat", way=[(-7.2, -17.6), (13.0, -12.6), (9.0, -29.6), (-2.0, 7.0), (1.6, 31.6), (-36.0, 30.6), (-24.6, 21.0), (-14.6, -7.6)], rain=(-11.9, -19.0))}
# Where ways cross and people may stop for a word: x, z, radius.
MEETINGS = {"fountain": (3.6, -16.0, 3.0), "gate_well": (8.0, -79.5, 3.0), "tavern_corner": (6.6, -29.0, 3.0), "steps_top": (-2.0, -2.6, 2.5), "pier_head": (8.0, 35.0, 3.0),
            "fisher_corner": (-23.6, 32.0, 3.0), "vicars_corner": (4.6, -46.0, 2.5), "footbridge": (22.6, -16.0, 2.5), "church_place": (-47.0, -21.5, 3.5), "farm_corner": (45.6, -21.0, 3.0)}

MIN_STAY = 20.0  # Seconds that everybody has at least at every place of their day.
EXISTING = {"stand", "inside"}  # Need nothing but the standing pose, or nobody is seen.
ROOM = 0.8  # Metres free on each side of a route, so that two can pass.


def on_the_seat(things, x, z):
    """The nearest point on the middle line of a seat board."""
    from town_layout import to_world
    best = None
    for t in things:
        for bx, bz, turn, half in BOARDS.get(t["model"], ()):
            if math.hypot(t["x"] - x, t["z"] - z) > 12:
                continue
            mx, mz = to_world(t["x"], t["z"], t["yaw"], bx, bz)
            a = math.radians(t["yaw"] + turn)
            along = (x - mx) * math.cos(a) - (z - mz) * math.sin(a)
            along = min(max(along, 0.21 - half), half - 0.21)  # Not on its very end.
            q = [mx + along * math.cos(a), mz - along * math.sin(a)]
            if best is None or math.dist(q, (x, z)) < math.dist(best, (x, z)):
                best = q
    return best


_faces = {}


def faces(model):
    """The triangles of a model that are not upright: [n, corner, axis]."""
    if model in _faces:
        return _faces[model]
    folder = os.path.join(os.path.dirname(os.path.abspath(__file__)), "..", "..", "assets", "models")
    with open(os.path.join(folder, model + ".gltf"), encoding="utf-8") as f:
        g = json.load(f)

    def buffer(uri):
        if uri.startswith("data:"):
            return base64.b64decode(uri.split(",")[1])
        with open(os.path.join(folder, uri), "rb") as f:
            return f.read()

    raw = [buffer(b["uri"]) for b in g["buffers"]]

    def values(accessor, wide):
        a = g["accessors"][accessor]
        v, kind = g["bufferViews"][a["bufferView"]], np.dtype({5121: "u1", 5123: "<u2", 5125: "<u4", 5126: "<f4"}[a["componentType"]])
        at = v.get("byteOffset", 0) + a.get("byteOffset", 0)
        return np.ndarray((a["count"], wide), kind, raw[v["buffer"]], at, (v.get("byteStride", kind.itemsize * wide), kind.itemsize))

    parts = [values(p["attributes"]["POSITION"], 3)[values(p["indices"], 1)[:, 0]].reshape(-1, 3, 3) for m in g["meshes"] for p in m["primitives"]]
    out = np.concatenate(parts).astype(float)
    normal = np.cross(out[:, 1] - out[:, 0], out[:, 2] - out[:, 0])
    _faces[model] = out[np.abs(normal[:, 1]) > 1e-9]
    return _faces[model]


def heights(things, x, z):
    """(height, model) of all that a plumb line at a place goes through."""
    out = []
    for t in things:
        dx, dz, a = x - t["x"], z - t["z"], math.radians(t["yaw"])
        if math.hypot(dx, dz) > 15:
            continue
        scale = t.get("scale", 1.0)
        px, pz = (dx * math.cos(a) - dz * math.sin(a)) / scale, (dx * math.sin(a) + dz * math.cos(a)) / scale
        f = faces(t["model"])
        side = [(f[:, j, 0] - f[:, i, 0]) * (pz - f[:, i, 2]) - (f[:, j, 2] - f[:, i, 2]) * (px - f[:, i, 0]) for i, j in ((1, 2), (2, 0), (0, 1))]
        hit = np.all([s >= 0 for s in side], axis=0) | np.all([s <= 0 for s in side], axis=0)
        whole = sum(side)
        hit &= np.abs(whole) > 1e-9
        up = sum(s[hit] * f[hit, i, 1] for i, s in enumerate(side)) / whole[hit]
        out += [(t["y"] + float(h) * scale, t["model"]) for h in up]
    return out


def seat_problems(town, spots):
    """Whoever sits must have a seat below them, in front and behind, left and right, and room above it."""
    bad = []
    for name, s in spots.items():
        if s["pose"] != "seat":
            continue
        a = math.radians(s["yaw"])
        for x, z in s["places"]:
            ground, tops = town.ground.at(x, z), []
            for ahead, aside in ((0.12, 0.2), (0.12, -0.2), (-0.12, 0.2), (-0.12, -0.2)):
                at = x + ahead * math.sin(a) + aside * math.cos(a), z + ahead * math.cos(a) - aside * math.sin(a)
                found = heights(town.things, *at)
                seats = [h for h, _ in found if SEAT_HEIGHTS[0] < h - ground < SEAT_HEIGHTS[1]]
                tops.append(max(seats, default=None))
                # Behind them may be a wall with a window sill.
                if ahead > 0 and seats and (low := {m for h, m in found if 0.05 < h - max(seats) < 1.2}):
                    bad.append(f"{name}: no room above the seat at ({x:.2f}, {z:.2f}), but {', '.join(sorted(low))}")
                    break
            if None in tops or max(tops) - min(tops) > 0.03:
                bad.append(f"{name}: ({x:.2f}, {z:.2f}) is not on a seat")
    return bad


def build_people(town, check):
    from town_layout import HOUSES, to_world
    from town_design import GATHER
    from town_ways import Ways, turns
    g, bad, facts = town.ground, [], []
    ways = Ways(town, check)
    spots, stand = {}, {}
    for name, (owner, x, z, yaw, do, belongs, roof) in SPOTS.items():
        if owner:
            b = town.by_id[owner]
            x, z = to_world(b["x"], b["z"], b["yaw"], x, z)
            yaw += b["yaw"]
        cell, far = ways.cell(x, z)
        y = town.by_id[owner]["y"] if owner in ("market_hall", "forge", "tavern", "boathouse", "gate") else g.at(x, z)
        if z > 48 and 6.5 < x < 9.5:
            y = 0.0
        if do in ("sit", "drink", "chat") and "bench" in belongs:
            pose = "seat"
        else:
            pose = "ground"
        a = math.radians(yaw)
        places = [[x + e * math.cos(a), z - e * math.sin(a)] for e in BESIDE.get(name, (-0.4, 0.4) if pose == "seat" else (0.0,))]
        if pose == "seat":
            places = [on_the_seat(town.things, *q) or q for q in places]
        spots[name] = {"name": NAMES[name], "x": x, "y": y, "z": z, "yaw": (yaw + 180) % 360 - 180, "do": do, "belongs_to": belongs, "roof": roof, "pose": pose, "places": places,
                       "step_from": list(ways.place(cell))}
        stand[name] = ways.place(cell)
        if far > (3.0 if pose == "seat" else 1.7):
            bad.append(f"spot {name} at ({x:.1f}, {z:.1f}) is {far:.1f} m from walkable ground")
    cast, all_routes, narrow, crossed = [], [], 0.0, []
    metres = 0.0
    trail = {}
    tightest, sharpest = [], []

    def walk(who, a, c, p, q):
        """The way from p to q, looked at."""
        line = ways.between(p, q)
        if line is None:
            bad.append(f"no way for {who} from {a} to {c}")
            return None
        bad.extend(f"the way of {who} from {a} to {c} {what}" for what in ways.problems(line))
        tightest.append((float(ways.least_room(line).min()), f"{who} {a} - {c}"))
        sharpest.append(max((t[0] for t in turns(line)), default=0.0))
        return line

    for who, p in PEOPLE.items():
        b = town.by_id[p["home"][0]]
        d = HOUSES[b["model"]]["doors"][p["home"][1]]
        lx, lz = to_world(d["x"], d["z"], d["yaw"], 0, 0.7)
        if b["model"] == "house_stair" and d["y"] > 1:
            lx, lz = -5.0, 4.0
        door = to_world(b["x"], b["z"], b["yaw"], lx, lz)
        cell, far = ways.cell(*door)
        home = ways.place(cell)
        if far > 1.2:
            bad.append(f"home of {who}: door {far:.1f} m from walkable ground")
        at = lambda s: home if s == "home" else stand[s]
        stops = ["home"] + [s for _, s in p["day"]]
        legs = [(a, c) for a, c in zip(stops, stops[1:]) if a != c]
        loop = p.get("loop", [])
        legs += [(a, c) for a, c in zip(loop, loop[1:] + loop[:1])] + [(s, p["rain"]) for s in sorted(set(stops)) if s not in ("home", p["rain"])]
        # town.people.toml promises a way for whatever can happen: a round ends wherever they
        # just are, rain can begin before they leave home, and a storm drives them in from anywhere.
        spots_of_day, storm = stops[1:], "gate_arch" if p.get("night") else "home"
        after = [c for a, c in zip(spots_of_day, spots_of_day[1:] + spots_of_day[:1]) if a in loop and c not in loop]
        ends = [(s, c) for c in after for s in loop]
        storms = [(s, storm) for s in dict.fromkeys(stops + [p["rain"]]) if s != storm]
        legs += ends + [("home", p["rain"])] * (p["rain"] != "home") + storms
        routes, seen = [], set()
        for a, c in legs:
            if (a, c) in seen or (c, a) in seen:
                continue
            seen.add((a, c))
            line = walk(who, a, c, at(a), at(c))
            if line is None:
                continue
            dry = (a, c) in list(zip(stops, stops[1:])) or a in loop and c in loop or (a, c) in ends
            long = sum(math.dist(u, v) for u, v in zip(line, line[1:]))
            routes.append({"from": a, "to": c, "metres": long, "line": line, **({} if dry else {"only": "storm" if (a, c) in storms else "rain"})})
            points = ways.samples(line)
            mid = points[30:-30]  # Not the last three metres to a door or a stall.
            narrow += long * float((ways.least_room(line)[60:-60] < ROOM).sum()) / max(len(points) * 2, 1)
            metres += long
            if (np.hypot(mid[:, 0] - GATHER[0], mid[:, 1] - GATHER[1]) < GATHER[2]).any():
                crossed.append(f"{who} {a} - {c}")
            if dry:
                trail.setdefault(who, []).append(points)
        cast.append({"id": who, "name": p["name"], "role": p["role"], "fixed": False, "home": {"building": p["home"][0], "door": p["home"][1], "at": list(home)},
                     "day": [{"from": t, "spot": s, "do": "sleep" if s == "home" else SPOTS[s][4]} for t, s in p["day"]], "rain": p["rain"], "storm_at_night": storm,
                     **({"loop": loop} if loop else {}), **({"carries": p["carries"]} if "carries" in p else {}), "routes": routes})
    animals = []
    for who, a in ANIMALS.items():
        line, pts = [], a["way"]
        for p, q in zip(pts, pts[1:] + pts[:1]):
            line += walk(who, p, q, p, q) or []
        dry_ways = [w for p in pts if (w := walk(who, p, "its shelter", p, a["rain"]))]
        animals.append({"id": who, "name": a["name"], "role": a["role"], "sits_at": pts, "line": line, "rain_at": a["rain"], "rain_lines": dry_ways})
    meeting = []
    for name, (x, z, r) in MEETINGS.items():
        who = [w for w, lines in trail.items() if any((np.hypot(p[:, 0] - x, p[:, 1] - z) < r).any() for p in lines)]
        meeting.append({"name": name, "x": x, "z": z, "radius": r, "people": who})
        if len(who) < 2:
            bad.append(f"at {name} only {who} pass")
    bad += seat_problems(town, spots)
    late, shortest = too_late(cast, spots)
    bad += late
    facts.append("shortest stays: " + ", ".join(f"{who} at {spot} {stay:.0f} s" for stay, who, spot in shortest[:5]))
    for p in cast:
        for s in {p["rain"], p["storm_at_night"]} - {"home"}:
            if not spots[s]["roof"]:
                bad.append(f"{p['id']} takes shelter at {s}, which has no roof")
    used = {s["spot"] for p in cast for s in p["day"]} | {p["rain"] for p in cast}
    for s in SPOTS:
        if s not in used:
            bad.append(f"nobody uses the spot {s}")
    for t in range(96):  # Two on one seat? Half of the times in the rain.
        hour, rain, at = t % 48 / 2, t >= 48, {}
        for p in cast:
            s = where(p, hour)
            if rain and s != "home" and not spots[s]["roof"]:
                s = p["rain"]
            if s != "home":
                at.setdefault(s, []).append(p["id"])
        for s, who in at.items():
            if len(who) > len(spots[s]["places"]) and spots[s]["do"] != "inside" and s not in ("bakehouse_door", "table_square"):
                bad.append(f"at {hour:.1f} h{' in the rain' if rain else ''} {who} share {s}")
    wide = 100 * (1 - narrow / max(metres, 1))
    facts.append(f"{len(cast)} townsfolk, {len(animals)} cat, {len(spots)} activity spots, {sum(len(p['routes']) for p in cast)} routes, {metres:.0f} m; {wide:.1f} % of their length is wide enough for two")
    facts.append(f"sharpest turn {max(sharpest):.0f} degrees; closest to anything: " + ", ".join(f"{who} {room:.2f} m" for room, who in sorted(tightest)[:4]))
    facts.append("routes through the gathering place: " + (", ".join(crossed) or "none"))
    bad += [f"route through the gathering place: {c}" for c in crossed]
    figures, taken = [], {}
    for p in cast:  # For the pictures: the town at 10 in the morning.
        s = where(p, 10)
        if s != "home" and spots[s]["do"] != "inside":
            q = spots[s]
            child = p["role"] == "child"
            model = "merchant" if p["id"] in ("baker", "greengrocer", "weaver", "netmaker", "fishwife", "captain", "washerwoman", "farmwife", "beekeeper", "herbalist", "innkeeper", "clerk", "priest") else "player"
            k = taken[s] = taken.get(s, -1) + 1
            px, pz = q["places"][k % len(q["places"])]
            figures.append({"model": model, "x": px, "y": q["y"], "z": pz, "yaw": q["yaw"], "scale": 0.68 if child else 1.0})
    return {"spots": spots, "cast": cast, "animals": animals, "meeting": meeting, "activities": sorted({s["do"] for s in spots.values()}),
            "need_new_animations": sorted({s["do"] for s in spots.values()} - EXISTING), "figures": figures}, facts, bad


def too_late(cast, spots):
    """Who has too little time for a place of their day, and (seconds, who, where) of all stays
    in dry weather, the shortest first."""
    with open(os.path.join(os.path.dirname(os.path.abspath(__file__)), "..", "..", "data", "game.toml"), "rb") as f:
        game = tomllib.load(f)
    hour = game["world"]["day_minutes"] * 60 / 24
    bad, stays = [], []
    for p in cast:
        speed = game["townsfolk"]["child_speed" if p["role"] == "child" else "walk_speed"]
        long = {}
        for r in p["routes"]:
            long[r["from"], r["to"]] = long[r["to"], r["from"]] = r["metres"]
        # From the step to the place itself.
        aside = lambda s: 0.0 if s == "home" else max(math.dist(q, spots[s]["step_from"]) for q in spots[s]["places"])  # noqa: E731
        day, loop = sorted(p["day"], key=lambda e: e["from"]), p.get("loop", [])
        for before, now, after in zip(day[-1:] + day, day, day[1:] + day[:1]):
            to = now["spot"]
            # A round ends wherever they just are.
            origins = loop if before["spot"] in loop and to not in loop else [before["spot"]]
            walk = max((long.get((a, to), 0.0) + aside(a) for a in origins if a != to), default=0.0) + aside(to)
            # Everybody looks at the clock once a second.
            stay = (after["from"] - now["from"]) % 24 * hour - walk / speed - 1.0
            stays.append((stay, p["id"], to))
            if stay < MIN_STAY:
                bad.append(f"{p['id']} has {stay:.0f} s at {to} from {now['from']} h on, after {walk / speed:.0f} s of walking")
    return bad, sorted(stays)


def where(person, hour):
    """The spot of somebody at an hour."""
    day = sorted((s["from"], s["spot"]) for s in person["day"])
    out = day[-1][1]
    for t, s in day:
        if t <= hour:
            out = s
    return out


COLOURS = [(0.90, 0.10, 0.10), (0.10, 0.45, 0.95), (1.00, 0.60, 0.05), (0.15, 0.80, 0.25), (0.75, 0.20, 0.90), (0.95, 0.85, 0.10), (0.05, 0.80, 0.80), (1.00, 0.35, 0.60), (0.55, 0.30, 0.10),
           (0.60, 0.90, 0.40), (0.95, 0.95, 0.95), (0.35, 0.60, 1.00), (0.85, 0.65, 0.30), (0.55, 0.05, 0.25), (0.95, 0.75, 0.75), (0.65, 0.65, 0.05), (0.40, 0.20, 0.55), (0.05, 0.50, 0.25),
           (0.70, 1.00, 0.85), (1.00, 0.45, 0.25), (0.30, 0.30, 0.35), (0.10, 0.20, 0.60), (0.95, 0.90, 0.55), (0.60, 0.45, 1.00), (0.95, 0.55, 0.90)]


def draw(town, people, plan):
    """The overlay of routines.png."""
    k = 0
    named = set()
    spots = people["spots"]
    for n, p in enumerate(people["cast"]):
        colour = COLOURS[n % len(COLOURS)]
        shift = ((n * 7) % 13 - 6) * 0.14  # Beside each other where they share a street.
        m = plan.plain(f"route{n}", colour)
        for r in p["routes"]:
            if r.get("only"):
                continue
            line = [(x + shift, z + shift * 0.6) for x, z in r["line"]]
            for a, b in zip(line, line[1:]):
                plan.mesh("route", plan._strip(a, b, 0.28, 50 + 0.05 * n), [(0, 1, 2, 3)], m)
        x, z = p["home"]["at"]
        plan.disc(x, z, 0.75, colour, y=56 + 0.05 * n)
        plan.disc(x, z, 0.75, (0, 0, 0), y=56.03 + 0.05 * n, ring=0.18)
        for s in p["day"]:
            if s["spot"] != "home" and s["spot"] not in named:
                named.add(s["spot"])
                q = spots[s["spot"]]
                plan.disc(q["x"], q["z"], 0.62, colour, y=57)
                plan.disc(q["x"], q["z"], 0.30, (1, 1, 1), y=57.1)
                plan.text(q["do"].replace("_", " "), q["x"], q["z"] - 1.35, 1.3, colour if sum(colour) > 0.9 else (0.8, 0.8, 0.9))
        column, row = divmod(n, 9)
        x, z = -26 + column * 33, 70 + row * 2.35
        plan.disc(x, z, 0.8, colour, y=59)
        plan.text(f"{p['name']}, {p['role']}", x + 1.5, z, 1.5, align="LEFT")
    for a in people["animals"]:
        m = plan.plain("cat", (0.0, 0.0, 0.0))
        for p, q in zip(a["line"], a["line"][1:]):
            long = math.dist(p, q)
            for t in np.arange(0, long, 1.2):
                u, v = [tuple(p[i] + (q[i] - p[i]) * min(e / max(long, 0.01), 1) for i in (0, 1)) for e in (t, t + 0.6)]
                plan.mesh("route", plan._strip(u, v, 0.2, 52), [(0, 1, 2, 3)], m)
        plan.disc(40, 88.8, 0.8, (0, 0, 0), y=59)
        plan.text("Mouser, the cat (dashes)", 41.5, 88.8, 1.5, align="LEFT")
    for q in people["meeting"]:
        plan.disc(q["x"], q["z"], q["radius"], (1, 1, 1), y=49, ring=0.3)
    from town_design import GATHER, NPCS
    plan.disc(*GATHER[:2], GATHER[2], (0.3, 1.0, 0.4), ring=0.25)
    plan.text("kept free", GATHER[0], GATHER[1], 1.4, (0.3, 1.0, 0.4))
    for n in NPCS:
        plan.disc(*n["at"], 0.9, (1.0, 0.1, 0.1))
        plan.text("Marla (fixed)", n["at"][0], n["at"][1] - 1.6, 1.3, (1.0, 0.5, 0.45))
    plan.text("filled dot with black ring: home     dot with white middle: activity     white ring: people may stop to chat", -70, 64.5, 1.35, align="LEFT")
