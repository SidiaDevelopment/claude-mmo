//! `--dump-layout`: writes the scene of every map to files, so that Blender
//! can compute the indirect light for exactly what the client draws. The
//! format is described in `LAYOUT.md`.

mod gltf;

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::fs;
use std::path::Path;
use std::sync::Arc;

use anyhow::Context as _;
use engine::{Color, Light, Mat4, Material, MeshData, Vec2, Vec3};
use gamedata::{GameData, MapDef};
use serde::Serialize;
use serde_json::json;

use super::actors::portal_transform;
use super::atmosphere::Look;
use super::coast::Coast;
use super::land::Land;
use super::layout::Layout;
use super::plan::{Built, Class, Plan};
use super::props::{Prop, Textures};
use super::town::Design;
use super::{ground, unwrap};
use crate::assets::{Files, Reader};

/// Increased when a reader has to change.
const VERSION: u32 = 1;
/// Width and height of the pictures of the ground.
const GROUND_PIXELS: u32 = 1024;
/// Moving things reach up to this height.
const PROBE_HEIGHT: f32 = 3.0;

#[derive(Serialize)]
struct Instance {
    id: String,
    model: String,
    class: Class,
    /// Column after column.
    transform: [f32; 16],
    tint: [f32; 3],
}

#[derive(Serialize)]
struct Generated {
    id: String,
    file: String,
    class: Class,
    transform: [f32; 16],
    needs_unwrap: bool,
    lightmap_metres: [f32; 2],
    lightmap_padding_metres: f32,
    triangles: usize,
}

#[derive(Clone, Copy, Serialize)]
struct Bounds {
    min: [f32; 3],
    max: [f32; 3],
}

impl Bounds {
    const NOTHING: Self = Self {
        min: [f32::INFINITY; 3],
        max: [f32::NEG_INFINITY; 3],
    };

    /// Extended by a box that is turned and moved.
    fn with(self, (lo, hi): (Vec3, Vec3), transform: Mat4) -> Self {
        let (mut min, mut max) = (Vec3::from(self.min), Vec3::from(self.max));
        for i in 0..8 {
            let pick = |bit: i32, lo: f32, hi: f32| if i & bit == 0 { lo } else { hi };
            let corner = Vec3::new(
                pick(1, lo.x, hi.x),
                pick(2, lo.y, hi.y),
                pick(4, lo.z, hi.z),
            );
            let corner = transform.transform_point3(corner);
            (min, max) = (min.min(corner), max.max(corner));
        }
        Self {
            min: min.to_array(),
            max: max.to_array(),
        }
    }
}

#[derive(Serialize)]
struct Model {
    file: String,
    has_lightmap_uv: bool,
    triangles: usize,
    bounds: Bounds,
}

/// The models by name, each loaded once.
struct Models(BTreeMap<String, Model>);

impl Models {
    fn load(files: &Reader) -> anyhow::Result<Self> {
        let mut models = BTreeMap::new();
        let names = Prop::ALL.iter().map(|p| p.name()).chain(["portal"]);
        for name in names {
            let file = format!("{name}.glb");
            let mesh = files.shape(&format!("models/{file}"));
            let mesh = mesh.with_context(|| format!("loading {file}"))?;
            let bounds = mesh.bounds().unwrap_or_default();
            let has_uv = |v: &engine::Vertex| v.lightmap_uv != [0.0; 2];
            let model = Model {
                file,
                has_lightmap_uv: mesh.vertices.iter().any(has_uv),
                triangles: mesh.indices.len() / 3,
                bounds: Bounds {
                    min: bounds.0.to_array(),
                    max: bounds.1.to_array(),
                },
            };
            models.insert(name.to_owned(), model);
        }
        Ok(Self(models))
    }

    fn bounds(&self, name: &str) -> (Vec3, Vec3) {
        self.0.get(name).map_or_else(Default::default, |m| {
            (m.bounds.min.into(), m.bounds.max.into())
        })
    }
}

