"""The decisions of the new town: where the ground is how high, where streets run and
what stands where. Only data; `town_layout.py` works it out. Metres, x east, z south
(towards the sea), y up; yaw 0 looks along +z, 90 along +x.

The idea: a harbour town on a slope. The square is a balcony above the harbour: nothing
stands on its south side, so that one sees the sea from the gate, down the whole High
Street. The church looks down on all from its own hill in the west, the mill from the
other one in the east, and between square and mill a stream runs to the tanners' pond
behind the dune.
"""

import math

# --- the frame ---------------------------------------------------------------

BOUNDS = ((-68.0, -114.0), (68.0, 72.0))  # Where one may walk, [min], [max] of the map.
FIELD = (-72.0, -120.0, 72.0, 116.0)  # What the height map covers: x0, z0, x1, z1.
SEA_EDGE = 40.0  # The land ends here at height 0; the beach goes on.
WATER = -0.6
SPAWN = (2.0, -7.5)
GATHER = (2.0, -7.5, 5.5)  # x, z, radius: kept free for players.
ARRIVAL = (5.9, -90.0)  # From the meadow.
PORTAL = {"name": "To the Meadow", "at": (6.0, -110.0), "radius": 2.0}
NPCS = [{"npc": "merchant", "at": (-4.4, -15.35), "yaw": 0.0, "place": "behind her stall in the market row"}]

SQUARE, QUAY, CHURCH = 5.5, 0.7, 13.0  # The three levels of the town.

# --- streets: points are x, z, y ---------------------------------------------

STREETS = {
    "high": {"title": "High Street", "width": 5.0, "surface": "cobble", "lamps": (15, "lamp_iron"),
             "points": [(6, -114, 10.7), (6, -99, 10.6), (5.2, -86, 10.2), (4.6, -72, 9.2), (4.6, -58, 7.9), (5.5, -44, 6.4), (6, -32, SQUARE)]},
    "harbour": {"title": "Harbour Street", "width": 4.6, "surface": "cobble", "lamps": (12, "lamp_iron"),
                "points": [(11, -2, SQUARE), (15.2, 7, 4.5), (16.6, 16, 3.05), (14, 25, 1.5), (10, 32, 0.75)]},
    "quay": {"title": "The Quay", "width": 6.5, "surface": "cobble",
             "points": [(-58, 33.2, QUAY), (-20, 33.6, QUAY), (10, 33.8, QUAY), (36, 33.8, QUAY), (55, 33, QUAY)]},
    "pier": {"title": "Pier way", "width": 3.4, "surface": "sand", "points": [(8, 35, 0.65), (8, 38, 0.3), (8, 40, 0)]},
    "fisher": {"title": "Fisher Lane", "width": 3.6, "surface": "cobble", "lamps": (15, "lamp_low"),
               "points": [(-12, -3, SQUARE), (-20, 4, 4.7), (-26, 13, 3.2), (-27, 23, 1.6), (-24, 32, 0.75)]},
    "church": {"title": "Church Lane", "width": 3.2, "surface": "cobble", "lamps": (18, "lamp_low"),
               "points": [(-15.5, -6, SQUARE), (-29, -5, 6.7), (-42, -5.5, 8.4), (-54, -8.5, 10.3), (-60.3, -14, 11.8), (-60.5, -20, 12.75), (-56.5, -21.8, CHURCH)]},
    "churchyard": {"title": "Churchyard path", "width": 2.2, "surface": "dirt", "points": [(-47, -23, CHURCH), (-47, -31, CHURCH)]},
    "wood": {"title": "Woodcutters' Lane", "width": 3.0, "surface": "dirt", "lamps": (26, "lamp_low"),
             "points": [(4, -79.5, 9.75), (-8, -78.2, 10.2), (-22, -78.5, 10.8), (-38, -77, 11.6), (-51, -71, 12.4), (-60, -59, 13.0), (-61, -40, 13.2), (-60.6, -28, 13.1), (-56.5, -22.2, CHURCH)]},
    "vicar": {"title": "Vicar's Path", "width": 2.0, "surface": "dirt",
              "points": [(-25.5, -78.3, 10.95), (-25, -63, 10.3), (-23, -51.5, 8.9), (-11, -46.3, 7.3), (4, -46, 6.65)]},
    "bridge": {"title": "Bridge Road", "width": 3.4, "surface": "cobble",
               "points": [(5, -75.5, 9.45), (14, -74.3, 9.1), (22, -73.5, 8.9), (34, -73.5, 8.9), (41, -71, 9.5), (47, -64, 10.6)]},
    "mill": {"title": "Mill Path", "width": 2.4, "surface": "dirt", "points": [(48.5, -58, 10.75), (52, -58.5, 11.3), (55, -60, 11.8)]},
    "farm": {"title": "Farm Lane", "width": 3.0, "surface": "dirt", "lamps": (32, "lamp_low"),
             "points": [(47, -64, 10.6), (48.5, -53, 10.4), (47, -41, 9.0), (44.5, -30, 7.4), (44, -18, 6.0), (50, -6, 4.9), (57.6, 5, 3.2), (60, 16, 1.8), (57.8, 28, 0.85), (51, 33, QUAY)]},
    "foot": {"title": "Millers' Walk", "width": 2.4, "surface": "dirt", "points": [(16, -16, SQUARE), (22, -16, 5.2), (26, -16, 5.1), (34, -16, 5.1), (44, -18, 6.0)]},
    "steps_foot": {"title": "Net Yard", "width": 2.6, "surface": "cobble", "points": [(-2, 14, 1.4), (-2, 22, 1.0), (-2, 31, QUAY)]},
}

