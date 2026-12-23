//! Light that was computed in Blender for a map: a light map for what never
//! moves and a grid of probes for the rest. How the files are made and what is
//! in them is described in `tools/blender/bake/README.md`.
//!
//! The files name the things they were made for. If those stand elsewhere now,
//! the light would be on the wrong things, so then the map does without.

use std::collections::{BTreeMap, HashMap};
use std::fmt;
use std::path::{Path, PathBuf};
use std::thread::{self, JoinHandle};

use engine::{
    load_lightmap, AmbientCube, AmbientLight, Color, Context, Lightmap, LightmapData, LightmapRect,
    Vec2, Vec3,
};
use serde::Deserialize;

use super::plan::Lightmapped;

const VERSION: u32 = 1;
/// The files have positions in whole millimetres.
const SAME_PLACE: f32 = 0.002;
/// Part of an untrusted probe that still counts. Not nothing, so that the light
/// changes smoothly up to a place where there are no others.
const UNTRUSTED: f32 = 0.01;
/// A probe whose brightest side is darker than this part of an ordinary one's
/// is inside a roof or a pile of things, whatever the file says.
const BURIED: f32 = 0.25;

/// Why a map has no baked light.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Problem {
    /// There are no files.
    Missing,
    /// They were made for another arrangement.
    Stale(String),
    /// They cannot be used.
    Broken(String),
}

impl fmt::Display for Problem {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Missing => write!(f, "there are no files"),
            Self::Stale(why) => write!(f, "made for another version of the map: {why}"),
            Self::Broken(why) => write!(f, "{why}"),
        }
    }
}

#[derive(Debug, Deserialize)]
struct Rectangle {
    model: String,
    at: [f32; 3],
    offset: [f32; 2],
    scale: [f32; 2],
}

#[derive(Debug, Deserialize)]
struct RectangleFile {
    version: u32,
    size: (u32, u32),
    rectangles: BTreeMap<String, Rectangle>,
}

/// Red, green, blue for each side of an [`AmbientCube`].
type Sides = [f32; 18];

#[derive(Debug, Deserialize)]
struct ProbeFile {
    version: u32,
    origin: [f32; 3],
    spacing: [f32; 3],
    counts: [usize; 3],
    /// One character for each probe, `1` if it is in the open.
    valid: String,
    colors: Vec<Sides>,
}

/// The files of one map.
struct Files {
    image: LightmapData,
    rectangles: BTreeMap<String, Rectangle>,
    probes: Probes,
}

/// Reads the files of all maps, each on its own thread.
pub struct Loading(HashMap<String, JoinHandle<Result<Files, Problem>>>);

impl Loading {
    pub fn start<'a>(assets: &Path, maps: impl Iterator<Item = &'a String>) -> Self {
        let read = |map: &'a String| {
            let folder = assets.join("lightmaps");
            let name = map.clone();
            (map.clone(), thread::spawn(move || read(&folder, &name)))
        };
        Self(maps.map(read).collect())
    }

    /// The light of a map on which `present` gets a light map. Waits for the
    /// files. Only once for each map.
    pub fn finish(
        &mut self,
        ctx: &Context,
        map: &str,
        present: &[Lightmapped],
    ) -> Result<Baked, Problem> {
        let loaded = self.0.remove(map).ok_or(Problem::Missing)?;
        let files = loaded
            .join()
            .map_err(|_| Problem::Broken("reading the files failed".into()))??;
        check(&files.rectangles, present)?;
        let lightmap = ctx.create_lightmap(&files.image);
        let lightmap = lightmap.map_err(|e| Problem::Broken(e.to_string()))?;
        let places = files.rectangles.into_iter();
        let places = places.map(|(id, r)| {
            let place = LightmapRect {
                offset: Vec2::from(r.offset),
                scale: Vec2::from(r.scale),
            };
            (id, place)
        });
        Ok(Baked {
            lightmap,
            places: places.collect(),
            probes: files.probes,
        })
    }
}

