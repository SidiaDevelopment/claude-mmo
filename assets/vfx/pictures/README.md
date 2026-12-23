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
| `slash.png` | 1024 x 256 | Sword trail: a thin bright line near the tip, a softer body towards the base, breaking up into streaks towards the tail. | u along the trail: 0 at the blade (brightest, after a fade-in over the first 2.5 %), 1 at the faded tail. v along the blade: 0 at its base, 1 at its tip (the bright line is at v = 0.87). | no |
| `beam.png` | 256 x 1024 | Beam of energy: bright core, soft falloff to both sides, faint streaks along it. | u across the beam (core at 0.5), v along it; scroll v to make it flow. | in v |
| `wave.png` | 1024 x 256 | Cross-section of an expanding wave front: a sharp bright leading edge and a long streaked tail. | u around the wave, v from the inside (0, end of the tail) to the outside (1); the leading edge is at v = 0.885. | in u |
| `noise_cloud.png` | 512 x 512 | Soft billowing clouds, full range from black to white. | Any; scroll or distort with it. | in u and v |
| `noise_fire.png` | 512 x 512 | Flame-like noise with more contrast, its shapes stretched along v. | v is the direction the flames rise in; scroll v. | in u and v |
| `noise_cells.png` | 512 x 512 | Cells with bright borders, like energy or cracks. | Any. | in u and v |
| `noise_streaks.png` | 512 x 512 | Long streaks along v. | v along the streaks; scroll v. | in u and v |