AREAS = {
    "square": {"title": "Market Square", "surface": "cobble", "y": SQUARE,
               "points": [(-17.0, -31.0), (3.0, -31.5), (9.0, -31.5), (17.2, -30.8), (17.4, -2.0), (13.0, -0.8), (-14.0, -0.8), (-17.0, -4.0)]},
    "church_place": {"title": "Church Place", "surface": "cobble", "y": CHURCH, "points": [(-57.0, -24.4), (-37.4, -24.4), (-37.4, -17.6), (-54.5, -17.6), (-57.5, -19.5)]},
    "churchyard_ground": {"title": "Churchyard", "surface": "grass", "slope": ((-47, -26, CHURCH), (-47, -56, 13.5)), "points": [(-57.6, -57.6), (-36.4, -57.6), (-36.4, -24.4), (-57.6, -24.4)]},
    "gate_place": {"title": "Gate Place", "surface": "cobble", "slope": ((10, -84.5, 10.1), (10, -77.3, 9.6)), "points": [(6.0, -84.5), (14.5, -84.0), (15.5, -80.0), (14.0, -77.3), (6.0, -77.3)]},
    "tannery_yard": {"title": "Tannery yard", "surface": "dirt", "y": 1.0, "points": [(44.8, 12.4), (49.2, 12.4), (49.2, 28.6), (44.8, 28.6)]},
    "tavern_yard": {"title": "Tavern yard", "surface": "dirt", "y": 5.7, "points": [(9.6, -47.6), (24.4, -47.6), (24.4, -44.2), (9.6, -44.2)]},
    "farm_yard": {"title": "Farm yard", "surface": "dirt", "y": 8.4, "points": [(49.0, -41.0), (61.6, -41.0), (61.6, -36.4), (49.0, -36.4)]},
    "terrace": {"title": "Sea Terrace", "surface": "grass", "y": 3.4, "points": [(-13.5, 0.6), (8.6, 0.6), (10.5, 9.6), (-15.5, 9.6)]},
}
# Single heights that shape the land between streets: x, z, y.
ROWS = [(-64, -97, 12.6), (-36, -97, 11.9), (-14, -97, 11.0), (20, -97, 10.2), (44, -97, 10.6), (62, -97, 11.6), (62, -78, 11.9), (57, -66, 12.0), (62, -52, 11.4),
        (38, -86, 9.9), (-64, -50, 13.6), (-65, -5, 9.6), (-52, 4, 7.0), (-64, 12, 5.2), (-46, 14, 4.2), (-55, 21, 2.2), (-64, 27, 1.2), (63, -30, 8.8), (63, -8, 5.6),
        (64, 14, 2.2), (64, 30, 0.8), (38, -46, 7.6), (39, -30, 6.6), (38, -6, 3.9), (46, 4, 3.0), (20, -48, 6.3), (22, -60, 7.6), (-40, -10, 9.4),
        (-70, -118, 13.4), (0, -118, 10.9), (70, -118, 12.4), (-71, -40, 14.0), (71, -40, 10.5), (-71, 10, 6.0), (71, 5, 3.6), (8, 20, 1.6), (-12, 18, 1.5), (-36, 21, 2.2), (28, 8, 2.6)]

STREAM = {"width": 2.2, "water_width": 2.6, "depth": 0.32,
          "points": [(31, -94.5, 8.9), (28.6, -86, 8.0), (28, -73.5, 6.85), (31, -58, 5.6), (29.6, -42, 4.4), (30, -16, 2.75), (34, 0, 1.6), (37, 10, 0.5), (38, 16, -0.1)],
          "pond": {"x": 38.0, "z": 20.0, "rx": 6.2, "rz": 4.6, "bed": -0.55, "rim": 0.6, "water": 0.28}}

# Decks over the stream. foot: how far the land reaches under each end; deck: width between the rails.
BRIDGES = [{"model": "bridge_stone", "x": 28.0, "z": -73.5, "yaw": 0.0, "y": 8.9, "deck": 3.0, "rise": 0.7, "foot": 1.4},
           {"model": "bridge_wood", "x": 30.0, "z": -16.0, "yaw": 0.0, "y": 5.1, "deck": 1.6, "rise": 0.0, "foot": 0.35}]

# --- walls that hold the slope: middle, side they face, length (even), height of the upper ground ---

WALLS = {
    "balcony_west": {"x": -8.0, "z": 0.0, "yaw": 0, "length": 8, "top": SQUARE},
    "balcony_east": {"x": 4.0, "z": 0.0, "yaw": 0, "length": 8, "top": SQUARE},
    "terrace_west": {"x": -9.6, "z": 10.0, "yaw": 0, "length": 12, "top": 3.4},
    "terrace_east": {"x": 4.6, "z": 10.0, "yaw": 0, "length": 10, "top": 3.4},
    "church_wall": {"x": -46.0, "z": -17.2, "yaw": 0, "length": 16, "top": CHURCH},
    "church_garden_high": {"x": -34.6, "z": -15.0, "yaw": 90, "length": 8, "top": 9.6},
    "church_garden_low": {"x": -29.8, "z": -18.0, "yaw": 90, "length": 14, "top": 7.5},
}


def _flight(model, x, z, toward, y):
    """A flight whose lower end is at (x, z), climbing towards the angle; returns its middle and its upper end."""
    long = {"stairs_4": 4.0, "stairs_2": 2.0}[model]
    a = math.radians(toward)
    dx, dz = math.sin(a), math.cos(a)
    return (model, x + dx * long / 2, z + dz * long / 2, toward + 180.0, y), (x + dx * long, z + dz * long, y + long / 2)


def _church_steps():
    points, flights = [(-16.8, -30.3, SQUARE)], []
    for model, turn, rest in (("stairs_4", -90, 1.6), ("stairs_4", -90, 2.0), ("stairs_4", -46.5, 1.6), ("stairs_2", -46.5, 1.2)):
        x, z, y = points[-1]
        a = math.radians(turn)
        points.append((x + math.sin(a) * rest, z + math.cos(a) * rest, y + 0.08))
        f, top = _flight(model, *points[-1][:2], turn, points[-1][2])
        flights.append(f)
        points.append(top)
    x, z, y = points[-1]
    points.append((x - 1.6, z + 1.3, CHURCH))
    return {"name": "church_steps", "title": "Pilgrims' Steps", "points": points, "flights": flights}


STAIRS = [
    {"name": "harbour_steps", "title": "Harbour Steps", "points": [(-2, 0, SQUARE), (-2, 4, 3.5), (-2, 10, 3.4), (-2, 14, 1.4)],
     "flights": [("stairs_4", -2, 2, 0, 3.5), ("stairs_4", -2, 12, 0, 1.4)]},
    _church_steps(),
]

_WEST = [(-0.1, -100), (-28, -102), (-50, -96), (-63.5, -78), (-67, -44), (-66, -10), (-63.5, 14), (-62.5, 38)]
_EAST = [(10.9, -100), (36, -102), (55, -95), (65.5, -76), (67, -34), (65.5, -4), (64, 16), (63.5, 38)]
TOWN_WALL = [(*a, *b) for line in (_WEST, _EAST) for a, b in zip(line, line[1:])]
# Closed: trees outside the gate, and the land behind the ends of the wall.
WOODS = [(-72.0, -120.0, -2.0, -102.7), (13.0, -120.0, 72.0, -102.7), (-72.0, 30.0, -63.3, 40.5), (64.3, 30.0, 72.0, 40.5)]

# --- buildings ---------------------------------------------------------------
# front, right, back, left: what leans on that side, in order ("_" leaves a metre free, "|" goes on beyond the door).
# flat: level all around, for back doors. y: only where the street before the door does not say it.


def B(title, model, x, z, yaw=0.0, **more):
    return {"title": title, "model": model, "x": float(x), "z": float(z), "yaw": float(yaw), **more}


