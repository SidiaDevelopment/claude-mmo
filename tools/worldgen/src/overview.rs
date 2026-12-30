//! Pictures of the map from above, to look at it without the game.

use std::path::Path;

use anyhow::Context;
use gamedata::map::place::Placed;
use gamedata::{MapDef, Obstacle};

use crate::maths::mix;

struct Canvas {
    size: [usize; 2],
    min: [f64; 2],
    /// Pixels for a metre.
    scale: f64,
    pixels: Vec<[f64; 3]>,
}

impl Canvas {
    fn dot(&mut self, at: [f64; 2], radius: f64, color: [f64; 3], strength: f64) {
        let middle = [0, 1].map(|k| (at[k] - self.min[k]) * self.scale);
        let radius = (radius * self.scale).max(0.7);
        self.fill(middle, radius + 1.0, |x, z| {
            let away = (x - middle[0]).hypot(z - middle[1]);
            (away <= radius).then_some((color, strength))
        });
    }

    fn ring(&mut self, at: [f64; 2], radius: f64, color: [f64; 3]) {
        let middle = [0, 1].map(|k| (at[k] - self.min[k]) * self.scale);
        let radius = radius * self.scale;
        self.fill(middle, radius + 2.0, |x, z| {
            let away = (x - middle[0]).hypot(z - middle[1]);
            let strength = if (away - radius).abs() < 1.1 {
                0.95
            } else {
                0.22
            };
            (away < radius + 1.1).then_some((color, strength))
        });
    }

    fn fill(
        &mut self,
        middle: [f64; 2],
        reach: f64,
        what: impl Fn(f64, f64) -> Option<([f64; 3], f64)>,
    ) {
        let [x, z] = [0, 1].map(|k| {
            let low = (middle[k] - reach).floor().max(0.0) as usize;
            low..((middle[k] + reach).ceil().max(0.0) as usize).min(self.size[k])
        });
        for j in z {
            for i in x.clone() {
                if let Some((color, t)) = what(i as f64, j as f64) {
                    let pixel = &mut self.pixels[j * self.size[0] + i];
                    *pixel = [0, 1, 2].map(|c| mix(pixel[c], color[c], t));
                }
            }
        }
    }

    fn write(&self, path: &Path) -> anyhow::Result<()> {
        let file = std::fs::File::create(path).with_context(|| path.display().to_string())?;
        let [width, height] = self.size.map(|v| v as u32);
        let mut encoder = png::Encoder::new(std::io::BufWriter::new(file), width, height);
        encoder.set_color(png::ColorType::Rgb);
        encoder.set_depth(png::BitDepth::Eight);
        let bytes = self.pixels.iter().flatten().map(|v| (v * 255.0) as u8);
        let mut writer = encoder.write_header()?;
        writer.write_image_data(&bytes.collect::<Vec<u8>>())?;
        writer.finish()?;
        Ok(())
    }
}

