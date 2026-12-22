//! Everything of a map that does not move. Obstacles are drawn exactly as
//! large as their collision shape, so what you see is what blocks you; only
//! tree crowns and roofs, high above the characters, are wider.

use std::path::Path;

use engine::{Color, Context, Mat4, Mesh, MeshData, ModelError, Ray, Vec3};
use gamedata::{MapDef, Obstacle};

use super::atmosphere::Look;
use super::{raycast, Scatter};

/// Ground and forest continue this far outside the playable area.
const SURROUNDINGS: f32 = 70.0;
const CROWN_WIDTH: f32 = 2.3;

struct Crown {
    mesh: Mesh,
    transform: Mat4,
    /// Its extent, to hide it while it covers the player.
    base: Vec3,
    radius: f32,
    height: f32,
}

pub struct Scenery {
    look: Look,
    /// Merged ground, border, walls, trunks and grass.
    solid: Mesh,
    crowns: Vec<Crown>,
    models: Vec<(Mesh, Vec<(Mat4, Color)>)>,
    tree: Mesh,
    forest: Vec<(Mat4, Color, Vec3)>,
}

impl Scenery {
    pub fn new(ctx: &Context, assets: &Path, map: &MapDef) -> Result<Self, ModelError> {
        let mut random = Scatter(0x9e37_79b9);
        let mut solid = ground(map);
        if map.safe {
            solid.append(&paving(map, &mut random));
        }
        solid.append(&border(map, &mut random));
        solid.append(&grass(map, &mut random));
        let mut crowns = Vec::new();
        let (mut houses, mut wells) = (Vec::new(), Vec::new());
        let house = ctx.load_model(assets.join("models/house.gltf"))?;
        let well = ctx.load_model(assets.join("models/well.gltf"))?;
        for obstacle in &map.obstacle {
            match obstacle {
                Obstacle::Box {
                    center: [x, z],
                    half_extents: [hx, hz],
                    height,
                } => {
                    let at = Mat4::from_translation(Vec3::new(*x, 0.0, *z));
                    // People live where it is safe; outside are ruins.
                    if map.safe {
                        let size = Vec3::new(*hx, *height, *hz);
                        houses.push((at * fit_house(&house, size), Color::WHITE));
                        continue;
                    }
                    let size = Vec3::new(hx * 2.0, *height, hz * 2.0);
                    solid.append(&stone_blocks(size, &mut random).transformed(at));
                }
                Obstacle::Cylinder {
                    center: [x, z],
                    radius,
                    height,
                } => {
                    let at = Vec3::new(*x, 0.0, *z);
                    if *height < 2.0 {
                        let width = well.bounds().1.x.max(0.1);
                        let size = Mat4::from_scale(Vec3::splat(radius / width));
                        wells.push((Mat4::from_translation(at) * size, Color::WHITE));
                        continue;
                    }
                    let trunk = MeshData::cylinder(*radius, *height * 0.8, 14)
                        .colored(Color::hex(0x7a5533))
                        .transformed(Mat4::from_translation(at));
                    solid.append(&trunk);
                    // Never lower than a character's head.
                    let from = (height * 0.5).max(2.6);
                    let crown = Crown {
                        mesh: ctx.create_mesh(&crown(*radius * CROWN_WIDTH, *height))?,
                        transform: Mat4::from_translation(at + Vec3::Y * from),
                        base: at + Vec3::Y * from,
                        radius: *radius * CROWN_WIDTH,
                        height: *height,
                    };
                    crowns.push(crown);
                }
            }
        }
        Ok(Self {
            look: Look::of(&map.key),
            solid: ctx.create_mesh(&solid)?,
            crowns,
            models: vec![(house, houses), (well, wells)],
            tree: ctx.load_model(assets.join("models/tree.gltf"))?,
            forest: forest(map, &mut random),
        })
    }

    /// `subject` is what the camera looks at and must stay visible.
    pub fn draw(&self, ctx: &mut Context, subject: Vec3) {
        // Every frame: this way the login screen gets its own back as well.
        self.look.apply(ctx);
        ctx.draw(&self.solid, Mat4::IDENTITY, Color::WHITE);
        for (model, places) in &self.models {
            ctx.draw_instanced(model, places.iter().copied());
        }
        let eye = ctx.camera().position;
        let to_subject = subject - eye;
        let distance = to_subject.length();
        let sight = Ray {
            origin: eye,
            direction: to_subject.normalize_or(Vec3::Y),
        };
        for crown in &self.crowns {
            let hit = raycast::cylinder(&sight, crown.base, crown.radius, crown.height);
            if hit.is_none_or(|d| d > distance) {
                ctx.draw(&crown.mesh, crown.transform, Color::WHITE);
            }
        }
        let under_eye = Vec3::new(eye.x, 0.0, eye.z);
        let trees = self.forest.iter();
        let trees = trees.filter(|(_, _, position)| position.distance(under_eye) > 4.0);
        ctx.draw_instanced(&self.tree, trees.map(|(at, tint, _)| (*at, *tint)));
    }
}