/// The light of a map, ready to draw with.
pub struct Baked {
    pub lightmap: Lightmap,
    places: HashMap<String, LightmapRect>,
    pub probes: Probes,
}

impl Baked {
    /// For something with a place in the light map.
    pub fn place(&self, id: &str) -> AmbientLight {
        let place = self.places.get(id);
        place.map_or(AmbientLight::Scene, |place| (*place).into())
    }
}

fn read(folder: &Path, map: &str) -> Result<Files, Problem> {
    let file = |ending: &str| folder.join(format!("{map}.{ending}"));
    let [image, rectangles, probes] = ["hdr", "lightmap.json", "probes.json"].map(file);
    if [&image, &rectangles, &probes].iter().all(|f| !f.exists()) {
        return Err(Problem::Missing);
    }
    let places: RectangleFile = parse(&rectangles)?;
    let probes = Probes::new(parse(&probes)?).map_err(Problem::Broken)?;
    let image = load_lightmap(&image).map_err(|e| Problem::Broken(e.to_string()))?;
    if places.version != VERSION {
        let version = places.version;
        return Err(Problem::Broken(format!("version {version} of the format")));
    }
    if places.size != image.size() {
        let why = "the picture and the list of places do not belong together";
        return Err(Problem::Broken(why.into()));
    }
    for (id, r) in &places.rectangles {
        let (from, to) = (
            Vec2::from(r.offset),
            Vec2::from(r.offset) + Vec2::from(r.scale),
        );
        // Not a number fails this as well.
        let inside = from.cmpge(Vec2::ZERO).all() && to.cmple(Vec2::splat(1.0 + 1e-5)).all();
        if !inside {
            return Err(Problem::Broken(format!("{id} is outside the picture")));
        }
    }
    Ok(Files {
        image,
        rectangles: places.rectangles,
        probes,
    })
}

fn parse<T: serde::de::DeserializeOwned>(path: &PathBuf) -> Result<T, Problem> {
    let error = |e: &dyn fmt::Display| Problem::Broken(format!("{}: {e}", path.display()));
    let bytes = std::fs::read(path).map_err(|e| error(&e))?;
    serde_json::from_slice(&bytes).map_err(|e| error(&e))
}

/// Whether the light was computed for exactly these things.
fn check(baked: &BTreeMap<String, Rectangle>, present: &[Lightmapped]) -> Result<(), Problem> {
    let mut wrong = Vec::new();
    for thing in present {
        match baked.get(&thing.id) {
            None => wrong.push(format!("{} is new", thing.id)),
            Some(then) if then.model != thing.model => {
                wrong.push(format!("{} was a {}", thing.id, then.model));
            }
            Some(then) => {
                // Not a number is not the same place either.
                let is_at = |place: Vec3| {
                    let off = (Vec3::from(then.at) - place).abs();
                    off.cmple(Vec3::splat(SAME_PLACE)).all()
                };
                // Light computed while the map was still flat stays good
                // enough: hills hardly shade anything, and what stands close
                // together was lifted together.
                let same = is_at(thing.at) || is_at(thing.at - Vec3::Y * thing.ground);
                if !same {
                    wrong.push(format!("{} has moved", thing.id));
                }
            }
        }
    }
    let present: std::collections::HashSet<&str> = present.iter().map(|t| &t.id[..]).collect();
    let gone = baked.keys().filter(|id| !present.contains(&id[..]));
    wrong.extend(gone.map(|id| format!("{id} is gone")));
    match &wrong[..] {
        [] => Ok(()),
        [only] => Err(Problem::Stale(only.clone())),
        [first, rest @ ..] => {
            let why = format!("{first}, and {} more differences", rest.len());
            Err(Problem::Stale(why))
        }
    }
}

/// Ambient light at points of a grid near the ground.
pub struct Probes {
    origin: Vec3,
    spacing: Vec3,
    counts: [usize; 3],
    colors: Vec<Sides>,
    /// How much each probe counts beside its neighbours.
    trust: Vec<f32>,
}