/// `min` and `side`: which part of the map, in metres.
pub fn draw(
    map: &MapDef,
    min: [f64; 2],
    side: f64,
    pixels: usize,
    path: &Path,
) -> anyhow::Result<()> {
    let terrain = map.terrain.as_ref().context("the map is flat")?;
    let painted = map
        .scene
        .painted
        .as_ref()
        .context("the map has no pictures")?;
    let scale = pixels as f64 / side;
    let ground = &painted.ground;
    let mut canvas = Canvas {
        size: [pixels; 2],
        min,
        scale,
        pixels: Vec::new(),
    };
    for index in 0..pixels * pixels {
        let at = [index % pixels, index / pixels];
        let [x, z] = [0, 1].map(|k| (min[k] + at[k] as f64 / scale) as f32);
        let height = f64::from(ground.height_at(x, z));
        let [nx, ny, nz] = ground.normal_at(x, z).map(f64::from);
        let light = (nx * -0.55 + ny * 0.62 + nz * -0.55).max(0.0) * 1.25 + 0.22;
        let t = (height / 45.0).clamp(0.0, 1.0);
        let mut color = [mix(0.30, 0.62, t), mix(0.50, 0.60, t), mix(0.22, 0.38, t)];
        let (cobbles, earth) = painted.depths([x, z]);
        if earth > 0.0 {
            color = [0.55, 0.42, 0.27];
        }
        if cobbles > 0.0 {
            color = [0.6, 0.58, 0.55];
        }
        if height < -0.6 {
            color = [0.18, 0.38, 0.55];
        } else if map.scene.look.coast.as_ref().is_some_and(|c| z > c.edge) {
            color = [0.83, 0.75, 0.55];
        }
        if !terrain.is_walkable(x, z) && height > -0.6 {
            color = [0.45, 0.2, 0.2];
        }
        canvas.pixels.push(color.map(|v| (v * light).min(1.0)));
    }
    for water in &map.scene.waters {
        use gamedata::map::file::Water;
        let blue = [0.2, 0.45, 0.7];
        match water {
            Water::Stream { line, width, .. } => {
                for [x, z, _] in line {
                    let at = [f64::from(*x), f64::from(*z)];
                    canvas.dot(at, f64::from(*width) / 2.0, blue, 1.0);
                }
            }
            Water::Pond { at, half, .. } => {
                let middle = [0, 1].map(|k| (f64::from(at[k]) - min[k]) * scale);
                let half = half.map(|v| f64::from(v) * scale);
                canvas.fill(middle, half[0].max(half[1]), |x, z| {
                    let r = ((x - middle[0]) / half[0]).hypot((z - middle[1]) / half[1]);
                    (r < 1.0).then_some((blue, 1.0))
                });
            }
        }
    }
    let known = |thing: &Placed, name: &str| thing.component.name.starts_with(name);
    for thing in &map.scene.things {
        let at = [thing.at[0], thing.at[2]].map(f64::from);
        let size = f64::from(thing.scale);
        if known(thing, "tree") || known(thing, "oak") {
            let dark = known(thing, "tree_conifer");
            let color = if dark {
                [0.07, 0.24, 0.13]
            } else {
                [0.13, 0.36, 0.1]
            };
            canvas.dot(at, if dark { 1.7 } else { 2.3 } * size, color, 0.85);
        } else if thing.component.category == "nature" {
            canvas.dot(at, 0.9 * size, [0.6, 0.6, 0.6], 1.0);
        } else if thing.component.category == "plants" {
            canvas.dot(at, 0.6 * size, [0.25, 0.5, 0.15], 0.8);
        }
    }
    for (obstacle, owner) in map.obstacle.iter().zip(&map.scene.hard_of) {
        let Obstacle::Box {
            center,
            half_extents: [hx, hz],
            rotation,
            ..
        } = obstacle
        else {
            continue;
        };
        if owner.is_none() {
            continue;
        }
        let middle = [0, 1].map(|k| (f64::from(center[k]) - min[k]) * scale);
        let (sin, cos) = f64::from(*rotation).to_radians().sin_cos();
        let half = [hx, hz].map(|v| (f64::from(*v) * scale).max(0.6));
        canvas.fill(middle, half[0].hypot(half[1]) + 1.0, |x, z| {
            let (x, z) = (x - middle[0], z - middle[1]);
            let inside =
                (x * cos - z * sin).abs() <= half[0] && (x * sin + z * cos).abs() <= half[1];
            inside.then_some(([0.72, 0.25, 0.16], 1.0))
        });
    }
    for spawner in &map.spawner {
        let color = match spawner.monster.0 {
            1 => [0.85, 0.85, 0.95],
            2 => [0.95, 0.65, 0.2],
            3 => [0.95, 0.15, 0.2],
            _ => [0.95, 0.2, 0.95],
        };
        let at = spawner.center.map(f64::from);
        canvas.ring(at, f64::from(spawner.radius), color);
    }
    if let Some(grid) = gamedata::areas::AreaGrid::of(map) {
        for index in 0..pixels * pixels {
            let at = [index % pixels, index / pixels];
            let [x, z] = [0, 1].map(|k| (min[k] + at[k] as f64 / scale) as f32);
            if grid.depth_inside(x, z) < (1.0 / scale) as f32 {
                canvas.pixels[index] = [1.0, 0.95, 0.2];
            }
        }
    }
    canvas.dot(map.spawn.map(f64::from), 4.0, [0.1, 1.0, 1.0], 1.0);
    canvas.write(path)
}

/// Lighter where it is higher.
pub fn heights(map: &MapDef, path: &Path) -> anyhow::Result<()> {
    let field = map.terrain.as_ref().context("the map is flat")?.heights();
    let size = field.size().map(|v| v / 3);
    let pixels = (0..size[0] * size[1]).map(|index| {
        let height = field.sample(index % size[0] * 3, index / size[0] * 3);
        [f64::from((height + 6.5) / 55.0).clamp(0.0, 1.0); 3]
    });
    let canvas = Canvas {
        size,
        min: [0.0; 2],
        scale: 1.0,
        pixels: pixels.collect(),
    };
    canvas.write(path)
}
