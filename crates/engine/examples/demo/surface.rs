//! Normal maps, highlights and displaced ground, with pictures that are made
//! here: a paved path through grass, balls from smooth to matte, a wall, a blade
//! and a figure in armour.

use std::f32::consts::{PI, TAU};
use std::sync::Arc;

use engine::{
    load_animated_gltf, AnimatedModel, Animator, Camera, Color, Context, Detail, Displacement,
    HeightMap, Layer, Light, Mat4, Material, Mesh, MeshData, ModelError, NormalMap, PlayMode,
    TextureData, Vec3, Vertex,
};

use crate::options::Options;
use crate::Scene;

/// Pixels along one side of all pictures.
const SIDE: u32 = 512;
/// Metres along one side of a piece of ground, and how many of them there are
/// with small triangles.
const TILE: f32 = 4.0;
const DENSE: i32 = 6;
/// Metres that the picture of the stones covers.
const PAVED: f32 = 2.0;

type Picture = Arc<TextureData>;

pub struct Surface {
    ground: Vec<Mesh>,
    /// With their places.
    things: Vec<(Mesh, Mat4)>,
    figure: AnimatedModel,
    wolf: AnimatedModel,
    animators: [Animator; 2],
    options: Options,
}

impl Surface {
    pub fn new(ctx: &Context, options: &Options) -> Result<Self, ModelError> {
        let model = |name: &str| load_animated_gltf(options.assets.join("models").join(name));
        let stones = Maps::new(cobble, 0.05, PAVED)?;
        let bricks = Maps::new(brick, 0.012, 1.0)?;

        let mut figure = model("player.gltf")?;
        for vertex in &mut figure.mesh.vertices {
            let [x, y, _] = vertex.position;
            vertex.uv = [x * 2.0, y * 2.0];
        }
        figure.mesh.textured.clear();
        figure.mesh = figure.mesh.textured(Material {
            detail: Detail {
                normal: bricks.normal(),
                roughness: 0.35,
                metallic: 1.0,
                ..Detail::default()
            },
            ..Material::new(TextureData::white())
        });
        let figure = ctx.create_animated_model(&figure)?;
        let wolf = ctx.create_animated_model(&model("wolf.gltf")?)?;
        let animators = [&figure, &wolf].map(|model| {
            let mut animator = model.animator();
            animator.play(&options.clip, PlayMode::Loop, 0.0);
            animator
        });

        Ok(Self {
            ground: ground(ctx, options, &stones)?,
            things: things(ctx, &stones, &bricks)?,
            figure,
            wolf,
            animators,
            options: options.clone(),
        })
    }
}

impl Scene for Surface {
    fn frame(&mut self, ctx: &mut Context) {
        for animator in &mut self.animators {
            match self.options.time {
                Some(time) => animator.seek(time),
                None => animator.update(ctx.frame_dt()),
            }
        }
        let target = Vec3::new(self.options.target.0, 0.4, self.options.target.1);
        let (sin, cos) = self.options.angle.to_radians().sin_cos();
        let (up, level) = self.options.pitch.to_radians().sin_cos();
        let offset = Vec3::new(sin * level, up, cos * level) * self.options.distance;
        ctx.set_camera(Camera::look_at(target + offset, target));
        let (up, level) = self.options.sun.0.to_radians().sin_cos();
        let (sin, cos) = self.options.sun.1.to_radians().sin_cos();
        ctx.set_light(Light {
            direction: -Vec3::new(sin * level, up, cos * level),
            ..Light::default()
        });

        for mesh in &self.ground {
            ctx.draw(mesh, Mat4::IDENTITY, Color::WHITE);
        }
        for (mesh, place) in &self.things {
            ctx.draw(mesh, *place, Color::WHITE);
        }
        let at = |x, z| Mat4::from_translation(Vec3::new(x, 0.0, z));
        let [figure, wolf] = &self.animators;
        ctx.draw_animated(&self.figure, figure, at(-0.5, 0.9), Color::WHITE);
        ctx.draw_animated(&self.wolf, wolf, at(1.0, 1.2), Color::WHITE);
    }
}