/// Writes all maps into the folder and says what it wrote.
pub fn dump(data: &GameData, assets: &Path, folder: &Path) -> anyhow::Result<()> {
    let files = &Reader::new(&Files::new(assets));
    let textures = Textures::load(files)?;
    let models = Models::load(files)?;
    let copies = folder.join("textures");
    fs::create_dir_all(&copies).with_context(|| format!("creating {}", copies.display()))?;
    for name in Textures::FILES {
        // Read and written: a copy would take over attributes as well.
        let picture = files.bytes(&format!("models/textures/{name}"))?;
        write(&copies.join(name), &picture)?;
    }
    let mut maps: Vec<&MapDef> = data.maps.iter().collect();
    maps.sort_by(|a, b| a.key.cmp(&b.key));
    for map in maps {
        if Design::of(map, files)?.is_some() {
            // It would have to be written in another way, and no tool asks for it.
            tracing::warn!(map = map.key, "left out: it follows from its design");
            continue;
        }
        dump_map(map, &textures, &models, folder)?;
    }
    Ok(())
}

fn write(path: &Path, bytes: &[u8]) -> anyhow::Result<()> {
    fs::write(path, bytes).with_context(|| format!("writing {}", path.display()))
}

fn dump_map(
    map: &MapDef,
    textures: &Textures,
    models: &Models,
    folder: &Path,
) -> anyhow::Result<()> {
    let map = &*Coast::land(map);
    let plan = Plan::new(map, &Layout::new(map), textures, |prop| {
        models.bounds(prop.name())
    })?;
    let mut everything = Bounds::NOTHING;
    let mut counts: BTreeMap<Class, usize> = BTreeMap::new();

    let mut pictures = gltf::Pictures::new(textures);
    let mut generated = Vec::new();
    for built in &plan.built {
        let name = format!("{}.{}", map.key, built.name);
        let mut parts = built.mesh.textured.iter();
        let layered = parts.any(|p| !p.material.layers.is_empty());
        if layered {
            let mesh = with_picture(map, textures, built)?;
            let picture = &mesh.textured[0].material.texture;
            pictures.add(folder, picture, &name)?;
            gltf::write(folder, &name, &mesh, &pictures)?;
        } else {
            gltf::write(folder, &name, &built.mesh, &pictures)?;
        }
        let transform = Mat4::from_translation(built.at);
        everything = everything.with(built.mesh.bounds().unwrap_or_default(), transform);
        let masonry = !built.name.starts_with("ground");
        generated.push(Generated {
            id: built.name.clone(),
            file: format!("{name}.gltf"),
            class: Class::Lightmapped,
            transform: transform.to_cols_array(),
            needs_unwrap: false,
            lightmap_metres: built.lightmap_metres.to_array(),
            lightmap_padding_metres: if masonry { unwrap::PADDING } else { 0.0 },
            triangles: built.mesh.indices.len() / 3,
        });
    }

    let mut instances = Vec::new();
    let mut add = |id: String, model: &str, class: Class, transform: Mat4, light: f32| {
        everything = everything.with(models.bounds(model), transform);
        *counts.entry(class).or_default() += 1;
        instances.push(Instance {
            id,
            model: format!("{model}.glb"),
            class,
            transform: transform.to_cols_array(),
            tint: [light; 3],
        });
    };
    for object in &plan.objects {
        let id = object.id.clone();
        add(
            id,
            object.prop.name(),
            object.class(),
            object.transform,
            object.light,
        );
    }
    // Drawn with the characters, but it never moves.
    for (i, portal) in map.portal.iter().enumerate() {
        let at = Land::of(map).on(portal.center.into());
        let transform = portal_transform(map, at);
        add(
            format!("portal-{i}"),
            "portal",
            Class::Caster,
            transform,
            1.0,
        );
    }
    let used = |name: &&String| {
        let file = format!("{name}.glb");
        instances.iter().any(|i| i.model == file)
    };
    let used: BTreeMap<&String, &Model> = models.0.iter().filter(|(n, _)| used(n)).collect();

    let level = |at: [f32; 2], y: f32| [at[0], y, at[1]];
    let playable = Bounds {
        min: level(map.min, 0.0),
        max: level(map.max, PROBE_HEIGHT),
    };
    let fields = [
        ("version", json!(VERSION).to_string()),
        ("map", json!(map.key).to_string()),
        ("conventions", conventions().to_string()),
        (
            "bounds",
            serde_json::to_string(&BTreeMap::from([
                ("playable", playable),
                ("everything", everything),
            ]))?,
        ),
        ("light", light(&Look::of(&map.key))?),
        (
            "probes",
            serde_json::to_string(&BTreeMap::from([("volume", playable)]))?,
        ),
        ("counts", serde_json::to_string(&counts)?),
        ("models", serde_json::to_string(&used)?),
        ("generated", one_per_line(&generated)?),
        ("instances", one_per_line(&instances)?),
    ];
    let mut text = String::from("{\n");
    for (i, (name, value)) in fields.iter().enumerate() {
        let end = if i + 1 < fields.len() { "," } else { "" };
        writeln!(text, "\"{name}\": {value}{end}")?;
    }
    text.push_str("}\n");
    let path = folder.join(format!("{}.layout.json", map.key));
    write(&path, text.as_bytes())?;
    tracing::info!(map = map.key, ?counts, file = %path.display(), "wrote the layout");
    Ok(())
}