BUILDINGS = {
    # At the gate
    "gate": B("Town Gate", "town_gate", 5.4, -100, 0, flat=True, y=10.6, front="barrel | bench"),
    "forge": B("Forge", "forge", -2.4, -89.2, 87, front="", left="firewood wheels_stacked barrel", back="sledge_logs firewood_low ivy_large"),
    "stable": B("Coaching Stable", "stable", 11.9, -90.2, -92, left="hay_pile trough_wood", right="hay_bale hay_bale", back="hay_sheaves _ wheel_broken"),
    "gate_well": B("Gate Well", "well", 11.5, -81, 30, y=9.85, free=True),
    # High Street, west side
    "cooper": B("Cooper's House", "house_stair", -3.5, -69, 88, right="barrels_open", left="firewood_roofed", back="ladder barrels_stack ivy_large"),
    "tailor": B("Tailor's House", "house_corner", -4.6, -56, 94, front="pot_topiary bed_lavender pot_topiary | bench pots_a", right="rose_bush_pink shrub_low", left="trellis_rose_cream herb_planter", back="patch_foxglove patch_daisy firewood patch_hollyhock_cream"),
    # High Street, east side
    "cobbler": B("Cobbler's House", "house_stone", 12.6, -64.6, -93, front="pot_marigold | bench tub_flowers pots_b", left="ivy_large trellis_ivy", right="bed_cottage bed_daisies", back="firewood garden_tools patch_poppy"),
    "widow": B("Rose Cottage", "cottage", 11.8, -53, -85, front="rose_bush_pink patch_lavender | patch_tulip pot_petunia", left="trellis_rose_pink patch_delphinium", right="trellis_rose_cream patch_marigold", back="patch_hollyhock_pink bench_back patch_hollyhock_cream"),
    # Woodcutters' Lane
    "woodcutter": B("Woodcutter's Yard", "woodcutter", -19, -86.2, -4),
    "wood_cottage": B("Woodcutter's Cottage", "cottage", -38, -84.4, 10, front="firewood_low pot_daisy | bench_log pot_marigold", right="firewood_roofed", left="garden_tools patch_foxglove", back="ladder firewood"),
    "weaver": B("Weaver's House", "house_thatched", -16.8, -69.6, 174, front="pot_lavender | patch_hollyhock_pink bench herb_planter_long", left="trellis_rose_pink _ patch_bluebell", right="patch_bluebell", back="patch_poppy _ tub_washing"),
    "herbalist": B("Herb Woman's Cottage", "cottage", -33.5, -69.0, 191, front="herb_planter pot_herbs | patch_lavender pot_herbs", left="trellis_ivy patch_herbs", right="ivy_large", back="bed_lavender herb_planter_long"),
    "vicarage": B("Vicarage", "cottage", -31.4, -52.5, 82, front="rose_bush_cream pot_tulip | patch_delphinium", left="trellis_rose_cream", right="ivy_small firewood_low", back="patch_foxglove bench_stone"),
    # Church Hill
    "church": B("St. Brannoc's Church", "church", -47, -43, 0, y=13.1, flat=True, front="urn_roses | urn_roses", left="ivy_large _ _ patch_bluebell", right="_ patch_foxglove _ ivy_large"),
    "lychgate": B("Churchyard Gate", "churchyard_gate", -47, -25, 0, y=13.0, free=True),
    # The square
    "town_hall": B("Town Hall", "town_hall", -9.6, -37.9, 0, flat=True, front="pot_topiary bench_back pot_topiary | pot_topiary bench_back pot_topiary", left="bed_tulips", right="bed_marigolds bed_daisies", back="firewood ivy_large | patch_foxglove ivy_large"),
    "tavern": B("The Leaning Mast (tavern)", "tavern", 17.0, -39, 0, flat=True, front="barrel pot_geranium _ pot_petunia", left="barrels_stack crates_a ivy_large", right="firewood_roofed ivy_large", back="firewood | crates_open"),
    "market_hall": B("Market Hall", "market_hall", -8, -20, 0, free=True, y=5.38),
    "fountain": B("Fountain", "fountain", 6.6, -20.5, 0, free=True, y=SQUARE),
    "chandler": B("Chandler's House", "house_terrace_b", -21.4, -23.2, 90, flat=True, front="pots_a", right="ivy_large trellis_rose_pink", back="tub_washing _ basket"),
    "baker_home": B("Baker's House", "house_terrace_a", -21.4, -17.2, 90, flat=True, front="pot_rose_cream", back="firewood_low"),
    "schoolhouse": B("School House", "house_terrace_b", -21.4, -11.2, 90, flat=True, front="tub_tulips", right="", left="ivy_large bed_marigolds", back="chopping_block"),
    "bakehouse": B("Bakehouse", "bakehouse", 21.2, -7.0, -90, front="| sacks_a _ _ basket_bread", back="firewood_roofed firewood", right="sacks_stack"),
    "alchemist": B("Alchemist's House", "house_tall", 21.4, -23.5, -86, front="pot_herbs | herb_planter", left="ivy_column", right="amphora_group herb_planter_long", back="crates_a"),
    # Below the square
    "carter": B("Carter's House", "house_stair", 8.9, 16.6, 86, buried=0.9, left="firewood_low", back="wheels_stacked"),
    "harbourmaster": B("Harbour Master's House", "house_tall", 3.7, 25.6, 2, front="| bench pot_geranium", right="lobster_pots buoys", back="ivy_large firewood_low"),
    # These two are low on purpose: over them one sees the church from the pier, and the sea from the balcony.
    "sailmaker": B("Sailmaker's Cottage", "cottage", -7.4, 25.6, -3, front="bench pot_petunia | rope_coil pots_a", left="trellis_rose_cream patch_pansy", right="ivy_small barrel", back="patch_marigold _ firewood_low"),
    "netmaker": B("Net Maker's Hut", "fisher_hut", -15.4, 26.2, 4, front="| fishing_net", left="buoys", right="lobster_pots", back="tub_washing baskets"),
    "warehouse": B("Harbour Warehouse", "warehouse", 25.4, 23.0, 0, flat=True, back="ivy_large | firewood ivy_small", front="crates_tall | sacks_stack", left="crates_a", right="crates_open barrels_open sacks_a"),
    "tannery": B("Tannery", "tannery", 52.6, 20.5, -90, front="tub_water | barrels_open", back="firewood_roofed firewood", right="barrel barrel"),
    "tannery_vats": B("Tanning pits", "tannery_vats", 46.9, 15.4, 90, free=True, y=1.0),
    # Fisher Lane and the western quay
    "sea_captain": B("Old Captain's House", "house_tall", -38.6, 1.4, 176, front="urn_geranium | bench", left="ivy_column patch_daisy", right="bed_lavender", back="firewood patch_foxglove"),
    "midwife": B("Midwife's Cottage", "cottage", -27.6, 3.8, 50, front="rose_bush_pink pot_tulip | patch_daisy pot_herbs", left="trellis_ivy", right="patch_bluebell trellis_rose_cream", back="firewood_roofed patch_hollyhock_pink"),
    "ropemaker": B("Rope Maker's House", "house_thatched", -34.6, 14.5, 82, front="barrel | rope_coil tub_flowers bench", left="trellis_rose_cream", right="ladder patch_daisy", back="firewood _ patch_hollyhock_cream"),
    "ferryman": B("Ferryman's Cottage", "cottage", -20.0, 16.2, -96, front="patch_poppy | pots_b", left="trellis_ivy", right="lobster_pots", back="tub_washing patch_marigold"),
    "hut_1": B("Fisher's Hut", "fisher_hut", -34.0, 26.6, 0, front="| lobster_pots", right="buoys", back="firewood_low"),
    "hut_2": B("Fisher's Hut", "fisher_hut", -41.6, 26.2, 6, front="| basket_fish stool", right="barrel barrel", back="ladder"),
    "hut_3": B("Fisher's Hut", "fisher_hut", -49.4, 26.6, -4, front="| fishing_net", right="lobster_pot lobster_pot", back="firewood_low"),
    "smokehouse": B("Smokehouse", "smokehouse", -56.6, 26.0, 0, right="firewood", left="firewood_low", front="| basket_fish"),
    "boathouse": B("Boathouse", "boathouse", -26.0, 43.2, 0, y=0.32, free=True),
    "crane": B("Harbour Crane", "harbour_crane", 13.4, 48.6, 0, y=0.02, free=True),
    "light": B("Harbour Light", "harbour_light", -35.6, 85.9, 45, y=0.45, free=True),
    # East of the stream
    "mill": B("Windmill", "mill", 57, -65, -30, back="wheel_broken sacks_stack"),
    "barn": B("Farm Barn", "barn", 56, -46.5, -95, front="hay_bale | wheelbarrow", left="hay_pile sledge", flat=True),
    "farmhouse": B("Farmhouse", "house", 53.6, -30.5, -84, front="tub_flowers | bed_poppies bench", left="trellis_ivy patch_bluebell", right="bed_cottage", back="firewood_roofed garden_tools"),
    "beekeeper": B("Beekeeper's Cottage", "cottage", 38.6, -8.0, 60, front="flower_sunflowers | patch_lavender", left="trellis_rose_pink", right="patch_poppy patch_daisy", back="firewood_low patch_delphinium"),
    # Over the stream
    "stone_bridge": B("Stone Bridge", "bridge_stone", 28, -73.5, 0, y=8.9, free=True),
    "foot_bridge": B("Miller's Footbridge", "bridge_wood", 30, -16, 0, y=5.1, free=True),
}
_cos, _sin = math.cos(math.radians(-30)), math.sin(math.radians(-30))
BUILDINGS["sails"] = B("Mill sails", "mill_sails", 57 + 3.35 * _sin, -65 + 3.35 * _cos, -30, free=True, y=None)