fn things(ctx: &Context, stones: &Maps, bricks: &Maps) -> Result<Vec<(Mesh, Mat4)>, ModelError> {
    let at = |x: f32, y: f32, z: f32| Mat4::from_translation(Vec3::new(x, y, z));
    let mut things = Vec::new();
    let mut add = |data: MeshData, place| -> Result<(), ModelError> {
        things.push((ctx.create_mesh(&data)?, place));
        Ok(())
    };
    let red = Color::linear(0.5, 0.06, 0.04);
    let gold = Color::linear(1.0, 0.7, 0.3);
    for (metallic, color, y) in [(0.0, red, 0.35), (1.0, gold, 1.0)] {
        for i in 0..6 {
            let detail = Detail {
                roughness: 0.1 + 0.18 * i as f32,
                metallic,
                ..Detail::default()
            };
            let material = Material {
                detail,
                ..Material::new(TextureData::white())
            };
            let x = -2.0 + 0.7 * i as f32;
            let ball = ball(0.3).colored(color).textured(material);
            add(ball, at(x, y, -1.6))?;
        }
    }
    // The same bumps again, mirrored.
    let bumpy = ball(0.5).textured(stones.material());
    add(bumpy.clone(), at(2.6, 0.5, 0.2))?;
    let mirror = Mat4::from_scale(Vec3::new(-1.0, 1.0, 1.0));
    add(bumpy.transformed(mirror), at(3.8, 0.5, 0.2))?;

    let mut wall = MeshData::default();
    let corner = |x: f32, y: f32| Vec3::new(x, y, 0.0);
    wall.push_quad([
        corner(-2.5, 0.0),
        corner(2.5, 0.0),
        corner(2.5, 2.2),
        corner(-2.5, 2.2),
    ]);
    for vertex in &mut wall.vertices {
        vertex.uv = [vertex.position[0], -vertex.position[1]];
    }
    add(wall.textured(bricks.material()), at(0.0, 0.0, -2.6))?;

    // A grid with holes.
    let bars = picture(|u, v| {
        let hole = (u * 8.0).fract() > 0.35 && (v * 8.0).fract() > 0.35;
        [0.7, 0.7, 0.72, if hole { 0.0 } else { 1.0 }]
    })?;
    let mut grid = MeshData::default();
    grid.push_quad([
        corner(-0.5, 0.0),
        corner(0.5, 0.0),
        corner(0.5, 1.4),
        corner(-0.5, 1.4),
    ]);
    for vertex in &mut grid.vertices {
        vertex.uv = [vertex.position[0], -vertex.position[1]];
    }
    let iron = Material {
        alpha_cutoff: Some(0.5),
        detail: Detail {
            roughness: 0.4,
            metallic: 1.0,
            ..Detail::default()
        },
        ..Material::new(bars)
    };
    add(grid.textured(iron), at(3.2, 0.0, -1.4))?;

    let steel = Material {
        detail: Detail {
            roughness: 0.3,
            metallic: 1.0,
            ..Detail::default()
        },
        ..Material::new(TextureData::white())
    };
    let blade = MeshData::tapered_box((0.12, 0.03), (0.05, 0.01), 1.1)
        .colored(Color::linear(0.6, 0.62, 0.65))
        .textured(steel);
    add(blade, at(-1.6, 0.0, 1.0) * Mat4::from_rotation_z(0.15))?;
    // As a game marks someone: just above the ground.
    let ring = MeshData::ring(0.55, 0.65, 48).colored(gold).glowing();
    add(ring, at(1.0, 0.03, 1.2))?;
    Ok(things)
}

/// Around the origin; its texture goes around it twice.
pub fn ball(radius: f32) -> MeshData {
    const AROUND: u32 = 64;
    const DOWN: u32 = 32;
    let mut mesh = MeshData::default();
    for j in 0..=DOWN {
        for i in 0..=AROUND {
            let (u, v) = (i as f32 / AROUND as f32, j as f32 / DOWN as f32);
            let (around, down) = ((u * TAU).sin_cos(), (v * PI).sin_cos());
            let normal = Vec3::new(around.0 * down.0, down.1, around.1 * down.0);
            mesh.vertices.push(Vertex {
                position: (normal * radius).to_array(),
                normal: normal.to_array(),
                color: Color::WHITE.to_array(),
                uv: [u * 2.0, v],
                ..Default::default()
            });
        }
    }
    for j in 0..DOWN {
        for i in 0..AROUND {
            let a = j * (AROUND + 1) + i;
            let below = a + AROUND + 1;
            mesh.indices
                .extend([a, below, below + 1, a, below + 1, a + 1]);
        }
    }
    mesh
}

