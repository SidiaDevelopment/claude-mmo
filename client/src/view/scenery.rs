//! Everything of a map that does not move. Obstacles are drawn exactly as
//! large as their collision shape, so what you see is what blocks you; only
//! tree crowns, high above the characters, are wider.

use std::path::Path;

use engine::{Color, Context, Mat4, Mesh, MeshData, ModelError, Ray, Vec3};
use gamedata::{MapDef, Obstacle};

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
    /// Merged ground, border, walls, trunks and grass.
    solid: Mesh,
    crowns: Vec<Crown>,
    tree: Mesh,
    forest: Vec<(Mat4, Color, Vec3)>,
}

impl Scenery {
    pub fn new(ctx: &Context, assets: &Path, map: &MapDef) -> Result<Self, ModelError> {
        let mut random = Scatter(0x9e37_79b9);
        let mut solid = ground(map);
        solid.append(&border(map, &mut random));
        solid.append(&grass(map, &mut random));
        let mut crowns = Vec::new();
        for obstacle in &map.obstacle {
            match obstacle {
                Obstacle::Box {
                    center: [x, z],
                    half_extents: [hx, hz],
                    height,
                } => {
                    let size = Vec3::new(hx * 2.0, *height, hz * 2.0);
                    let at = Mat4::from_translation(Vec3::new(*x, 0.0, *z));
                    solid.append(&stone_blocks(size, &mut random).transformed(at));
                }
                Obstacle::Cylinder {
                    center: [x, z],
                    radius,
                    height,
                } => {
                    let at = Vec3::new(*x, 0.0, *z);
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
            solid: ctx.create_mesh(&solid)?,
            crowns,
            tree: ctx.load_model(assets.join("models/tree.gltf"))?,
            forest: forest(map, &mut random),
        })
    }

    /// `subject` is what the camera looks at and must stay visible.
    pub fn draw(&self, ctx: &mut Context, subject: Vec3) {
        ctx.draw(&self.solid, Mat4::IDENTITY, Color::WHITE);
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
        for (transform, tint, position) in &self.forest {
            if position.distance(Vec3::new(eye.x, 0.0, eye.z)) > 4.0 {
                ctx.draw(&self.tree, *transform, *tint);
            }
        }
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
        let map = &data.maps[&data.game.world.start_map];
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
