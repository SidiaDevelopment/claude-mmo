//! The sea at a beach with a pier and boats, for the water. Everything stands where
//! `tools/blender/shore_layout.json` says; the sea is towards +Z.

use engine::{
    boat_rim, load_gltf, load_gltf_marks, Animator, Camera, Color, Context, Floating, Hull, Light,
    LocalLight, Mark, Mat4, Mesh, MeshData, Mooring, PlayMode, PointLight, Shore, Vec2, Vec3,
    Water, WaterObstacle, WaterQuality, Wind,
};

use crate::options::Options;
use crate::Scene;

/// What `beach.height.json` says.
const MIN: Vec2 = Vec2::new(-60.0, 0.0);
const MAX: Vec2 = Vec2::new(60.0, 76.0);
const HEIGHTS: (f32, f32) = (-6.5, 0.5);
const LEVEL: f32 = -0.6;
/// How deep the boats lie, and from their water line up to the rim.
const DRAFT: f32 = 0.2;
const RIM: f32 = 0.42;

type Failure = Box<dyn std::error::Error + Send + Sync>;

struct Boat {
    mesh: Mesh,
    rim: Vec<Vec3>,
    outline: Option<WaterObstacle>,
    floating: Floating,
}

/// How much foam and spray there is at a model, if it stands in the water.
fn hit_by_waves(name: &str) -> Option<(f32, f32)> {
    match name {
        "breakwater" | "rock" | "rock_flat" | "rock_ledge" | "sea_rock" | "sea_rock_flat" => {
            Some((1.0, 1.0))
        }
        "beach_stones" => Some((0.6, 0.15)),
        "pier" | "shore_posts" => Some((0.9, 0.0)),
        _ => None,
    }
}

pub struct Beach {
    /// With where they stand.
    things: Vec<(Mesh, Vec<Mat4>)>,
    boats: Vec<Boat>,
    figure: (engine::AnimatedModel, Animator),
    water: Option<Water>,
    flames: Vec<Vec3>,
    lights: Vec<LocalLight>,
    options: Options,
}

impl Beach {
    pub fn new(ctx: &Context, options: &Options) -> Result<Self, Failure> {
        let models = options.assets.join("models");
        let path = |name: &str| models.join(format!("{name}.gltf"));
        let list = options.assets.join("../tools/blender/shore_layout.json");
        let mut things: Vec<(String, Mesh, Vec<Mat4>)> = Vec::new();
        let mut boats: Vec<(String, Vec3, f32)> = Vec::new();
        // One thing in each line: `["pier", 8.0, 0.0, 8.0, 0.0, 1.0],`.
        for line in std::fs::read_to_string(list)?.lines() {
            let line = line.trim_end_matches([',', ']', '}']);
            let Some((name, numbers)) = line.trim_start_matches(['[', '"']).split_once("\", ")
            else {
                continue;
            };
            let numbers: Vec<f32> = numbers.split(", ").flat_map(str::parse).collect();
            let [x, y, z, degrees, scale] = numbers[..] else {
                continue;
            };
            let (place, yaw) = (Vec3::new(x, y, z), degrees.to_radians());
            if name == "boat" || name == "boat_sail" {
                boats.push((name.into(), place, yaw));
                continue;
            }
            let at = Mat4::from_translation(place)
                * Mat4::from_rotation_y(yaw)
                * Mat4::from_scale(Vec3::splat(scale));
            match things.iter_mut().find(|t| t.0 == name) {
                Some((.., places)) => places.push(at),
                None => things.push((name.into(), ctx.load_model(path(name))?, vec![at])),
            }
        }
        let mut obstacles = Vec::new();
        for (name, _, places) in &things {
            let Some((foam, spray)) = hit_by_waves(name) else {
                continue;
            };
            let model = load_gltf(path(name))?;
            for at in places {
                obstacles.extend(WaterObstacle::from_mesh(&model, *at, LEVEL, foam, spray));
            }
        }
        let mut things: Vec<_> = things.into_iter().map(|(_, m, p)| (m, p)).collect();
        // The town, and the ground further out.
        let plain = |x: f32, z: f32, color: Color| {
            let place = Mat4::from_scale(Vec3::new(x, 1.0, z));
            ctx.create_mesh(&MeshData::plane(1.0).transformed(place).colored(color))
        };
        let land = plain(1200.0, 400.0, Color::linear(0.10, 0.17, 0.05))?;
        let floor = plain(1200.0, 600.0, Color::linear(0.42, 0.33, 0.21))?;
        let at = |x: f32, y: f32, z: f32| Mat4::from_translation(Vec3::new(x, y, z));
        things.push((land, vec![at(0.0, 0.0, -200.0)]));
        things.push((
            floor,
            vec![at(0.0, -6.35, 375.0) * Mat4::from_rotation_x(0.02).transpose()],
        ));

        // The pier has its lanterns and mooring posts marked.
        let pier = Vec3::new(8.0, 0.0, 8.0);
        let marks = load_gltf_marks(path("pier"))?;
        let on_pier = |begin: &str| -> Vec<Vec3> {
            let these = marks.iter().filter(|m| m.name.starts_with(begin));
            these.map(|m| m.position() + pier).collect()
        };
        let (flames, posts) = (on_pier("lantern_"), on_pier("moor_"));
        let boats = boats.into_iter().map(|(name, place, yaw)| {
            let data = load_gltf(path(&name))?;
            let marks = load_gltf_marks(path(&name))?;
            let floats = marks.iter().filter(|m| m.name.starts_with("float_"));
            let hull = Hull::on_floats(floats.map(Mark::position), DRAFT, DRAFT + RIM);
            let mut floating = Floating::new(hull, place.x, place.z, yaw);
            if let Some(ring) = marks.iter().find(|m| m.name == "moor") {
                let on_hull = ring.position();
                let bow = Mat4::from_translation(place) * Mat4::from_rotation_y(yaw);
                let bow = bow.transform_point3(on_hull);
                let distance = |p: &Vec3| p.distance(bow);
                let post = posts
                    .iter()
                    .copied()
                    .min_by(|a, b| distance(a).total_cmp(&distance(b)));
                floating = floating.moored(Mooring {
                    post: post.unwrap_or(bow),
                    on_hull,
                    rope: post.map_or(1.0, |p| distance(&p)) + 0.5,
                });
            }
            Ok::<_, Failure>(Boat {
                outline: WaterObstacle::from_rim(&boat_rim(&data), 0.6),
                rim: boat_rim(&data),
                mesh: ctx.create_mesh(&data)?,
                floating,
            })
        });
        let boats = boats.collect::<Result<_, _>>()?;

        let shore = std::fs::read(models.join("beach.height.png"))?;
        let shore = Shore::from_height_map(&shore, (MIN, MAX), HEIGHTS, LEVEL)?;
        let water = Water {
            quality: options.water,
            level: LEVEL,
            sea_state: options.sea_state,
            // On shore, as the wind mostly is.
            direction: Some(Vec2::new(0.35, -1.0)),
            time: options.time.map(f64::from),
            shore: Some(shore.into()),
            obstacles: obstacles.into(),
            ..Water::default()
        };
        let model = ctx.load_animated_model(path("player"))?;
        let mut animator = model.animator();
        animator.play(&options.clip, PlayMode::Loop, 0.0);
        Ok(Self {
            things,
            boats,
            figure: (model, animator),
            water: (options.water != WaterQuality::Off).then_some(water),
            flames,
            lights: Vec::new(),
            options: options.clone(),
        })
    }
}