# --- fences: kind, corners, gates as (side, section) --------------------------

FENCES = {
    "churchyard": dict(kind="churchyard_wall", points=[(-48.6, -25), (-57, -25), (-57, -57), (-37, -57), (-37, -25), (-45.4, -25)]),
    "balcony_rail_west": dict(kind="railing_iron", points=[(-12.0, -0.75), (-3.8, -0.75)]),
    "balcony_rail_east": dict(kind="railing_iron", points=[(-0.2, -0.75), (8.0, -0.75)]),
    "terrace_rail_west": dict(kind="railing_iron", points=[(-15.6, 9.2), (-3.8, 9.2)]),
    "terrace_rail_east": dict(kind="railing_iron", points=[(-0.2, 9.2), (9.6, 9.2)]),
    "church_view": dict(kind="railing_iron", points=[(-54, -18.0), (-38, -18.0)]),
    "cobbler_garden": dict(kind="fence_picket", points=[(17.0, -69.6), (25.0, -69.6), (25.0, -59.6), (17.0, -59.6)], gates=((2, 3),)),
    "widow_garden": dict(kind="fence_wattle", points=[(15.4, -57.2), (24.6, -57.2), (24.6, -48.4), (15.0, -48.6)], gates=((2, 2),)),
    "tailor_garden": dict(kind="hedge", points=[(-9.2, -61.4), (-19.2, -61.4), (-19.2, -52.0), (-9.2, -50.8)], gates=((1, 2),)),
    "weaver_garden": dict(kind="fence_picket", points=[(-11.8, -72.0), (-9.4, -72.0), (-9.4, -63.2), (-22.4, -63.2), (-22.4, -72.0)], gates=((3, 0),)),
    "herb_garden": dict(kind="fence_wattle", points=[(-28.6, -70.4), (-27.6, -70.4), (-27.6, -60.0), (-39.6, -60.0), (-39.6, -70.4), (-37.6, -70.4)], gates=((1, 2),)),
    "wood_garden": dict(kind="fence_rail", points=[(-42.0, -86.0), (-52.0, -86.0), (-52.0, -76.4)], gates=()),
    "vicar_garden": dict(kind="wall_dry", points=[(-28.6, -48.0), (-28.6, -40.6), (-35.4, -40.6), (-35.4, -48.6)], gates=((0, 1),)),
    "paddock": dict(kind="fence_rail", points=[(15.4, -95.6), (25.0, -95.6), (24.0, -80.6), (16.8, -80.6)], gates=((2, 1),)),
    "hay_field": dict(kind="fence_rail", points=[(33.6, -78.6), (43.0, -77.4), (52.0, -75.2), (62.6, -75.2)], gates=((1, 1),)),
    "orchard": dict(kind="fence_wattle", points=[(35.0, -61.0), (43.6, -61.0), (44.0, -42.0), (41.4, -31.6), (35.0, -31.6)], gates=((1, 5),)),
    "farm_garden": dict(open_gates=True, kind="fence_picket", points=[(48.4, -24.6), (62.0, -24.6), (62.0, -6.0), (54.0, -6.0), (48.4, -15.4)], gates=((3, 2),), closed=True),
    "bee_garden": dict(kind="fence_rail", points=[(35.6, -3.0), (38.6, 4.6), (50.0, 4.0), (47.8, -2.6)], gates=((1, 3),)),
    "ropemaker_garden": dict(kind="fence_picket", points=[(-39.4, 9.0), (-50.0, 9.0), (-50.0, 19.4), (-39.4, 19.4)], gates=((2, 2),)),
    "captain_garden": dict(open_gates=True, kind="hedge", points=[(-43.2, -2.0), (-52.0, -1.0), (-52.0, 5.6), (-36.0, 7.4)], gates=((2, 4), (2, 5))),
    "quay_wall_1": dict(kind="wall_dry", points=[(-57.0, 37.9), (-31.0, 37.9)], gates=((0, 5),)),
    "quay_wall_2": dict(kind="wall_dry", points=[(-20.6, 37.9), (4.4, 37.9)], gates=((0, 4),)),
    "quay_wall_3": dict(kind="wall_dry", points=[(11.6, 37.9), (47.6, 37.9)], gates=((0, 0), (0, 11))),
    "ferry_garden": dict(kind="fence_wattle", points=[(-17.0, 12.2), (-6.4, 12.2), (-6.4, 19.0), (-16.8, 19.0)], gates=((1, 1),)),
}