impl Probes {
    fn new(file: ProbeFile) -> Result<Self, String> {
        if file.version != VERSION {
            return Err(format!("version {} of the probe format", file.version));
        }
        let [x, y, z] = file.counts;
        let count = x.checked_mul(y).and_then(|n| n.checked_mul(z));
        let count = count.filter(|n| *n > 0).ok_or("no probes")?;
        if file.colors.len() != count || file.valid.len() != count {
            return Err(format!("not {count} probes, as announced"));
        }
        let (origin, spacing) = (Vec3::from(file.origin), Vec3::from(file.spacing));
        if !origin.is_finite() || !spacing.is_finite() || spacing.min_element() <= 0.0 {
            return Err("the grid of probes makes no sense".into());
        }
        let colors = file.colors.iter().flatten();
        if !colors.into_iter().all(|c| c.is_finite() && *c >= 0.0) {
            return Err("a probe has an impossible colour".into());
        }
        let brightest = |sides: &Sides| {
            let sides = sides.as_chunks::<3>().0.iter();
            let light = sides.map(|[r, g, b]| 0.3 * r + 0.6 * g + 0.1 * b);
            light.fold(0.0, f32::max)
        };
        let light: Vec<f32> = file.colors.iter().map(brightest).collect();
        let mut sorted = light.clone();
        sorted.sort_unstable_by(f32::total_cmp);
        let buried = sorted[count / 2] * BURIED;
        let trust = light.iter().zip(file.valid.bytes());
        let trust = trust.map(|(light, valid)| {
            if valid == b'1' && *light >= buried {
                1.0
            } else {
                UNTRUSTED
            }
        });
        Ok(Self {
            origin,
            spacing,
            counts: file.counts,
            trust: trust.collect(),
            colors: file.colors,
        })
    }

    /// The light at a place: a mixture of the eight probes around it. Outside
    /// the grid it is that of the nearest place inside.
    pub fn at(&self, place: Vec3) -> AmbientLight {
        self.around([place])
    }

    /// The light around something that is itself in the way of the light, such
    /// as the crown of a tree.
    pub fn beside(&self, middle: Vec3, radius: f32) -> AmbientLight {
        const PLACES: usize = 8;
        self.around(std::array::from_fn::<_, PLACES, _>(|i| {
            let turn = i as f32 / PLACES as f32 * std::f32::consts::TAU;
            middle + Vec3::new(turn.cos(), 0.0, turn.sin()) * radius
        }))
    }

    fn around<const N: usize>(&self, places: [Vec3; N]) -> AmbientLight {
        let mut sum = [0.0; 18];
        for place in places {
            for (sum, c) in sum.iter_mut().zip(self.mixed(place)) {
                *sum += c / N as f32;
            }
        }
        let side = |i: usize| Color::linear(sum[i * 3], sum[i * 3 + 1], sum[i * 3 + 2]);
        AmbientCube::new(std::array::from_fn(side)).into()
    }

