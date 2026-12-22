//! For the calculated sky: metal and rough things in the open, the same in a
//! dark shed, and hills of different heights in the fog.

use engine::{
    AmbientCube, Appearance, Camera, Color, Context, Detail, Light, Mat4, Material, Mesh, MeshData,
    ModelError, TextureData, Vec3,
};

use crate::options::Options;
use crate::surface::ball;
use crate::Scene;

pub struct Outdoors {
    /// With their places.
    things: Vec<(Mesh, Mat4, Appearance)>,
    options: Options,
}

impl Outdoors {
    pub fn new(ctx: &Context, options: &Options) -> Result<Self, ModelError> {
        let at = |x: f32, y: f32, z: f32| Mat4::from_translation(Vec3::new(x, y, z));
        let model = |name: &str| ctx.load_model(options.assets.join("models").join(name));
        let (barrel, lamp) = (model("barrel.gltf")?, model("lamp_post.gltf")?);
        let ground =
            MeshData::checker_plane(600.0, 200, Color::hex(0x6f9a55), Color::hex(0x668f4e));
        let mut things = vec![
            (
                ctx.create_mesh(&ground)?,
                Mat4::IDENTITY,
                Color::WHITE.into(),
            ),
            (barrel.clone(), at(-2.6, 0.0, 1.0), Color::WHITE.into()),
            (lamp, at(-4.2, 0.0, 0.4), Color::WHITE.into()),
        ];

        let shiny = |color: Color, roughness, metallic| {
            let material = Material {
                detail: Detail {
                    roughness,
                    metallic,
                    ..Detail::default()
                },
                ..Material::new(TextureData::white())
            };
            ctx.create_mesh(&ball(0.32).colored(color).textured(material))
        };
        let steel = Color::linear(0.75, 0.76, 0.78);
        let red = Color::linear(0.5, 0.06, 0.04);
        for i in 0..6 {
            let (x, roughness) = (-1.6 + 0.75 * i as f32, 0.2 * i as f32);
            for (color, metallic, y) in [(red, 0.0, 0.35), (steel, 1.0, 1.05)] {
                let ball = shiny(color, roughness, metallic)?;
                things.push((ball, at(x, y, 0.0), Color::WHITE.into()));
            }
        }

        // Open to the front. The left one has baked light, which knows that it is
        // dark inside; for the right one nobody has said so.
        let wall = |size: Vec3, middle: Vec3| {
            let wall = MeshData::cuboid(size).colored(Color::hex(0x9a8a72));
            Ok::<_, ModelError>((ctx.create_mesh(&wall)?, middle))
        };
        let shed = [
            wall(Vec3::new(3.0, 2.6, 0.2), Vec3::new(0.0, 0.0, -1.5))?,
            wall(Vec3::new(0.2, 2.6, 3.0), Vec3::new(-1.5, 0.0, 0.0))?,
            wall(Vec3::new(0.2, 2.6, 3.0), Vec3::new(1.5, 0.0, 0.0))?,
            wall(Vec3::new(3.4, 0.2, 3.4), Vec3::new(0.0, 2.6, 0.0))?,
        ];
        let mirror = shiny(steel, 0.15, 1.0)?;
        let [dim, dark] = [0.12, 0.05].map(|c| Color::linear(c, c * 0.9, c * 0.75));
        let inside = AmbientCube::new([dark, dark, dark, dark, dim, dark]);
        for (x, look) in [
            (-2.4, Color::WHITE.lit_by(inside)),
            (1.6, Color::WHITE.into()),
        ] {
            let place = at(x, 0.0, -4.0);
            for (wall, middle) in &shed {
                things.push((wall.clone(), place * at(middle.x, middle.y, middle.z), look));
            }
            things.push((barrel.clone(), place * at(-0.6, 0.0, -0.6), look));
            things.push((mirror.clone(), place * at(0.5, 0.35, -0.4), look));
        }

        let hill = ctx.create_mesh(&MeshData::sphere(1.0, 64).colored(Color::hex(0x5c7a48)))?;
        for (x, z, wide, high) in [
            (-60.0, -90.0, 35.0, 14.0),
            (10.0, -130.0, 45.0, 26.0),
            (85.0, -120.0, 40.0, 60.0),
            (-120.0, -60.0, 40.0, 40.0),
            (60.0, 90.0, 40.0, 30.0),
        ] {
            let place = at(x, -high, z) * Mat4::from_scale(Vec3::new(wide, high, wide));
            things.push((hill.clone(), place, Color::WHITE.into()));
        }
        Ok(Self {
            things,
            options: options.clone(),
        })
    }
}

impl Scene for Outdoors {
    fn frame(&mut self, ctx: &mut Context) {
        let options = &self.options;
        let target = Vec3::new(options.target.0, options.look_at, options.target.1);
        let (sin, cos) = options.angle.to_radians().sin_cos();
        let (up, level) = options.pitch.to_radians().sin_cos();
        let offset = Vec3::new(sin * level, up, cos * level) * options.distance;
        ctx.set_camera(Camera::look_at(target + offset, target));
        ctx.set_light(Light {
            direction: options.sunbeam(),
            ..Light::default()
        });
        for (mesh, place, look) in &self.things {
            ctx.draw(mesh, *place, *look);
        }
    }
}
