# Pictures of the visual effects

Written by `cargo run -p assetgen -- --vfx-pictures` (code in
`tools/assetgen/src/vfx`); do not edit them by hand. The same run always
gives the same files.

All are 8 bit grey, white on black, brightness stored as it is (not sRGB
colour): white is where the effect shows. The game multiplies the picture
by a colour and adds it as light. u runs to the right, v downwards (v = 0 is
the first row of the file). "Tiles" means the picture repeats without a
seam in that direction; everywhere else it is black at its border.

| File | Size | Shows | u and v | Tiles |
| --- | --- | --- | --- | --- |
| `rune_circle_a.png` | 1024 x 1024 | Magic circle: outer double ring with ticks, a band of 24 marks, a hexagram with dots, inner ring, hexagon and eye. | Flat on a square, centre in the middle; the circle is 0.9 of the half width. | no |
| `rune_circle_b.png` | 1024 x 1024 | Magic circle: three thin rings, radial ticks, a pentagram in a pentagon with small circles on the points, one mark in the middle. | As above; one point of the star at the top. | no |
| `rune_circle_c.png` | 1024 x 1024 | Magic circle: a wide band of 16 large marks between two rings, an eight-pointed star of two squares, a small circle with a cross. | As above. | no |
| `rune_circle_d.png` | 1024 x 1024 | Focusing ring like the reticle of a scope: two rings with ticks, 12 long spikes inwards, crosshair lines with range marks that stop before the centre. | As above. | no |
| `holy_circle.png` | 1024 x 1024 | Circle of the holy spell, softer glow: rings, a rosette of twelve petals, a sun with rays in the middle, four-pointed stars and dots around. | As above. | no |
| `glow.png` | 256 x 256 | Soft round glow, white in the middle, smooth to black. | Centre in the middle. | no |
| `ring_soft.png` | 512 x 512 | Soft thin ring at 0.72 of the half width. | Centre in the middle. | no |
| `flare.png` | 512 x 512 | Bright point with long thin rays left, right, up and down and shorter diagonal ones. | Centre in the middle. | no |
| `rays.png` | 1024 x 1024 | Burst of 96 thin rays of uneven length and brightness, fading outwards. | Centre in the middle. | no |
| `lightning_a.png`, `lightning_b.png`, `lightning_c.png` | 512 x 1024 | A bolt of lightning: one jagged bright line from the top to the bottom with five thinner branches that leave it downwards and fade. Three different bolts. | The bolt runs along v, from v = 0.08 down to v = 0.92; turn the surface to aim it. | no |
| `slash.png` | 1024 x 256 | Sword trail: a thin bright line near the tip, a softer body towards the base, breaking up into streaks towards the tail. | u along the trail: 0 at the blade (brightest, after a fade-in over the first 2.5 %), 1 at the faded tail. v along the blade: 0 at its base, 1 at its tip (the bright line is at v = 0.87). | no |
| `beam.png` | 256 x 1024 | Beam of energy: bright core, soft falloff to both sides, faint streaks along it. | u across the beam (core at 0.5), v along it; scroll v to make it flow. | in v |
| `wave.png` | 1024 x 256 | Cross-section of an expanding wave front: a sharp bright leading edge and a long streaked tail. | u around the wave, v from the inside (0, end of the tail) to the outside (1); the leading edge is at v = 0.885. | in u |
| `noise_cloud.png` | 512 x 512 | Soft billowing clouds, full range from black to white. | Any; scroll or distort with it. | in u and v |
| `noise_fire.png` | 512 x 512 | Flame-like noise with more contrast, its shapes stretched along v. | v is the direction the flames rise in; scroll v. | in u and v |
| `noise_cells.png` | 512 x 512 | Cells with bright borders, like energy or cracks. | Any. | in u and v |
| `noise_streaks.png` | 512 x 512 | Long streaks along v. | v along the streaks; scroll v. | in u and v |

## Magic circles in layers

Six designs, `a` to `f`, each as four pictures of 1024 x 1024 that an effect
lays on top of each other as flat quads of the same size and turns one by
one (one part locks in place while the others keep turning). Every layer is
centred and keeps to its own band of radii, glow included; the radius is a
fraction of the half width of the picture (1 is its edge). No line runs on
from one layer into the next, so they can turn against each other.

| Layer | File | Band of radii | Shows |
| --- | --- | --- | --- |
| core | `rune_<x>_core.png` | 0 to 0.25 | A filled glowing disc of radius 0.20, the same in all six; its halo is gone by 0.25. |
| inner | `rune_<x>_inner.png` | 0.28 to 0.52 | See below. |
| middle | `rune_<x>_middle.png` | 0.54 to 0.80 | See below. |
| outer | `rune_<x>_outer.png` | 0.87 to 0.98 | The outer ring. It is attached to nothing: from 0.80 to 0.87 every one of these pictures is black. |

| Design | Core | Inner | Middle | Outer |
| --- | --- | --- | --- | --- |
| `a` hexagram | Disc with a brighter rim. | 16 marks between two rings. | The six points of a hexagram between two rings, a small circle with a dot in each gap. | 64 small marks between a thin and a strong circle. |
| `b` pentagram | Disc with a small pentagram. | Two pentagons as a ten-pointed star, five dots on its points, a ring with 30 ticks. | A pentagon and the points of a pentagram on a ring, a small circle on each of the five points, pieces of a ring and diamonds between them. One point at the top. | Three thin circles, 90 ticks in the inner gap, 30 dots in the outer one. |
| `c` two squares | Disc with a bright rim and a small square. | Two squares as an eight-pointed star around two thin rings, eight dots. | A wide band of 16 large marks with dots between, two rings on each side. | A thin and a strong circle, 32 diamonds and 32 dots between. |
| `d` clockwork | Disc with a crosshair. | A ring with 12 teeth outwards, four strong arcs with a thin arc under each and dots in the gaps. | A dial: 72 ticks under the rim, 12 of them long, four bars with range marks, four heavy arcs between the bars. | A thin circle broken into eight pieces, a strong circle, 120 ticks between, every fifth longer. |
| `e` flower | Plain disc, the brightest. | Eight wide petals that overlap, on a ring, a dot on every tip. | Twelve petals that overlap to a lattice, on a ring, a diamond in every tip. | 48 beads (small circles) with dots between, between two thin circles. |
| `f` triangle | Disc with a triangle and a dot. | Six crescents, all open the same way round, dots between, between two thin rings. | The three points of a double triangle on a ring, a satellite of two circles and a dot in each of the three gaps, short arcs and dots beside them. | Three lines of 11 small marks between two circles, parted by three studs. |

`cargo run --release -p assetgen -- --vfx-rune-sheet <folder>` writes
coloured previews of the six designs (all layers together) into a folder,
for looking at; the game does not use them.