    fn mixed(&self, place: Vec3) -> Sides {
        let last = Vec3::from(self.counts.map(|n| (n - 1) as f32));
        // `max` first: it turns what is not a number into 0.
        let at = ((place - self.origin) / self.spacing).max(Vec3::ZERO);
        let at = at.min(last);
        let low = at.floor();
        let part = at - low;
        let low = low.to_array().map(|c| c as usize);
        let (mut sum, mut weights) = ([0.0; 18], 0.0);
        for corner in 0..8 {
            let (mut weight, mut index, mut step) = (1.0, 0, 1);
            for axis in 0..3 {
                let up = corner >> axis & 1;
                weight *= if up == 1 {
                    part[axis]
                } else {
                    1.0 - part[axis]
                };
                index += (low[axis] + up).min(self.counts[axis] - 1) * step;
                step *= self.counts[axis];
            }
            let weight = weight * self.trust[index];
            weights += weight;
            for (sum, c) in sum.iter_mut().zip(&self.colors[index]) {
                *sum += c * weight;
            }
        }
        sum.map(|c| c / weights)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::game::testing;
    use crate::view::plan::Plan;
    use crate::view::props::{Prop, Textures};

    /// 3 x 2 x 2 probes, 2 m apart, all sides as bright as `light` says.
    fn probes(valid: &str, light: impl Fn(usize, usize, usize) -> f32) -> Probes {
        let mut colors = Vec::new();
        for z in 0..2 {
            for y in 0..2 {
                colors.extend((0..3).map(|x| [light(x, y, z); 18]));
            }
        }
        let file = ProbeFile {
            version: VERSION,
            origin: [-2.0, 0.5, 10.0],
            spacing: [2.0, 1.5, 2.0],
            counts: [3, 2, 2],
            valid: valid.into(),
            colors,
        };
        Probes::new(file).unwrap()
    }

    fn seen(light: &Probes, x: f32, y: f32, z: f32) -> f32 {
        light.mixed(Vec3::new(x, y, z))[0]
    }

    #[test]
    fn light_is_mixed_from_the_probes_around() {
        let all = "111111111111";
        let p = probes(all, |x, y, z| {
            1.0 + x as f32 + y as f32 * 0.5 + z as f32 * 0.2
        });
        let near = |a: f32, b: f32| assert!((a - b).abs() < 1e-5, "{a} is not {b}");
        near(seen(&p, -2.0, 0.5, 10.0), 1.0);
        near(seen(&p, 0.0, 2.0, 12.0), 2.7);
        near(seen(&p, -1.0, 1.25, 11.0), 1.0 + 0.5 + 0.25 + 0.1);
        // Outside: as at the edge.
        near(seen(&p, 90.0, -5.0, 11.0), 3.1);
        near(seen(&p, -90.0, 50.0, -90.0), 1.5);
        // Nonsense must not get far.
        assert!(seen(&p, f32::NAN, 0.0, f32::INFINITY).is_finite());
    }

    #[test]
    fn probes_inside_things_do_not_count() {
        // The middle column says 9, but is not valid.
        let p = probes("101101101101", |x, _, _| if x == 1 { 9.0 } else { 1.0 });
        assert!((seen(&p, -1.0, 1.0, 11.0) - 1.0).abs() < 0.1);
        // Exactly there is nothing else, and no jump on the way.
        assert!((seen(&p, 0.0, 1.0, 11.0) - 9.0).abs() < 1e-4);
        // Dark on all sides: inside a roof, even if it is called valid.
        let p = probes("111111111111", |x, _, _| if x == 1 { 0.1 } else { 1.0 });
        assert!(seen(&p, -0.4, 1.0, 11.0) > 0.95);
    }

    #[test]
    fn sides_and_order_are_those_of_the_file() {
        let mut p = probes("111111111111", |_, _, _| 0.0);
        p.colors = vec![std::array::from_fn(|i| i as f32); 12];
        let AmbientLight::Cube(cube) = p.at(Vec3::ZERO) else {
            panic!("no cube");
        };
        let up = cube.facing(Vec3::Y);
        assert!((up.r - 6.0).abs() < 0.05 && (up.b - 8.0).abs() < 0.05);
        let AmbientLight::Cube(beside) = p.beside(Vec3::ZERO, 3.0) else {
            panic!("no cube");
        };
        assert!((beside.facing(Vec3::Z).g - 13.0).abs() < 0.05);
    }

    #[test]
    fn broken_probes_are_refused() {
        let file = |change: fn(&mut ProbeFile)| {
            let mut file = ProbeFile {
                version: VERSION,
                origin: [0.0; 3],
                spacing: [1.0; 3],
                counts: [1, 1, 1],
                valid: "1".into(),
                colors: vec![[1.0; 18]],
            };
            change(&mut file);
            Probes::new(file)
        };
        assert!(file(|_| {}).is_ok());
        assert!(file(|f| f.version = 2).is_err());
        assert!(file(|f| f.counts = [0, 1, 1]).is_err());
        assert!(file(|f| f.counts = [usize::MAX, 2, 1]).is_err());
        assert!(file(|f| f.valid.clear()).is_err());
        assert!(file(|f| f.spacing[1] = 0.0).is_err());
        assert!(file(|f| f.colors[0][3] = f32::NAN).is_err());
    }

    fn town() -> (BTreeMap<String, Rectangle>, Vec<Lightmapped>) {
        let thing = |id: &str, x: f32| Lightmapped {
            id: id.into(),
            model: "crate.gltf".into(),
            at: Vec3::new(x, 0.0, 1.0),
            ground: 0.0,
        };
        let present = vec![thing("crate-0", 1.2345), thing("crate-1", 4.0)];
        let baked = present.iter().map(|t| {
            let r = Rectangle {
                model: t.model.clone(),
                at: t.at.to_array().map(|c| (c * 1000.0).round() / 1000.0),
                offset: [0.0; 2],
                scale: [0.5; 2],
            };
            (t.id.clone(), r)
        });
        (baked.collect(), present)
    }

    #[test]
    fn a_bake_must_fit_the_map() {
        let (baked, present) = town();
        assert_eq!(check(&baked, &present), Ok(()));
        // Hills came after the light was computed.
        let mut lifted = present.clone();
        (lifted[0].at.y, lifted[0].ground) = (1.5, 1.5);
        assert_eq!(check(&baked, &lifted), Ok(()));
        let stale = |change: fn(&mut Vec<Lightmapped>)| {
            let mut present = present.clone();
            change(&mut present);
            match check(&baked, &present) {
                Err(Problem::Stale(why)) => why,
                other => panic!("{other:?}"),
            }
        };
        assert_eq!(stale(|p| p[0].at.x += 0.01), "crate-0 has moved");
        assert_eq!(stale(|p| p[0].at.y = 0.5), "crate-0 has moved");
        assert_eq!(stale(|p| p[0].at.x = f32::NAN), "crate-0 has moved");
        assert_eq!(
            stale(|p| p[1].model = "x".into()),
            "crate-1 was a crate.gltf"
        );
        assert_eq!(
            stale(|p| p[1].id = "a".into()),
            "a is new, and 1 more differences"
        );
        assert_eq!(stale(|p| p.truncate(1)), "crate-1 is gone");
    }

    #[test]
    fn missing_and_broken_files_are_told_apart() {
        let folder = std::env::temp_dir().join(format!("mmo-baked-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        assert_eq!(read(&folder, "town").err(), Some(Problem::Missing));
        std::fs::write(folder.join("town.lightmap.json"), "{").unwrap();
        let error = read(&folder, "town").err();
        // One of three files, and that one cut off.
        assert!(matches!(error, Some(Problem::Broken(_))), "{error:?}");
        std::fs::remove_dir_all(&folder).unwrap();
    }

    #[test]
    fn the_files_in_the_repository_can_be_read() {
        // Whether they still fit is only said in the game: maps may change
        // before somebody has computed the light again.
        let data = testing::lands();
        let textures = Textures::load(&testing::assets()).unwrap();
        for map in data.maps.values() {
            let files = match read(&testing::assets().join("lightmaps"), &map.key) {
                Ok(files) => files,
                Err(Problem::Missing) => continue,
                Err(problem) => panic!("{}: {problem}", map.key),
            };
            let bounds = |_: Prop| (Vec3::NEG_ONE, Vec3::ONE);
            let present = Plan::new(map, &textures, bounds).unwrap().lightmapped(map);
            // An open place gets about what the light map says.
            let open = files.probes.mixed(Vec3::new(0.0, 1.0, 2.0));
            assert!((0.4..0.55).contains(&open[7]), "{}: {}", map.key, open[7]);
            assert!(present.iter().any(|t| t.id == "ground"));
            assert!(files.rectangles.contains_key("ground"));
        }
    }
}