/// A list that people and `diff` can read.
fn one_per_line<T: Serialize>(list: &[T]) -> anyhow::Result<String> {
    let lines: Result<Vec<String>, _> = list.iter().map(serde_json::to_string).collect();
    Ok(format!("[\n{}\n]", lines?.join(",\n")))
}

/// The ground with one picture instead of layers, which only our engine has.
/// The picture lies as the light map does.
fn with_picture(map: &MapDef, textures: &Textures, built: &Built) -> anyhow::Result<MeshData> {
    let corner = built.mesh.bounds().unwrap_or_default().0;
    let picture = ground::picture(
        textures,
        &Layout::new(map),
        Vec2::new(corner.x, corner.z),
        built.lightmap_metres,
        GROUND_PIXELS,
    )?;
    let mut mesh = built
        .mesh
        .clone()
        .textured(Material::new(Arc::new(picture)));
    for vertex in &mut mesh.vertices {
        vertex.uv = vertex.lightmap_uv;
        vertex.layers = [0.0; 2];
    }
    Ok(mesh)
}

fn conventions() -> serde_json::Value {
    json!({
        "units": "metres",
        "axes": "right-handed, +Y up, models face +Z (same as glTF)",
        "matrices": "16 numbers, column-major: 0-2 X axis, 4-6 Y axis, 8-10 Z axis, 12-14 translation; world = matrix * local column vector",
        "to_blender": "(x, y, z) -> (x, -z, y)",
        "uv": "glTF: (0, 0) is the top left corner of the picture",
        "colors": "linear light, Rec. 709 primaries",
    })
}