# Open workshops whose model has no floor: trodden earth instead of grass.
EARTH_FLOORS = ["forge", "woodcutter"]

# Wild and planted flowers beside the lanes: every so many metres one of these.
VERGES = {"high": 13, "harbour": 6, "fisher": 6, "church": 6, "wood": 7, "vicar": 5, "bridge": 7, "mill": 4, "farm": 6, "foot": 6, "stream": 2.6}
BANK_PLANTS = ("rock", "rock_flat", "grass_tall", "grass_tall", "patch_bluebell", "bush", "patch_daisy", "grass_tall", "shrub_low", "patch_foxglove")
VERGE_PLANTS = ("patch_daisy", "patch_poppy", "patch_bluebell", "patch_lavender", "patch_foxglove", "patch_marigold", "patch_pansy", "patch_herbs", "patch_delphinium", "shrub_low", "shrub_round", "patch_tulip")

# Extra signs and hangings: building, model, side, place along the wall, height.
SIGNS = [
    ("cooper", "wall_lantern_wood", "right", -1.4, 2.3),
    ("tailor", "sign_tailor", "front", -1.2, 2.9), ("cobbler", "sign_cobbler", "front", -0.6, 2.75), ("alchemist", "sign_alchemist", "front", -0.2, 2.75),
    ("harbourmaster", "sign_harbour", "front", 0.7, 2.75), ("hut_1", "sign_fishmonger", "front", 0.2, 2.55),
    ("town_hall", "wall_banner_blue", "front", -4.1, 4.3), ("town_hall", "wall_banner_blue", "front", 4.1, 4.3),
    ("gate", "wall_banner_red", "front", -3.4, 5.0), ("gate", "wall_banner_red", "front", 4.0, 5.0),
    ("cobbler", "hanging_basket_red", "front", 4.3, 2.6), ("alchemist", "hanging_basket_purple", "front", 3.0, 2.6), ("harbourmaster", "hanging_basket_roses", "front", 3.0, 2.6),
    ("warehouse", "wall_banner_green", "front", 3.2, 6.6), ("ropemaker", "wall_lantern_wood", "front", 0.4, 2.7), ("farmhouse", "wall_lantern_wood", "front", 0.4, 2.7),
    ("weaver", "wall_lantern_iron", "front", 0.4, 2.7), ("herbalist", "wall_lantern_wood", "front", 1.1, 2.5),
]

# --- everything else: model, x, z, yaw, {more} --------------------------------

