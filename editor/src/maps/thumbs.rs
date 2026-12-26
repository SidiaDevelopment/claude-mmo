//! Small pictures of components. They are drawn once, by threads beside the window, and
//! kept as files in `.editor/components` beside the assets.

use std::collections::{HashMap, HashSet};
use std::hash::{DefaultHasher, Hash, Hasher};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::{Arc, Mutex};

use engine::egui::{self, ColorImage, TextureHandle, TextureOptions};
use engine::glam::Mat3;
use engine::{Mat4, MeshData, Vec2, Vec3};
use gamedata::map::component::Components;
use gamedata::map::file::Thing;
use gamedata::map::place::place;
use ids::AssetId;

/// Pixels on a side.
pub const SIDE: usize = 160;
/// Every pixel is the mean of so many times so many.
const FINER: usize = 2;
const WORKERS: usize = 3;
/// How the pictures are drawn. Another number makes all of them again.
const LOOK: u32 = 3;

struct Order {
    id: AssetId,
    components: Arc<Components>,
}

type Pixels = Vec<u8>;

pub struct Thumbs {
    ready: HashMap<AssetId, Option<TextureHandle>>,
    asked: HashSet<AssetId>,
    orders: Sender<Order>,
    done: Receiver<(AssetId, Option<Pixels>)>,
}

impl Thumbs {
    pub fn new(assets: PathBuf, cache: Option<PathBuf>) -> Self {
        let (orders, waiting) = channel::<Order>();
        let (give, done) = channel();
        let waiting = Arc::new(Mutex::new(waiting));
        for _ in 0..WORKERS {
            let (waiting, give) = (waiting.clone(), give.clone());
            let (assets, cache) = (assets.clone(), cache.clone());
            std::thread::spawn(move || loop {
                let Ok(order) = waiting.lock().map(|waiting| waiting.recv()) else {
                    return;
                };
                let Ok(Order { id, components }) = order else {
                    return;
                };
                let picture = picture(&components, id, &assets, cache.as_deref());
                if give.send((id, picture)).is_err() {
                    return;
                }
            });
        }
        Self {
            ready: HashMap::new(),
            asked: HashSet::new(),
            orders,
            done,
        }
    }

    /// Takes what is finished. True while pictures are being made.
    pub fn collect(&mut self, ctx: &egui::Context) -> bool {
        while let Ok((id, pixels)) = self.done.try_recv() {
            let texture = pixels.map(|pixels| {
                let image = ColorImage::from_rgba_unmultiplied([SIDE, SIDE], &pixels);
                ctx.load_texture(format!("component {id}"), image, TextureOptions::LINEAR)
            });
            self.ready.insert(id, texture);
        }
        self.is_drawing()
    }

    pub fn is_drawing(&self) -> bool {
        self.ready.len() < self.asked.len()
    }

    /// The picture of a component, if it is there already. It is ordered otherwise.
    pub fn get(&mut self, components: &Arc<Components>, id: AssetId) -> Option<&TextureHandle> {
        if self.asked.insert(id) {
            let components = components.clone();
            // Without threads there are no pictures.
            let _ = self.orders.send(Order { id, components });
        }
        self.ready.get(&id)?.as_ref()
    }

    /// Components have changed.
    pub fn forget(&mut self) {
        self.asked.clear();
        self.ready.clear();
    }
}

/// From the cache, or drawn. None: nothing of it can be seen.
fn picture(
    components: &Components,
    id: AssetId,
    assets: &Path,
    cache: Option<&Path>,
) -> Option<Pixels> {
    let parts = parts(components, id);
    let mut hasher = DefaultHasher::new();
    LOOK.hash(&mut hasher);
    for (model, at) in &parts {
        model.hash(&mut hasher);
        at.to_cols_array().map(f32::to_bits).hash(&mut hasher);
        let meta = std::fs::metadata(assets.join(model)).ok();
        let meta = meta.map(|meta| (meta.len(), meta.modified().ok()));
        meta.hash(&mut hasher);
    }
    let file = cache.map(|folder| folder.join(format!("{id}-{:016x}.png", hasher.finish())));
    if let Some((SIDE, SIDE, pixels)) = file.as_ref().and_then(|f| interface::picture::read(f).ok())
    {
        return Some(pixels);
    }
    let meshes = parts.iter().filter_map(|(model, at)| {
        let mesh = engine::load_gltf(assets.join(model)).ok()?;
        Some((mesh, *at))
    });
    let meshes: Vec<(MeshData, Mat4)> = meshes.collect();
    let pixels = draw(&meshes)?;
    if let Some(file) = file {
        // Without the file it is drawn again the next time.
        let _ = write(&file, &pixels);
    }
    Some(pixels)
}