fn ground(map: &MapDef) -> MeshData {
    let size = [map.max[0] - map.min[0], map.max[1] - map.min[1]];
    let center = Vec3::new(
        (map.min[0] + map.max[0]) * 0.5,
        0.0,
        (map.min[1] + map.max[1]) * 0.5,
    );
    // Squares of 4 m, aligned with the map's border.
    let largest = size[0].max(size[1]) + 2.0 * SURROUNDINGS;
    let cells = ((largest / 8.0).ceil() as u32) * 2;
    MeshData::checker_plane(
        cells as f32 * 4.0,
        cells,
        Color::hex(0x6f9a55),
        Color::hex(0x6a9450),
    )
    .transformed(Mat4::from_translation(center))
}

/// Half width and depth of the house model's walls, and the height of its
/// roof. The roof reaches farther out.
const HOUSE_WALLS: Vec3 = Vec3::new(5.0, 6.32, 4.0);

/// Scales the house so that its walls are the obstacle's.
fn fit_house(house: &Mesh, size: Vec3) -> Mat4 {
    let height = house.bounds().1.y.max(0.1);
    Mat4::from_scale(Vec3::new(
        size.x / HOUSE_WALLS.x,
        size.y.max(height * 0.75) / height,
        size.z / HOUSE_WALLS.z,
    ))
}

/// A square of flagstones in the middle of a town, and a way to each portal.
fn paving(map: &MapDef, random: &mut Scatter) -> MeshData {
    const STONE: f32 = 1.1;
    let middle = Vec3::new(map.spawn[0], 0.0, map.spawn[1]);
    let ways: Vec<Vec3> = map
        .portal
        .iter()
        .map(|p| Vec3::new(p.center[0], 0.0, p.center[1]))
        .collect();
    let paved = |at: Vec3| {
        let near_way = ways.iter().any(|end| {
            let along = *end - middle;
            let part = (at - middle).dot(along) / along.length_squared().max(1.0);
            at.distance(middle + along * part.clamp(0.0, 1.0)) < 2.3
        });
        near_way || at.distance(middle) < 11.0
    };
    let mut mesh = MeshData::default();
    let (nx, nz) = (
        ((map.max[0] - map.min[0]) / STONE) as u32,
        ((map.max[1] - map.min[1]) / STONE) as u32,
    );
    for ix in 0..nx {
        for iz in 0..nz {
            let at = Vec3::new(
                map.min[0] + (ix as f32 + 0.5) * STONE,
                0.0,
                map.min[1] + (iz as f32 + 0.5) * STONE,
            );
            // A ragged edge looks laid by hand.
            let ragged = Vec3::new(random.range(-0.8, 0.8), 0.0, random.range(-0.8, 0.8));
            let shade = random.range(0.8, 1.0);
            if !paved(at + ragged) {
                continue;
            }
            let size = Vec3::new(STONE - 0.06, 0.03, STONE - 0.06);
            let stone = MeshData::cuboid(size)
                .colored(Color::hex(0xa39a86).scaled(shade))
                .transformed(Mat4::from_translation(at));
            mesh.append(&stone);
        }
    }
    mesh
}

/// A low wall just outside the playable rectangle.
fn border(map: &MapDef, random: &mut Scatter) -> MeshData {
    const THICKNESS: f32 = 0.7;
    const HEIGHT: f32 = 1.0;
    let [x0, z0] = map.min;
    let [x1, z1] = map.max;
    let (cx, cz) = ((x0 + x1) * 0.5, (z0 + z1) * 0.5);
    let along_x = Vec3::new(x1 - x0 + 2.0 * THICKNESS, HEIGHT, THICKNESS);
    let along_z = Vec3::new(THICKNESS, HEIGHT, z1 - z0);
    let half = THICKNESS * 0.5;
    let mut mesh = MeshData::default();
    for (size, x, z) in [
        (along_x, cx, z0 - half),
        (along_x, cx, z1 + half),
        (along_z, x0 - half, cz),
        (along_z, x1 + half, cz),
    ] {
        let at = Mat4::from_translation(Vec3::new(x, 0.0, z));
        mesh.append(&stone_blocks(size, random).transformed(at));
    }
    mesh
}