/// As the engine's renderer uses it. The client never changes the sun.
fn light(look: &Look) -> anyhow::Result<String> {
    #[derive(Serialize)]
    struct Values {
        direction_to_sun: [f32; 3],
        sun_color: [f32; 3],
        sky_light: [f32; 3],
        ground_light: [f32; 3],
        exposure: f32,
        sky_color: [f32; 3],
        fog_color: [f32; 3],
        fog_start: f32,
        fog_end: f32,
    }
    let rgb = |c: Color| [c.r, c.g, c.b];
    let sun = Light::default();
    let air = look.air();
    Ok(serde_json::to_string(&Values {
        direction_to_sun: (-sun.direction).normalize_or(Vec3::Y).to_array(),
        sun_color: rgb(sun.color),
        sky_light: rgb(air.sky_light),
        ground_light: rgb(air.ground_light),
        exposure: air.exposure,
        sky_color: rgb(look.sky()),
        fog_color: rgb(air.fog_color),
        fog_start: air.fog_start,
        fog_end: air.fog_end,
    })?)
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;

    use super::*;
    use crate::game::testing;

    /// A folder that is removed again.
    struct Folder(std::path::PathBuf);

    impl Folder {
        fn new(name: &str) -> Self {
            let name = format!("mmo-dump-{name}-{}", std::process::id());
            let path = std::env::temp_dir().join(name);
            fs::create_dir_all(&path).unwrap();
            Self(path)
        }

        /// All files with their contents.
        fn files(&self) -> BTreeMap<std::path::PathBuf, Vec<u8>> {
            let mut files = BTreeMap::new();
            for folder in [self.0.clone(), self.0.join("textures")] {
                for entry in fs::read_dir(folder).unwrap() {
                    let path = entry.unwrap().path();
                    if path.is_file() {
                        let name = path.strip_prefix(&self.0).unwrap().to_owned();
                        files.insert(name, fs::read(path).unwrap());
                    }
                }
            }
            files
        }
    }

    impl Drop for Folder {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    /// Whether every light map coordinate lies on the map.
    fn lightmap_fits(mesh: &MeshData) -> bool {
        let on_map = |uv: Vec2| uv.min_element() >= 0.0 && uv.max_element() <= 1.0;
        mesh.vertices.iter().all(|v| on_map(v.lightmap_uv.into()))
    }

    #[test]
    fn the_dump_is_the_same_every_time_and_complete() {
        let (data, assets) = (testing::lands(), testing::assets());
        let (one, two) = (Folder::new("one"), Folder::new("two"));
        dump(&data, &assets, &one.0).unwrap();
        dump(&data, &assets, &two.0).unwrap();
        let files = one.files();
        let same = files == two.files();
        assert!(same, "two dumps differ");

        for map in &data.maps {
            let text = &files[Path::new(&format!("{}.layout.json", map.key))];
            let layout: serde_json::Value = serde_json::from_slice(text).unwrap();
            assert_eq!(layout["version"], VERSION);
            let mut ids = HashSet::new();
            for list in ["instances", "generated"] {
                for entry in layout[list].as_array().unwrap() {
                    let id = entry["id"].as_str().unwrap().to_owned();
                    assert!(ids.insert(id), "twice: {entry}");
                    let transform = entry["transform"].as_array().unwrap();
                    assert!(transform.iter().all(serde_json::Value::is_f64));
                }
            }
            for entry in layout["instances"].as_array().unwrap() {
                let name = entry["model"].as_str().unwrap();
                assert!(assets.join("models").join(name).is_file(), "{name}");
                let model = &layout["models"][name.trim_end_matches(".glb")];
                let mapped = entry["class"] == "lightmapped";
                assert!(!mapped || model["has_lightmap_uv"] == true, "{name}");
            }
        }
    }

    #[test]
    fn a_written_mesh_reads_back_as_it_was() {
        let (data, assets) = (testing::lands(), testing::assets());
        let textures = Textures::load(&testing::reader()).unwrap();
        let map = &data.maps["meadow"];
        let plan = Plan::new(map, &testing::layout(map), &textures, |_| {
            (Vec3::ZERO, Vec3::ONE)
        })
        .unwrap();
        let folder = Folder::new("meshes");
        dump(&data, &assets, &folder.0).unwrap();
        assert!(plan.built.len() >= 4);
        for built in &plan.built {
            let file = folder.0.join(format!("meadow.{}.gltf", built.name));
            let read = engine::load_gltf(file).unwrap();
            assert!(lightmap_fits(&read), "{}", built.name);
            let written = if built.name.starts_with("ground") {
                with_picture(map, &textures, built).unwrap()
            } else {
                built.mesh.clone()
            };
            // The file has one list of vertices for each texture. It has no
            // tangents, which only hilly ground brings along and the light does
            // not need. The loader normalizes the normals once more, which may
            // change their last digit on a slope.
            let corners = |mesh: &MeshData| -> Vec<engine::Vertex> {
                let corner = |i: &u32| engine::Vertex {
                    normal: [0.0; 3],
                    tangent: [0.0; 4],
                    ..mesh.vertices[*i as usize]
                };
                mesh.indices.iter().map(corner).collect()
            };
            assert!(corners(&read) == corners(&written), "{}", built.name);
            let normals = |mesh: &MeshData| -> Vec<Vec3> {
                let indices = mesh.indices.iter();
                let normal = |i: &u32| Vec3::from(mesh.vertices[*i as usize].normal);
                indices.map(normal).collect()
            };
            let mut normals = normals(&read).into_iter().zip(normals(&written));
            assert!(
                normals.all(|(a, b)| a.abs_diff_eq(b, 1e-6)),
                "{}",
                built.name
            );
            assert_eq!(read.textured.len(), written.textured.len());
            for (a, b) in read.textured.iter().zip(&written.textured) {
                assert!(a.indices == b.indices && a.material == b.material);
            }
        }
    }
}