/// The models that an instance consists of, and where they are.
fn parts(components: &Components, id: AssetId) -> Vec<(String, Mat4)> {
    let thing = Thing::new(1, id, "", [0.0; 2]);
    let placed = place(&thing, components, None);
    let parts = placed.iter().filter_map(|placed| {
        let model = placed.model.as_ref()?.to_string();
        Some((model, scenery::things::transform(placed)))
    });
    parts.collect()
}

fn write(file: &Path, pixels: &[u8]) -> std::io::Result<()> {
    std::fs::create_dir_all(file.parent().unwrap_or(file))?;
    let out = std::io::BufWriter::new(std::fs::File::create(file)?);
    let mut encoder = png::Encoder::new(out, SIDE as u32, SIDE as u32);
    encoder.set_color(png::ColorType::Rgba);
    encoder.set_depth(png::BitDepth::Eight);
    let mut writer = encoder.write_header()?;
    writer.write_image_data(pixels)?;
    Ok(())
}

fn linear(value: u8) -> f32 {
    (f32::from(value) / 255.0).powf(2.2)
}

fn byte(value: f32) -> u8 {
    (value.clamp(0.0, 1.0).powf(1.0 / 2.2) * 255.0).round() as u8
}

/// Draws meshes from the front and a little from above, as large as they fit.
fn draw(meshes: &[(MeshData, Mat4)]) -> Option<Pixels> {
    let view = Mat3::from_rotation_x(24f32.to_radians()) * Mat3::from_rotation_y(-0.62);
    let mut low = Vec2::splat(f32::INFINITY);
    let mut high = -low;
    let placed: Vec<Vec<Vec3>> = meshes
        .iter()
        .map(|(mesh, at)| {
            let points = mesh.vertices.iter();
            let points = points.map(|v| view * at.transform_point3(v.position.into()));
            points
                .inspect(|at| {
                    low = low.min(at.truncate());
                    high = high.max(at.truncate());
                })
                .collect()
        })
        .collect();
    let size = (high - low).max_element();
    if !size.is_finite() || size <= 0.0 {
        return None;
    }
    let side = SIDE * FINER;
    let scale = side as f32 * 0.9 / size;
    let middle = (low + high) * 0.5;
    let half = side as f32 * 0.5;
    let mut colors = vec![[0.0f32; 4]; side * side];
    let mut depths = vec![f32::NEG_INFINITY; side * side];
    let sun = Vec3::new(-0.45, 0.75, 0.6).normalize();
    for ((mesh, at), points) in meshes.iter().zip(&placed) {
        let turned = Mat3::from_mat4(*at);
        let screen = |i: usize| {
            let at = points[i];
            let flat = (at.truncate() - middle) * scale;
            Vec3::new(half + flat.x, half - flat.y, at.z)
        };
        let mut material = vec![None; mesh.indices.len() / 3];
        for part in &mesh.textured {
            for i in part.indices.start / 3..part.indices.end / 3 {
                if let Some(slot) = material.get_mut(i as usize) {
                    *slot = Some(&part.material);
                }
            }
        }
        for (triangle, material) in mesh.indices.as_chunks::<3>().0.iter().zip(&material) {
            let index = [0, 1, 2].map(|k| triangle[k] as usize);
            let [a, b, c] = index.map(screen);
            let corner = index.map(|i| &mesh.vertices[i]);
            let area = (b - a).truncate().perp_dot((c - a).truncate());
            if area.abs() < 1e-6 {
                continue;
            }
            let least = a.min(b).min(c).max(Vec3::splat(0.0).with_z(f32::MIN));
            let most = a.max(b).max(c);
            let to = |value: f32| (value.ceil().max(0.0) as usize).min(side);
            for y in least.y as usize..to(most.y) {
                for x in least.x as usize..to(most.x) {
                    let p = Vec2::new(x as f32 + 0.5, y as f32 + 0.5);
                    let part = |from: Vec3, to: Vec3| {
                        (to - from).truncate().perp_dot(p - from.truncate()) / area
                    };
                    let weights = [part(b, c), part(c, a), part(a, b)];
                    if weights.iter().any(|w| *w < 0.0) {
                        continue;
                    }
                    let depth = weights[0] * a.z + weights[1] * b.z + weights[2] * c.z;
                    let pixel = y * side + x;
                    if depth <= depths[pixel] {
                        continue;
                    }
                    let mut color: [f32; 4] = std::array::from_fn(|k| {
                        (0..3).map(|i| weights[i] * corner[i].color[k]).sum()
                    });
                    if let Some(material) = material {
                        let uv = [0, 1].map(|k| {
                            let at: f32 = (0..3).map(|i| weights[i] * corner[i].uv[k]).sum();
                            at.rem_euclid(1.0)
                        });
                        let (width, height) = material.texture.size();
                        let column = ((uv[0] * width as f32) as u32).min(width - 1);
                        let row = ((uv[1] * height as f32) as u32).min(height - 1);
                        let start = (row * width + column) as usize * 4;
                        let texel = &material.texture.pixels()[start..start + 4];
                        for k in 0..3 {
                            color[k] *= linear(texel[k]);
                        }
                        let alpha = f32::from(texel[3]) / 255.0;
                        if material.alpha_cutoff.is_some_and(|least| alpha < least) {
                            continue;
                        }
                    }
                    let normal = (0..3)
                        .map(|i| Vec3::from(corner[i].normal) * weights[i])
                        .sum::<Vec3>();
                    let normal = (turned * normal).normalize_or(Vec3::Y);
                    let seen = view * normal;
                    // Seen from behind: a leaf, a cloth.
                    let normal = if seen.z < 0.0 { -normal } else { normal };
                    let glow = corner[0].glow.min(1.0);
                    let above = 0.5 + 0.5 * normal.y;
                    let lit = 0.24 + 0.20 * above + 0.85 * normal.dot(sun).max(0.0);
                    let lit = lit + (1.3 - lit) * glow;
                    depths[pixel] = depth;
                    colors[pixel] = [color[0] * lit, color[1] * lit, color[2] * lit, 1.0];
                }
            }
        }
    }
    let mut pixels = Vec::with_capacity(SIDE * SIDE * 4);
    for y in 0..SIDE {
        for x in 0..SIDE {
            let mut sum = [0.0f32; 4];
            for j in 0..FINER {
                for i in 0..FINER {
                    let from = colors[(y * FINER + j) * side + x * FINER + i];
                    for k in 0..4 {
                        sum[k] += from[k];
                    }
                }
            }
            let covered = sum[3].max(1e-6);
            pixels.extend((0..3).map(|k| byte(sum[k] / covered)));
            pixels.push((sum[3] / (FINER * FINER) as f32 * 255.0).round() as u8);
        }
    }
    Some(pixels)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_box_fills_the_middle_of_its_picture() {
        let mesh = MeshData::cuboid(Vec3::ONE);
        let pixels = draw(&[(mesh, Mat4::IDENTITY)]).unwrap();
        assert_eq!(pixels.len(), SIDE * SIDE * 4);
        let alpha = |x: usize, y: usize| pixels[(y * SIDE + x) * 4 + 3];
        assert_eq!(alpha(SIDE / 2, SIDE / 2), 255);
        assert_eq!((alpha(0, 0), alpha(SIDE - 1, 0)), (0, 0));
        // The top is brighter than the sides.
        let bright = |y: usize| pixels[(y * SIDE + SIDE / 2) * 4];
        assert!(bright(SIDE / 5) > bright(SIDE * 7 / 10));
        assert!(draw(&[]).is_none());
    }

    #[test]
    fn a_picture_is_kept() {
        let data = crate::stories::testing::data();
        let components = Components::load(&data.join("maps/components")).unwrap();
        let assets = data.join("../assets");
        let cache = std::env::temp_dir().join(format!("mmo-thumbs-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&cache);
        let barrel = components.iter().find(|c| c.name == "barrel").unwrap().id;
        let first = picture(&components, barrel, &assets, Some(&cache)).unwrap();
        assert!(first.chunks(4).filter(|p| p[3] > 0).count() > SIDE * SIDE / 8);
        assert_eq!(std::fs::read_dir(&cache).unwrap().count(), 1);
        assert_eq!(
            picture(&components, barrel, &assets, Some(&cache)),
            Some(first)
        );
        std::fs::remove_dir_all(&cache).unwrap();
    }
}