/// A solid of the given size that looks built from stone blocks: the outside
/// is flush, only the shade differs from block to block.
fn stone_blocks(size: Vec3, random: &mut Scatter) -> MeshData {
    let count = |length: f32, block: f32| (length / block).round().max(1.0) as u32;
    let rows = count(size.y, 0.5);
    let (nx, nz) = (count(size.x, 1.0), count(size.z, 1.0));
    let block = Vec3::new(size.x / nx as f32, size.y / rows as f32, size.z / nz as f32);
    let mut mesh = MeshData::default();
    for row in 0..rows {
        for ix in 0..nx {
            for iz in 0..nz {
                let inside = ix > 0 && ix + 1 < nx && iz > 0 && iz + 1 < nz && row + 1 < rows;
                if inside {
                    continue;
                }
                let shade = random.range(0.72, 1.0);
                let color = Color::hex(0x9a9488).scaled(shade);
                let at = Vec3::new(
                    (ix as f32 + 0.5) * block.x - size.x * 0.5,
                    row as f32 * block.y,
                    (iz as f32 + 0.5) * block.z - size.z * 0.5,
                );
                mesh.append(
                    &MeshData::cuboid(block)
                        .colored(color)
                        .transformed(Mat4::from_translation(at)),
                );
            }
        }
    }
    mesh
}

/// Three stacked cones, standing on y = 0.
fn crown(radius: f32, height: f32) -> MeshData {
    let mut mesh = MeshData::default();
    for (i, color) in [0x2f6b35u32, 0x37793d, 0x418a47].into_iter().enumerate() {
        let i = i as f32;
        let cone = MeshData::cone(radius * (1.0 - 0.22 * i), height * 0.5, 10)
            .colored(Color::hex(color))
            .transformed(Mat4::from_translation(Vec3::Y * height * 0.24 * i));
        mesh.append(&cone);
    }
    mesh
}

/// Small tufts, to see one's own movement on the grass.
fn grass(map: &MapDef, random: &mut Scatter) -> MeshData {
    let area = (map.max[0] - map.min[0]) * (map.max[1] - map.min[1]);
    let count = (area / 9.0).min(6000.0) as u32;
    let mut mesh = MeshData::default();
    for _ in 0..count {
        let at = Vec3::new(
            random.range(map.min[0], map.max[0]),
            0.0,
            random.range(map.min[1], map.max[1]),
        );
        let color = Color::hex(0x66904a).scaled(random.range(0.8, 1.35));
        let mut tuft = MeshData::default();
        for _ in 0..3 {
            let angle = random.angle();
            let side = Vec3::new(angle.cos(), 0.0, angle.sin()) * 0.05;
            let tip = Vec3::new(
                random.range(-0.12, 0.12),
                random.range(0.16, 0.32),
                random.range(-0.12, 0.12),
            );
            tuft.push_triangle([-side, side, tip]);
            tuft.push_triangle([side, -side, tip]);
        }
        // Lit like the ground it stands on, not like a dark little wall.
        for vertex in &mut tuft.vertices {
            vertex.normal = [0.0, 1.0, 0.0];
        }
        mesh.append(&tuft.colored(color).transformed(Mat4::from_translation(at)));
    }
    mesh
}

/// Trees outside the border: the world visibly ends there.
fn forest(map: &MapDef, random: &mut Scatter) -> Vec<(Mat4, Color, Vec3)> {
    const FROM: f32 = 8.0;
    let mut trees = Vec::new();
    while trees.len() < 420 {
        let x = random.range(map.min[0] - SURROUNDINGS, map.max[0] + SURROUNDINGS);
        let z = random.range(map.min[1] - SURROUNDINGS, map.max[1] + SURROUNDINGS);
        let outside = (map.min[0] - x)
            .max(x - map.max[0])
            .max(map.min[1] - z)
            .max(z - map.max[1]);
        // Dense near the border, sparse far away.
        if outside < FROM || random.unit() < outside / SURROUNDINGS * 0.8 {
            continue;
        }
        let position = Vec3::new(x, 0.0, z);
        let transform = Mat4::from_translation(position)
            * Mat4::from_rotation_y(random.angle())
            * Mat4::from_scale(Vec3::splat(random.range(1.0, 1.8)));
        let tint = Color::WHITE.scaled(random.range(0.75, 1.1));
        trees.push((transform, tint, position));
    }
    trees
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn walls_have_exactly_the_size_of_the_obstacle() {
        let size = Vec3::new(4.0, 3.0, 6.0);
        let (lo, hi) = stone_blocks(size, &mut Scatter(7)).bounds().unwrap();
        let half = Vec3::new(2.0, 0.0, 3.0);
        assert!((lo + half).length() < 1e-4, "{lo}");
        assert!((hi - half - Vec3::Y * 3.0).length() < 1e-4, "{hi}");
    }

    #[test]
    fn the_border_starts_where_the_playable_area_ends() {
        let data = crate::game::testing::data();
        let map = &data.maps["meadow"];
        for v in &border(map, &mut Scatter(7)).vertices {
            let [x, _, z] = v.position;
            let inside = x > map.min[0] + 1e-3
                && x < map.max[0] - 1e-3
                && z > map.min[1] + 1e-3
                && z < map.max[1] - 1e-3;
            assert!(!inside, "{x} {z}");
        }
    }
}