/// Small triangles that are displaced near the origin, large ones around them.
fn ground(ctx: &Context, options: &Options, stones: &Maps) -> Result<Vec<Mesh>, ModelError> {
    let (metres, level) = options.relief;
    let grass = Maps::new(meadow, 0.02, 1.0)?;
    let coarse = Material {
        layers: vec![Layer {
            texture: stones.color.clone(),
            scale: 1.0 / PAVED,
            relief: 0.8,
            detail: Detail {
                height: Some(HeightMap {
                    texture: stones.height.clone(),
                    metres,
                    level,
                }),
                ..stones.detail()
            },
        }],
        detail: Detail {
            height: Some(HeightMap {
                texture: grass.height.clone(),
                metres: metres * 0.5,
                level,
            }),
            ..grass.detail()
        },
        ..Material::new(grass.color.clone())
    };
    let cells = (TILE / options.spacing).round().max(1.0);
    let dense = Material {
        displacement: Some(Displacement {
            spacing: TILE / cells,
            fade_start: options.fade.0,
            fade_end: options.fade.1,
        }),
        ..coarse.clone()
    };
    let mut meshes = Vec::new();
    let far = DENSE + 8;
    for z in -far / 2..far / 2 {
        for x in -far / 2..far / 2 {
            let near = |i: i32| (-DENSE / 2..DENSE / 2).contains(&i);
            let (material, cells) = if near(x) && near(z) {
                (&dense, cells as u32)
            } else {
                (&coarse, 8)
            };
            let tile = tile((x as f32 * TILE, z as f32 * TILE), cells);
            meshes.push(ctx.create_mesh(&tile.textured(material.clone()))?);
        }
    }
    Ok(meshes)
}

fn tile(corner: (f32, f32), cells: u32) -> MeshData {
    let mut mesh = MeshData::default();
    for j in 0..=cells {
        for i in 0..=cells {
            let along = |i: u32| i as f32 * TILE / cells as f32;
            let (x, z) = (corner.0 + along(i), corner.1 + along(j));
            mesh.vertices.push(Vertex {
                position: [x, 0.0, z],
                normal: [0.0, 1.0, 0.0],
                color: Color::WHITE.to_array(),
                uv: [x, z],
                layers: [3.2 - (x - 0.3 * (z * 0.5).sin()).abs(), 0.0],
                ..Default::default()
            });
        }
    }
    let side = cells + 1;
    for j in 0..cells {
        for i in 0..cells {
            let a = j * side + i;
            let below = a + side;
            mesh.indices
                .extend([below, below + 1, a + 1, below, a + 1, a]);
        }
    }
    mesh
}

/// Height, roughness and colour of a place in a picture.
type Pattern = fn(f32, f32) -> (f32, f32, [f32; 3]);

/// The pictures that belong together.
struct Maps {
    color: Picture,
    normal: Picture,
    roughness: Picture,
    height: Picture,
}

impl Maps {
    /// `metres`: from the lowest to the highest place; `size`: along one side.
    fn new(pattern: Pattern, metres: f32, size: f32) -> Result<Self, ModelError> {
        let step = 1.0 / SIDE as f32;
        let height = |u: f32, v: f32| pattern(u.rem_euclid(1.0), v.rem_euclid(1.0)).0;
        Ok(Self {
            color: picture(|u, v| {
                let [r, g, b] = pattern(u, v).2;
                [r, g, b, 1.0]
            })?,
            normal: picture(|u, v| {
                let slope = metres / (2.0 * step * size);
                let right = (height(u - step, v) - height(u + step, v)) * slope;
                // Green is up, V is down.
                let up = (height(u, v + step) - height(u, v - step)) * slope;
                let normal = Vec3::new(right, up, 1.0).normalize() * 0.5 + 0.5;
                [normal.x, normal.y, normal.z, 1.0]
            })?,
            roughness: picture(|u, v| [0.0, pattern(u, v).1, 0.0, 1.0])?,
            height: picture(|u, v| [pattern(u, v).0, 0.0, 0.0, 1.0])?,
        })
    }

    fn normal(&self) -> Option<NormalMap> {
        Some(NormalMap {
            texture: self.normal.clone(),
            scale: 1.0,
        })
    }

    fn detail(&self) -> Detail {
        Detail {
            normal: self.normal(),
            metallic_roughness: Some(self.roughness.clone()),
            ..Detail::default()
        }
    }

    fn material(&self) -> Material {
        Material {
            detail: self.detail(),
            ..Material::new(self.color.clone())
        }
    }
}