impl Scene for Beach {
    fn frame(&mut self, ctx: &mut Context) {
        let options = &self.options;
        let target = Vec3::new(options.target.0, options.look_at, options.target.1);
        let (sin, cos) = options.angle.to_radians().sin_cos();
        let (up, level) = options.pitch.to_radians().sin_cos();
        let offset = Vec3::new(sin * level, up, cos * level) * options.distance;
        let mut camera = Camera::look_at(target + offset, target);
        camera.far = 1500.0;
        ctx.set_camera(camera);
        ctx.set_light(Light {
            direction: options.sunbeam(),
            ..Light::default()
        });
        ctx.set_wind(Wind {
            time: options.time.map(f64::from),
            strength: options.wind,
            ..Wind::default()
        });
        ctx.set_water(self.water.clone());
        if self.lights.is_empty() && options.lamps {
            ctx.set_light_time(options.time.map(f64::from));
            let lights = self.flames.iter();
            self.lights = lights
                .map(|at| ctx.create_light(PointLight::lantern(*at)))
                .collect();
        }

        for (mesh, places) in &self.things {
            ctx.draw_instanced(mesh, places.iter().map(|at| (*at, Color::WHITE)));
        }
        let (waves, now) = (ctx.water_waves(), ctx.water_clock());
        for boat in &mut self.boats {
            let at = match &waves {
                Some(waves) => boat.floating.follow(waves, now),
                None => {
                    let place = boat.floating.place();
                    Mat4::from_translation(Vec3::new(place.x, LEVEL, place.y))
                }
            };
            ctx.draw(&boat.mesh, at, Color::WHITE);
            ctx.keep_dry(&boat.rim, at);
            if let Some(outline) = &boat.outline {
                ctx.water_obstacle(outline, at);
            }
        }
        let (model, animator) = &mut self.figure;
        match options.time {
            Some(time) => animator.seek(time),
            None => animator.update(ctx.frame_dt()),
        }
        let turn = Mat4::from_rotation_y(options.figure.2.to_radians());
        let place = Vec3::new(options.figure.0, options.figure.1, options.figure.3);
        ctx.draw_animated(
            model,
            animator,
            Mat4::from_translation(place) * turn,
            Color::WHITE,
        );
    }
}