LOOSE = [
    # The market: a row of stalls before the hall, two more in the east
    ("stall_vegetables", -12.6, -14.2, 0), ("stall_baker", -8.5, -14.2, 2), ("market_stall", -4.4, -14.1, 0), ("stall_cloth", 13.7, -23.6, -90), ("stall_fish", 13.9, -9.6, -90),
    ("market_barrow_flowers", 11.0, -27.6, 200), ("market_barrow_fruit", -14.7, -8.9, 70),
    ("crates_open", -10.6, -14.6, 90), ("baskets", -14.9, -14.8, 40), ("sacks_open", -6.45, -15.2, 10), ("barrels_open", -2.2, -14.4, 80), ("crates_a", -11.0, -18.4, 95),
    ("sacks_a", -5.0, -21.6, 160), ("hand_cart_sacks", -12.3, -22.4, 78), ("hand_cart_barrels", 15.4, -19.3, 170), ("basket_fish", 13.2, -11.6, 0), ("bucket_water", 15.2, -11.7, 0),
    ("notice_board", 1.2, -29.8, 8), ("statue", -14.2, -28.0, 60), ("maypole", -10.8, -6.4, 0), ("sundial", 14.6, -28.6, 0),
    ("bench_stone", 6.6, -16.6, 180), ("bench_stone", 10.5, -20.5, 90), ("bench_stone", 2.7, -20.5, -90), ("bench_stone", 6.6, -24.4, 0),
    ("pot_topiary", 4.2, -23.0, 0), ("pot_topiary", 9.0, -23.0, 0), ("pot_topiary", 4.2, -18.0, 0), ("pot_topiary", 9.0, -18.0, 0),
    ("cat", -7.2, -17.2, 30), ("basket_apples", -13.9, -13.0, 0), ("bench_back", 15.9, -13.0, -90),
    ("lamp_double", -10.2, -1.35, 0), ("lamp_double", -4.2, -1.35, 0), ("lamp_double", 1.8, -1.35, 0), ("lamp_double", 7.8, -1.35, 0),
    ("bunting_lanterns", -10.2, -1.35, 0, {"y": SQUARE + 3.0}), ("bunting", -4.2, -1.35, 0, {"y": SQUARE + 3.0}), ("bunting_lanterns", 1.8, -1.35, 0, {"y": SQUARE + 3.0}),
    ("lamp_iron", -16.3, -27.7, 0), ("lamp_iron", 11.2, -31.0, 0), ("lamp_iron", 16.2, -14.2, -90), ("lamp_iron", -15.8, -8.4, 90), ("lamp_iron", 0.6, -25.6, 0),
    ("bunting", 1.4, -31.2, 0, {"y": SQUARE + 4.2, "stretch": 1.38}), ("bunting", 1.6, -63.0, 0, {"y": 8.35 + 4.4, "stretch": 1.16}),
    ("drain_round", 4.0, -34.0, 0, {"up": -0.01}), ("drain", 11.8, -1.6, 20, {"up": -0.01}), ("puddle", 9.6, -15.4, 20, {"up": 0.01}),
    # Gate
    ("signpost", 9.8, -96.2, -60), ("trough_stone", 13.6, -82.6, 60), ("hitching_rail", 8.7, -84.9, 0), ("bench_log", 8.4, -77.9, 180), ("buckets", 9.7, -82.4, 0),
    ("hay_wagon", 19.4, -90.0, 170), ("hay_rick_small", 22.6, -93.4, 0), ("trough_wood", 18.0, -84.2, 90), ("hitching_post", 21.8, -84.0, 0),
    ("barrels_a", 1.0, -96.4, 0), ("lamp_iron", 9.2, -95.0, 90), ("lamp_iron", 1.4, -95.2, 90), ("cart_ruts", 6.0, -105.0, 0, {"up": -0.02}), ("cart_ruts", 6.0, -108.4, 0, {"up": -0.02}),
    ("banner_red", 1.6, -103.4, 0), ("banner_red", 10.4, -103.4, 0),
    ("tub_water", -1.6, -82.6, 20), ("anvil", 0.6, -81.9, 30), ("hand_cart", -5.4, -82.2, 80), ("crates_a", -8.6, -82.4, 0),
    # Between the houses of the High Street
    ("shrub_flowering", 10.2, -71.4, 0), ("bench_log", 8.0, -71.6, -90), ("crates_a", 13.6, -71.0, 0), ("tub_flowers", 0.9, -63.0, 0), ("bench_back", -0.4, -63.2, 90), ("rose_bush_cream", -3.0, -62.8, 0),
    ("tree", 0.0, -48.9 - 0.4, 0), ("bench_back", 1.4, -48.4, 90), ("patch_tulip", 0.6, -51.4 + 0.6, 0), ("tub_tulips", 8.6, -58.4, 0), ("rose_bush_pink", 9.6, -58.0, 0), ("vase_tall", 8.6, -48.0, 0), ("shrub_round", -0.8, -43.4, 0), ("patch_lavender", 1.4, -42.8, 0),
    ("bed_marigolds", 2.0, -37.4, 90), ("bench_back", 1.8, -34.6, 90), ("patch_daisy", 8.6, -42.4, 0),
    # Woodcutters' Lane
    ("sledge_logs", -10.8, -86.4, 10), ("chopping_block", -27.6, -84.4, 0), ("firewood_roofed", -28.6, -88.6, 90), ("firewood_roofed", -28.6, -91.2, 90), ("wheelbarrow", -30.6, -82.6, 30),
    ("hay_wagon_empty", -47.0, -81.6, 80), ("tree_oak", -47.5, -91.5, 20), ("tree_conifer", -56, -93, 0, {"scale": 1.3}), ("tree_conifer", -52, -96, 40, {"scale": 1.1}),
    ("tree_conifer", -61.0, -88.5, 70, {"scale": 1.2}), ("tree", -57.5, -82.5, 0), ("tree_conifer", -30.5, -95.5, 0, {"scale": 1.2}), ("tree_conifer", -24.6, -96.4, 0), ("tree", -40, -95.8, 0),
    ("tree_oak", -10.5, -95.0, 100), ("tree_conifer", -62.0, -76.0, 0, {"scale": 1.25}), ("tree", -45.5, -65.5, 60), ("bush", -43.0, -63.2, 0), ("rock", -54.4, -88.4, 0), ("rock_flat", -59.6, -70.6, 40),
    ("bench_log", -47.8, -75.6, 150), ("beehive", -44.8, -88.4, 0), ("row_carrots", -46.0, -78.8, 0),
    # The gardens behind the High Street
    ("tree_apple", 21.6, -66.6, 0), ("row_cabbages", 19.0, -62.0, 0), ("row_carrots", 22.2, -62.0, 0), ("bench", 19.2, -68.6, 0), ("dovecote", 23.6, -69.0 + 6.0, 0),
    ("bed_cottage", 18.0, -56.0, 0), ("bed_round", 20.6, -52.6, 0), ("bird_bath", 17.2, -52.6, 0), ("bench_back", 23.4, -52.4, -90), ("bed_poppies", 18.6, -49.4, 180), ("tree_plum", 22.6, -55.4, 0),
    ("urn_roses", -13.8, -56.6, 0), ("bed_tulips", -13.8, -59.9, 0), ("bed_lavender", -13.8, -53.2, 180), ("bench_stone", -17.8, -56.4, 90), ("tree_plum", -17.4, -59.4, 0), ("rose_bush_cream", -11.0, -59.8, 0),
    ("row_carrots", -13.4, -64.4, 0), ("chicken_coop", -20.9, -70.8, 90), ("chickens", -19.6 - 1.4, -67.0, 0),
    ("patch_herbs", -30.0, -62.0, 0), ("patch_lavender", -32.2, -61.6, 0), ("patch_foxglove", -34.4, -61.8, 0), ("patch_herbs", -36.6, -62.0, 30), ("patch_marigold", -38.2, -64.0, 0), ("row_carrots", -30.4, -65.0, 90),
    ("herb_planter", -36.6, -64.6, 0), ("sundial", -33.4, -63.6, 0),
    ("tree_apple", -31.6, -44.4, 40), ("bed_cottage", -32.4, -41.8, 0), ("bench_back", -33.8, -45.0, 90), ("bed_blue", -29.6, -41.9, 0), ("beehives", -34.5, -42.4, 90),
    ("tree", -13.6, -49.4, 0), ("bush", -17.6, -44.8, 0), ("shrub_flowering", -7.0, -48.6, 0), ("tree_oak", -30.4, -34.9, 0), ("shrub_round", -22.0, -45.0, 0), ("shrub_round", -20.0, -34.6, 0),
    ("patch_bluebell", -25.0, -35.4, 0), ("patch_foxglove", -23.0, -37.0, 0), ("rock_flat", -26.6, -40.6, 0), ("patch_daisy", -18.8, -47.6, 0), ("tree_apple_young", -28.4, -57.4, 0),
    # The tavern's yard
    ("hay_wagon_empty", 21.6, -45.9, 86), ("laundry", 16.6, -47.2, 0), ("hitching_rail", 9.4, -45.4, 90),
    ("table_round", 10.6, -34.6, 0), ("table_round", 13.4, -31.9, 60), ("tub_flowers", 24.9, -33.4, 0), ("barrel", 25.0, -36.2, 0),
    # The backs of the western row
    ("laundry", -28.0, -21.0, 90), ("row_cabbages", -28.2, -13.8, 90), ("bench", -28.7, -17.2, 90), ("pots_b", -25.9, -25.6, 90), ("tree_apple_young", -27.6, -10.0, 0),
    ("bed_poppies", -32.2, -12.0, 90), ("bed_daisies", -32.2, -14.6, 90), ("bed_lavender", -32.2, -17.4, 90), ("tree_plum", -32.2, -21.4, 0), ("shrub_flowering", -38.6, -12.6, 0), ("rose_bush_pink", -37.0, -15.2, 0),
    # Church Hill
    ("bench_back", -51.0, -19.2, 180), ("bench_back", -41.0, -19.2, 180), ("tree_oak", -55.0, -22.0 + 0.2, 0, {"scale": 0.9}), ("lamp_iron", -49.6, -23.6, 0), ("lamp_iron", -44.4, -23.6, 0), ("urn_geranium", -45.6, -18.7, 0), ("urn_geranium", -46.9, -18.7, 0),
    ("bed_round", -41.4, -28.6, 0), ("bench_stone", -52.8, -27.4, 0), ("tree_conifer", -55.4, -54.8, 0, {"scale": 1.2}), ("tree_conifer", -38.6, -55.2, 60, {"scale": 1.1}), ("tree", -39.0, -47.6, 0), ("bench_stone", -40.0, -40.0, -90),
    ("rose_bush_cream", -44.4, -27.0, 0), ("rose_bush_pink", -49.6, -27.0, 0), ("wheelbarrow_soil", -54.6, -47.0, 20), ("garden_tools", -52.4, -51.4, -90), ("bench_log", -62.3, -35.0, 90),
    ("shrub_flowering", -50.0, -14.6, 0), ("patch_poppy", -46.4, -13.6, 0), ("patch_daisy", -43.0, -14.2, 0), ("patch_poppy", -53.0, -13.2, 0), ("rose_bush_cream", -40.0, -14.6, 0), ("tree_apple", -47.0, -10.2, 0), ("tree_plum", -38.6, -10.4, 0), ("bed_cottage", -45.6, 2.6, 0), ("bench_back", -50.6, 2.0, 90), ("bird_bath", -47.6, 0.6, 0), ("bed_tulips", -47.0, 5.0, 180),
    ("tree", -62.6, -4.4, 0), ("rock", -58.6, -4.0, 0), ("bush", -54.0, -3.6, 0), ("tree_oak", -56.4, 2.6, 0), ("tree_conifer", -61.6, 4.0, 0), ("hay_rick", -58.0, 9.0, 0), ("hay_rick_small", -55.0, 11.6, 0), ("hay_sheaves", -60.8, 13.0, 0),
    # Sea Terrace
    ("bench_back", -10.6, 1.6, 0), ("bench_back", -6.2, 1.6, 0), ("bench_back", 2.0, 1.6, 0), ("bench_back", 6.0, 1.6, 0), ("bed_round", -8.4, 5.3, 0), ("bed_round", 4.2, 5.3, 0),
    ("tree_plum", -12.2, 6.6, 0), ("shrub_round", -4.6, 7.8, 0), ("shrub_round", 0.7, 7.8, 0), ("bed_tulips", -12.0, 8.3, 180), ("bed_marigolds", -7.6, 8.5, 180), ("bed_lavender", 3.6, 8.5, 180), ("bed_blue", 7.0, 8.3, 180), ("urn_roses", -4.4, 1.4, 0), ("urn_roses", 0.4, 1.4, 0),
    ("ivy_hanging", -8.0, 0.45, 0, {"y": SQUARE - 0.1}), ("ivy_hanging", 5.6, 0.45, 0, {"y": SQUARE - 0.1}), ("ivy_large", -12.4, 10.45, 0, {"y": 1.42}), ("ivy_large", 7.0, 10.45, 0, {"y": 1.42}), ("trellis_rose_pink", -6.0, 10.45, 0, {"y": 1.42}), ("trellis_rose_cream", 1.6, 10.45, 0, {"y": 1.42}),
    # Behind the harbour houses
    ("row_cabbages", -14.8, 14.4, 0), ("row_beans", -14.8, 17.4, 0), ("row_pumpkins", -9.2, 17.2, 0), ("chicken_coop", -8.4, 13.8, 0), ("chickens", -11.6, 15.0, 0),
    ("net_rack", 2.6, 15.0, 90), ("fishing_net", 3.8, 17.2, 0), ("fish_rack", 1.6, 19.2, 0), ("hand_cart", 4.0, 12.6, 100), ("tree_plum", -11.4, 22.6, 0), ("fish_rack", -11.4, 28.2, 0),
    ("row_cabbages", -47.6, 11.6, 90), ("row_cabbages", -45.6, 11.6, 90), ("row_carrots", -47.6, 15.4, 90), ("row_pumpkins", -45.4, 15.4, 90), ("scarecrow", -43.4, 17.0, 60), ("tree_apple", -47.6, 18.2 - 0.4, 0), ("flower_sunflowers", -41.6, 9.9, 0),
    # The green between bakehouse and pond
    ("laundry", 22.4, 7.6, 70), ("tree_apple", 27.6, 11.4, 30), ("bed_daisies", 21.0, 1.6, 0), ("shrub_flowering", 28.2, -2.6, 0), ("dovecote", 24.6, 5.0, 0), ("tree_plum", 23.4, -0.6 - 0.8, 0), ("bed_cottage", 20.2, 13.4, -70),
    # The Quay
    ("hand_cart_sacks", -17.6, 30.6, 80), ("crates_a", -9.6, 36.2, 0), ("lobster_pots", -13.8, 36.4, 0), ("sacks_a", -18.4, 36.0, 0), ("barrels_open", 29.8, 30.4, 0), ("barrels_a", -38.2, 30.0, 0), ("anchor_leaning", 33.8, 37.4, 180), ("crates_tall", -56.0, 30.2, 0),
    ("quay_crane", 19.4, 35.8, 0), ("harbour_goods", 22.6, 36.4, 180), ("crates_tall", 16.6, 35.8, 10), ("barrels_a", 24.8, 36.0, 0), ("hand_cart_barrels", 20.2, 31.4, 95), ("bollard_rope", 12.2, 36.6, 0), ("bollard_iron", 4.0, 36.6, 0),
    ("bollard_rope", -2.4, 36.7, 90), ("bollard_iron", -9.0, 36.6, 0), ("bollard_iron", -15.4, 36.6, 0), ("bollard_iron", 28.6, 36.7, 0), ("bench", -5.6, 36.5, 180), ("bench", -12.2, 36.5, 180), ("bench_back", 32.4, 36.7, 180),
    ("lamp_iron", 5.2, 36.6, 0), ("lamp_iron", 10.8, 36.6, 0), ("lamp_iron", -7.0, 36.6, 0), ("lamp_iron", -20.8, 36.6, 0), ("lamp_iron", 26.8, 36.6, 0), ("lamp_iron", -37.8, 36.5, 0), ("lamp_iron", 40.4, 36.6, 0), ("lamp_low", 52.0, 36.2, 0),
    ("stall_fish", 0.4, 29.9 + 0.2, 0, {"scale": 0.96}), ("fish_rack", -37.8, 28.2, 0), ("fish_rack", -45.6, 28.0, 0), ("gear_rack", -30.2, 26.4, 0), ("boat_trailer", -31.6, 36.0, -80),
    ("boat", -31.6, 36.0, -80, {"up": 0.82}), ("net_rack", -43.2, 36.4, 4), ("anchor", 0.8, 36.4, 40), ("lobster_pots", -47.4, 35.8, 0), ("harbour_goods", -52.4, 36.4, 180), ("fish_rack", -53.0, 29.6, 90), ("cat", -40.2, 30.2, 100),
    ("boat_upturned", 34.6, 29.6, 86), ("bush", 31.8, 26.8, 0), ("fishing_net", 38.4, 36.2, 0), ("signpost", 5.0, 36.6, 0), ("bush", 37.4, 24.8, 0), ("baskets", 41.6, 27.4, 0), ("patch_marigold", 40.8, 23.6, 0), ("rock_flat", 34.6, 24.6, 30), ("grass_tall", 41.4, 20.8, 0), ("grass_tall", 25.6, 21.4, 0), ("grass_tall", 26.2, 15.0, 0), ("bush", 37.2, 13.4, 0), ("rock", 38.8, 16.6, 0, {"scale": 0.5}), ("urn_geranium", 7.6, 29.8, 0), ("banner_blue", 5.9, 37.6, 0), ("banner_blue", 10.1, 37.6, 0),
    # Tannery and pond
    ("tannery_frames", 47.4, 27.0, 0, {"group": "prop"}), ("tannery_frames", 47.4, 25.0, 0, {"group": "prop"}), ("tub_water", 45.2, 21.6, 0), ("barrels_a", 53.0, 28.6, 0), ("bench_log", 34.0, 25.4, 190),
    ("tree", 31.2, 19.6 - 2.4, 0), ("shrub_low", 33.4, 14.0, 0), ("bush", 43.2, 9.4, 0), ("rock_flat", 32.6, 22.6, 0), ("rock", 43.4, 24.4, 0), ("tree_oak", 61.8, 24.6, 0, {"scale": 0.9}), ("tree", 62.4, 8.8, 0), ("rock_flat", 62.0, 31.2, 0),
    # Farm
    ("row_cabbages", 53.4, -21.4, 0), ("row_cabbages", 56.0, -21.4, 0), ("row_cabbages", 58.6, -21.4, 0), ("row_carrots", 53.4, -18.4, 0), ("row_carrots", 56.0, -18.4, 0), ("row_carrots", 58.6, -18.4, 0), ("row_pumpkins", 54.4, -15.0, 0),
    ("row_pumpkins", 57.4, -15.0, 0), ("row_beans", 55.0, -11.6, 0), ("row_beans", 58.0, -11.6, 0), ("scarecrow", 60.6, -16.6, -40), ("flower_sunflowers", 60.4, -23.4, 0), ("flower_sunflowers", 58.4, -7.4, 0), ("flower_sunflowers", 60.4, -7.6, 0), ("wheelbarrow_vegetables", 51.4, -20.4, 160),
    ("tub_water", 50.4, -17.4, 0), ("tree_apple", 38.2, -57.4, 0), ("tree_plum", 38.0, -51.6, 40), ("tree_apple", 38.6, -46.0, 90), ("tree_plum", 38.4, -40.4, 0), ("tree_apple", 37.6, -34.8, 0), ("tree_apple_young", 42.0, -54.4, 0), ("tree_apple_young", 41.6, -48.6, 0), ("tree_apple_young", 41.0, -37.4, 0),
    ("ladder", 39.4, -57.0, 90), ("basket_apples", 40.4, -46.6, 0), ("basket_apples", 40.6, -58.6, 0), ("beehives", 40.6, 1.6, 20), ("beehives", 44.0, 1.2, 0), ("patch_lavender", 42.4, -1.4, 0), ("patch_poppy", 45.6, -1.2, 0), ("patch_delphinium", 38.6, 0.4, 0), ("bed_lavender", 46.6, 2.6, 0), ("tree_apple", 48.4, 7.4, 0),
    ("hay_bale", 60.4, -40.4, 10), ("hay_bale", 60.2, -39.0, 60), ("hay_wagon", 55.4, -39.6, 95), ("trough_stone", 49.7, -36.8, 90), ("chicken_coop", 60.8, -37.0, -90), ("chickens", 58.8, -37.4, 0), ("chickens", 51.4, -41.2, 120), ("doghouse", 49.4, -25.4 - 0.7, -80), ("hay_rick", 61.0, -54.0, 0), ("hay_rick_small", 58.4, -55.0, 0),
    ("hay_rick", 45.0, -84.0, 0), ("hay_rick", 52.4, -88.4, 0), ("hay_sheaves", 48.6, -82.4, 0), ("hay_sheaves", 42.0, -88.0, 0), ("hay_sheaves", 47.4, -90.4, 0), ("hay_sheaves", 56.4, -84.0, 0), ("hay_sheaves", 39.0, -82.8, 0), ("hay_wagon", 50.8, -79.6, 80), ("scarecrow", 44.4, -93.0, 20),
    ("tree_oak", 58.8, -93.6, 0), ("tree", 38.6, -95.4, 0), ("tree_conifer", 62.2, -82.0, 0), ("sacks_a", 53.6, -62.4, 60), ("wheels_stacked", 60.6, -61.0, 0), ("hand_cart_sacks", 52.4, -56.4, 200), ("bench", 60.6, -68.0, -30), ("bush", 53.0, -70.4, 0),
    ("tree", 41.0, -23.6, 0), ("bush", 41.2, -26.4, 0), ("bench_log", 42.0, -20.6, 0), ("tree_conifer", 62.0, 0.2, 0), ("bush", 53.6, 10.4, 0),
    # Along the stream
    ("rock", 32.6, -95.8, 0), ("rock_tall", 30.2, -96.8, 20), ("rock_flat", 28.4, -95.0, 70), ("rock", 33.2, -92.6, 200), ("bush", 26.0, -78.6, 0), ("bush", 33.4, -67.6, 0), ("tree", 26.0, -63.6 - 1.2, 0), ("rock_flat", 34.0, -60.8 + 2.4, 0),
    ("tree", 26.0, -28.6, 0), ("bush", 33.6, -23.8, 0), ("rock", 26.8, -9.6, 0), ("rock_flat", 32.8, 5.8, 30), ("bush", 29.6, 2.4, 0), ("tree_oak", 24.8, 5.6, 0), ("bench_back", 24.6, 1.6 - 0.8, 60), ("tub_washing", 26.6, -12.6, 0), ("shrub_flowering", 21.4, 10.4, 0),
]
_SCATTER = [  # Graves: rows that are not quite straight.
    (("gravestone_round", "gravestone_cross", "gravestone_slab")[(i * 7 + j * 5) % 3], x + 0.25 * math.sin(i * 3 + j), z + 0.3 * math.sin(i + 2 * j), 90 * side + 6 * math.sin(5 * i + j), {"group": "building", "y": None})
    for side, xs in ((1, (-55.2, -53.4)), (-1, (-40.6, -38.6))) for i, x in enumerate(xs) for j, z in enumerate((-31, -33.4, -35.8, -38.2, -43.0, -45.4)) if not (side < 0 and j > 2)]
LOOSE += _SCATTER + [("flowers_red" if k % 2 else "flowers_blue", g[1] + (0.7 if g[1] < -47 else -0.7), g[2], 40 * k) for k, g in enumerate(_SCATTER) if k % 3 != 1]