fn picture(pixel: impl Fn(f32, f32) -> [f32; 4]) -> Result<Picture, ModelError> {
    let pixels = (0..SIDE * SIDE).flat_map(|i| {
        let at = |i: u32| (i as f32 + 0.5) / SIDE as f32;
        pixel(at(i % SIDE), at(i / SIDE)).map(|c| (c * 255.0).round() as u8)
    });
    TextureData::new(SIDE, SIDE, pixels.collect()).map(Arc::new)
}

fn noise(x: i32, y: i32) -> f32 {
    ((x as f32 * 127.1 + y as f32 * 311.7).sin() * 43_758.547)
        .fract()
        .abs()
}

/// Between the values of `noise` at the corners of so many squares.
fn smooth_noise(u: f32, v: f32, squares: i32) -> f32 {
    let (x, y) = (u * squares as f32, v * squares as f32);
    let (i, j) = (x.floor() as i32, y.floor() as i32);
    let ease = |f: f32| f * f * (3.0 - 2.0 * f);
    let (fx, fy) = (ease(x.fract()), ease(y.fract()));
    let at = |i: i32, j: i32| noise(i.rem_euclid(squares), j.rem_euclid(squares));
    let mix = |a: f32, b: f32, f: f32| a + (b - a) * f;
    mix(
        mix(at(i, j), at(i + 1, j), fx),
        mix(at(i, j + 1), at(i + 1, j + 1), fx),
        fy,
    )
}

/// Round stones with joints of earth between them.
fn cobble(u: f32, v: f32) -> (f32, f32, [f32; 3]) {
    const STONES: i32 = 10;
    let (x, y) = (u * STONES as f32, v * STONES as f32);
    // Distance to the nearest and the second nearest middle of a stone.
    let (mut first, mut second, mut stone) = (9.0f32, 9.0f32, 0.0);
    for j in -1..=1 {
        for i in -1..=1 {
            let (cx, cy) = (x.floor() as i32 + i, y.floor() as i32 + j);
            let (kx, ky) = (cx.rem_euclid(STONES), cy.rem_euclid(STONES));
            let middle_x = cx as f32 + 0.5 + 0.5 * (noise(kx, ky) - 0.5);
            let middle_y = cy as f32 + 0.5 + 0.5 * (noise(ky + 31, kx) - 0.5);
            let distance = (x - middle_x).hypot(y - middle_y);
            if distance < first {
                (second, first, stone) = (first, distance, noise(kx + 7, ky + 13));
            } else {
                second = second.min(distance);
            }
        }
    }
    let inside = ((second - first) * 2.2).min(1.0);
    let round = inside * (2.0 - inside);
    let height = round * (0.8 + 0.2 * stone);
    let is_stone = ((inside - 0.08) * 8.0).clamp(0.0, 1.0);
    let gray = 0.45 + 0.25 * stone + 0.08 * smooth_noise(u, v, 64);
    let mix = |a: f32, b: f32| a + (b - a) * is_stone;
    let color = [
        mix(0.3, gray),
        mix(0.24, gray * 0.97),
        mix(0.18, gray * 0.92),
    ];
    (height, mix(1.0, 0.5 + 0.2 * stone), color)
}

fn brick(u: f32, v: f32) -> (f32, f32, [f32; 3]) {
    let row = (v * 6.0).floor();
    let across = u * 3.0 + (row % 2.0) * 0.5;
    let shade = noise((across.floor() as i32).rem_euclid(3), row as i32);
    let (x, y) = (across.fract(), (v * 6.0).fract());
    let edge = (x.min(1.0 - x) * 2.0).min(y.min(1.0 - y));
    let part = ((edge - 0.05) * 12.0).clamp(0.0, 1.0);
    let rough = smooth_noise(u, v, 48);
    let color = [0.62, 0.32, 0.24].map(|c| 0.55 + (c * (0.75 + 0.4 * shade) - 0.55) * part);
    (part * (0.8 + 0.2 * rough), 0.95 - 0.3 * part * shade, color)
}

fn meadow(u: f32, v: f32) -> (f32, f32, [f32; 3]) {
    let height = 0.6 * smooth_noise(u, v, 8) + 0.4 * smooth_noise(u, v, 48);
    let color = [0.30, 0.47, 0.20].map(|c| c * (0.7 + 0.5 * height));
    (height, 0.95, color)
}
