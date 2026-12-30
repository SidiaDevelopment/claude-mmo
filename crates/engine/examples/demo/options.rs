use std::path::{Path, PathBuf};

use engine::{
    AmbientOcclusion, Bloom, CloudQuality, Cloudscape, Effects, LightLevels, Lighting,
    LocalLighting, Night, NightLook, ShadowQuality, Sky, SurfaceDetail, Vec3, WaterQuality,
};

pub const USAGE: &str = "options:
  --screenshot <path>  save a PNG after --frames frames, then exit
  --frames <n>         number of frames to render before that (default 120);
                       with --stress: to measure (default 1000)
  --size <w>x<h>       window size in pixels (default 1280x720)
  --position <x>,<y>   window position on the desktop
  --no-focus           do not take keyboard focus
  --no-vsync           render as fast as possible
  --no-shadows         start with shadows switched off
  --effects <list>     the lighting effects to start with: all (default), none,
                       or some of sky,ao,ao-low,tone,fog,bumps (normal maps),
                       displaced (and displacement); flat takes both away again
  --gpu-times          print the median time of each pass on the graphics card
                       at the end
  --assets <dir>       where models and sounds are (default: the repository's)
  --target <x>,<z>     the ground position the camera looks at (default 0,0)
  --distance <metres>  starting camera distance (default 13)
  --angle <degrees>    starting camera angle (default 25)
  --pitch <degrees>    how far the camera looks down (default 24)
  --clip <name>        clip played at the start (default idle)
  --time <seconds>     freeze all animations at this time
  --sheet <model>      instead of the scene: every clip of a model at eight
                       points in time
  --model <file>       instead of the scene: this glTF file on the ground
  --surface            instead of the scene: normal maps, highlights and
                       displaced ground
  --grass              instead of the scene: a field of real grass
  --plants <n>         with --grass: per square metre (default 90)
  --blades <n>         with --grass: per plant (default 3)
  --blade <m>,<m>      with --grass: height and width (default 0.3,0.014)
  --field <m>          with --grass: length of its sides (default 60)
  --density <part>     with --grass: how many of the plants to draw (default 1)
  --reach <m>,<m>      with --grass: where it begins and ends to fade
                       (default 35,55)
  --wind <strength>    with --grass: 0 to 1 (default 0.35); --time sets its
                       time
  --look-at <m>        with --grass or --outdoors: height of the point the camera looks at
                       (default 1)
  --grass-shadows, --grass-occlusion   with --grass: more passes with grass
  --sun <deg>,<deg>    with --surface, --grass, --outdoors, --street or --sky: how high the sun is and from where it
                       shines, as --angle (default 40,80)
  --relief <m>,<level> with --surface: height of the ground and which part of
                       it stays in place (default 0.04,0.6)
  --spacing <m>        with --surface: between its vertices (default 0.05)
  --fade <m>,<m>       with --surface: where it gets flat (default 7,10)
  --street             instead of the scene: trees and houses along a street 150 m
                       long, with bushes, flowers and grass; uses --sun, --wind,
                       --plants, --look-at and --time
  --shadows <quality>  single (default), low, medium, high, or
                       <cascades>,<texels>,<first m>,<distance m>
  --show-cascades      colours the shadow maps
  --no-reuse           draws all shadow maps in every frame
  --sway <factor>      with --street: on how much plants move (default 1);
                       0: they are drawn as meshes that cannot
  --through <factor>   with --street: light through leaves (default 1)
  --lamps              with --street: lanterns, and smoke from the chimneys
  --shift <x>,<z>      moves the camera and its target, in metres
  --glow               instead of the scene: lamps and particles at dusk; also
                       takes --look-at and --sun
  --day                with --glow: in the usual light
  --fog <m>,<m>        with --glow: where the fog begins and ends
  --no-particles       with --glow: only what glows
  --particles <n>      with --glow: this many clouds instead of everything else
  --hard               with --glow: particles do not fade in front of things
  --chimney <x>,<z>    with --glow: where the smoke comes from (default 6.4,-13.2)
  --vfx                instead of the scene: surfaces of light, a ribbon and
                       particles for spells; also takes --look-at, --day, --fog,
                       --no-particles and --time; best with --bloom 0.25
  --bloom <part>       glow around bright things, everywhere (default: none)
  --bloom-from <n>     how bright they have to be (default 4)
  --bloom-radius <n>   0 to 1 (default 0.7)
  --emissive <n>       brightness of glowing surfaces (default 1)
  --outdoors           instead of the scene: metal and rough things, sheds and
                       hills, for the sky
  --sky                a calculated sky, in every scene, with the light of its
                       sun; for repeatable pictures also --clouds
  --clouds <c>,<s>     with --sky: cover from 0 to 1, and stop them at this time
  --haze <n>           with --sky: 0 is clear air, 1 a fine day, 5 milky
  --volume <quality>   with --sky: clouds with a thickness: low, medium, high
  --cloud-heights <m>,<m>  where they begin and end (default 900,3000)
  --cloud-scale <n>    how large they are (default 1)
  --cloud-shadows <n>  how dark their shadows are (default 0.95)
  --spin <n>,<deg>     from this frame on the camera looks this much further
                       to the right
  --moving-sun         with --sky: the sun moves a little in every frame
  --night <h>,<age>    with --sky: sun, moon and stars at this hour, instead of
                       --sun; age of the moon from 0 (new) to 1, 0.5 is full
  --latitude <deg>     with --night (default 45)
  --night-light <n>    with --night: factor on its light (default 1)
  --hours <n>          with --night: pass in each frame
  --no-stars           with --night
  --night-look <d>,<b> how much paler and bluer dark tones are at night
                       (default 0.5,0.4)
  --lighting <level>   with --outdoors: low, medium (default) or high
  --levels <sun>,<sky> factors on the light of both (default 1,1)
  --dim <part>         darkens the world as a spell does, in every scene: 0 not
                       at all (default), 1 black; lamps and effects stay bright
  --lit <what>         instead of the scene: local lights with a fire, a wall that
                       spells fly along, a portal, a spot, or many; goes with
                       --sky --night 22,0.5
  --lights <n>         with --lit many: how many (default 200); with --street:
                       this many of the lanterns, and more behind them, have
                       light (default 0); with --glow: 1 for light of the lamp,
                       torch and portal; with --grass: 1 for a lantern; 0 everywhere: none
  --flash <s>          with --lit wall: the spell struck this long ago
  --light-shadows <n>  how many local lights have shadows (default 2)
  --light-updates <n>  how many of their shadow maps are drawn in a frame
                       (default 8)
  --light-texels <n>   along the side of each (default 512)
  --beach              instead of the scene: the sea, a pier and boats; uses --sun,
                       --look-at, --time (of the waves too), and --lamps for
                       light on the pier
  --sea-state <n>      with --beach: from 0 (calm, the default) to 1 (storm)
  --water <quality>    with --beach: off, low, medium (default), high
  --figure <x>,<z>     with --beach: where somebody stands (default 9,12), and
  --figure-at <y>,<deg>   how high and turned to where (default 0,0)
  --stress             instead of the scene: 5000 static and 300 animated
                       instances; prints frame times and exits
  --scale <n>          with --stress: that many times the instances";

#[derive(Clone)]
pub struct Options {
    pub screenshot: Option<PathBuf>,
    pub frames: Option<u64>,
    pub size: (u32, u32),
    pub position: Option<(i32, i32)>,
    pub focus: bool,
    pub vsync: bool,
    pub shadows: bool,
    pub shadow_quality: ShadowQuality,
    pub show_cascades: bool,
    pub street: bool,
    pub lamps: bool,
    pub sway: f32,
    pub through: f32,
    pub shift: (f32, f32),
    pub effects: Effects,
    pub gpu_times: bool,
    pub assets: PathBuf,
    pub target: (f32, f32),
    pub distance: f32,
    pub angle: f32,
    pub pitch: f32,
    pub clip: String,
    pub time: Option<f32>,
    pub sheet: Option<String>,
    pub model: Option<PathBuf>,
    pub surface: bool,
    pub sun: (f32, f32),
    pub outdoors: bool,
    pub sky: Option<Sky>,
    pub moving_sun: bool,
    pub cloudscape: Option<Cloudscape>,
    /// From a frame on, by an angle.
    pub spin: Option<(u64, f32)>,
    /// Hour and age of the moon.
    pub night: Option<(f32, f32)>,
    pub latitude: f32,
    pub night_light: f32,
    pub hours: f32,
    pub stars: bool,
    pub night_look: NightLook,
    pub lighting: Lighting,
    pub levels: LightLevels,
    pub dim: f32,
    pub grass: bool,
    pub plants: f32,
    pub blades: u32,
    pub blade: (f32, f32),
    pub field: f32,
    pub density: f32,
    pub reach: (f32, f32),
    pub wind: f32,
    pub look_at: f32,
    pub grass_shadows: bool,
    pub grass_occlusion: bool,
    pub relief: (f32, f32),
    pub spacing: f32,
    pub fade: (f32, f32),
    pub glow: bool,
    pub vfx: bool,
    pub day: bool,
    pub fog: Option<(f32, f32)>,
    pub no_particles: bool,
    pub hard: bool,
    pub particles: Option<u32>,
    pub chimney: (f32, f32),
    pub bloom: Option<Bloom>,
    pub emissive: f32,
    pub lit: Option<String>,
    pub lights: Option<u32>,
    pub flash: Option<f32>,
    pub local: LocalLighting,
    pub beach: bool,
    pub sea_state: f32,
    pub water: WaterQuality,
    /// X, height, angle and Z.
    pub figure: (f32, f32, f32, f32),
    pub stress: bool,
    pub scale: u32,
}

impl Options {
    pub fn parse() -> Result<Self, String> {
        let mut options = Self {
            screenshot: None,
            frames: None,
            size: (1280, 720),
            position: None,
            focus: true,
            vsync: true,
            shadows: true,
            shadow_quality: ShadowQuality::SINGLE,
            show_cascades: false,
            street: false,
            lamps: false,
            sway: 1.0,
            through: 1.0,
            shift: (0.0, 0.0),
            effects: Effects::ALL,
            gpu_times: false,
            assets: Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets"),
            target: (0.0, 0.0),
            distance: 13.0,
            angle: 25.0,
            pitch: 24.0,
            clip: "idle".into(),
            time: None,
            sheet: None,
            model: None,
            surface: false,
            sun: (40.0, 80.0),
            outdoors: false,
            sky: None,
            moving_sun: false,
            cloudscape: None,
            spin: None,
            night: None,
            latitude: 45.0,
            night_light: 1.0,
            hours: 0.0,
            stars: true,
            night_look: NightLook::default(),
            lighting: Lighting::default(),
            levels: LightLevels::default(),
            dim: 0.0,
            grass: false,
            plants: 90.0,
            blades: 3,
            blade: (0.3, 0.014),
            field: 60.0,
            density: 1.0,
            reach: (35.0, 55.0),
            wind: 0.35,
            look_at: 1.0,
            grass_shadows: false,
            grass_occlusion: false,
            relief: (0.04, 0.6),
            spacing: 0.05,
            fade: (7.0, 10.0),
            glow: false,
            vfx: false,
            day: false,
            fog: None,
            no_particles: false,
            hard: false,
            particles: None,
            chimney: (6.4, -13.2),
            bloom: None,
            emissive: 1.0,
            lit: None,
            lights: None,
            flash: None,
            local: LocalLighting::default(),
            beach: false,
            sea_state: 0.0,
            water: WaterQuality::Medium,
            figure: (9.0, 0.0, 0.0, 12.0),
            stress: false,
            scale: 1,
        };
        let mut reuse = true;
        let mut args = std::env::args().skip(1);
        while let Some(arg) = args.next() {
            let mut value = || args.next().ok_or(format!("{arg} needs a value"));
            match arg.as_str() {
                "--screenshot" => options.screenshot = Some(value()?.into()),
                "--frames" => options.frames = Some(number(&arg, &value()?)?),
                "--size" => options.size = pair(&arg, &value()?, 'x')?,
                "--position" => options.position = Some(pair(&arg, &value()?, ',')?),
                "--no-focus" => options.focus = false,
                "--no-vsync" => options.vsync = false,
                "--no-shadows" => options.shadows = false,
                "--effects" => options.effects = effects(&value()?)?,
                "--gpu-times" => options.gpu_times = true,
                "--assets" => options.assets = value()?.into(),
                "--target" => options.target = pair(&arg, &value()?, ',')?,
                "--distance" => options.distance = number(&arg, &value()?)?,
                "--angle" => options.angle = number(&arg, &value()?)?,
                "--pitch" => options.pitch = number(&arg, &value()?)?,
                "--clip" => options.clip = value()?,
                "--time" => options.time = Some(number(&arg, &value()?)?),
                "--sheet" => options.sheet = Some(value()?),
                "--model" => options.model = Some(value()?.into()),
                "--scale" => options.scale = number::<u32>(&arg, &value()?)?.max(1),
                "--grass" => options.grass = true,
                "--plants" => options.plants = number(&arg, &value()?)?,
                "--blades" => options.blades = number(&arg, &value()?)?,
                "--blade" => options.blade = pair(&arg, &value()?, ',')?,
                "--field" => options.field = number(&arg, &value()?)?,
                "--density" => options.density = number(&arg, &value()?)?,
                "--reach" => options.reach = pair(&arg, &value()?, ',')?,
                "--wind" => options.wind = number(&arg, &value()?)?,
                "--look-at" => options.look_at = number(&arg, &value()?)?,
                "--grass-shadows" => options.grass_shadows = true,
                "--grass-occlusion" => options.grass_occlusion = true,
                "--outdoors" => options.outdoors = true,
                "--sky" => _ = options.sky.get_or_insert_default(),
                "--clouds" => {
                    let (cover, time) = pair(&arg, &value()?, ',')?;
                    let clouds = &mut options.sky.get_or_insert_default().clouds;
                    clouds.cover = cover;
                    clouds.time = Some(f64::from(time));
                }
                "--haze" => {
                    options.sky.get_or_insert_default().haze = number(&arg, &value()?)?;
                }
                "--volume" => {
                    options.cloudscape.get_or_insert_default().quality = match &*value()? {
                        "low" => CloudQuality::Low,
                        "medium" => CloudQuality::Medium,
                        "high" => CloudQuality::High,
                        other => return Err(format!("unknown cloud quality {other}")),
                    };
                }
                "--cloud-heights" => {
                    let clouds = options.cloudscape.get_or_insert_default();
                    (clouds.base, clouds.top) = pair(&arg, &value()?, ',')?;
                }
                "--cloud-scale" => {
                    let clouds = options.cloudscape.get_or_insert_default();
                    clouds.scale = number(&arg, &value()?)?;
                }
                "--cloud-shadows" => {
                    let clouds = options.cloudscape.get_or_insert_default();
                    clouds.shadows = number(&arg, &value()?)?;
                }
                "--spin" => {
                    let (frame, degrees) = pair::<f32>(&arg, &value()?, ',')?;
                    options.spin = Some((frame as u64, degrees));
                }
                "--moving-sun" => options.moving_sun = true,
                "--night" => options.night = Some(pair(&arg, &value()?, ',')?),
                "--latitude" => options.latitude = number(&arg, &value()?)?,
                "--night-light" => options.night_light = number(&arg, &value()?)?,
                "--hours" => options.hours = number(&arg, &value()?)?,
                "--no-stars" => options.stars = false,
                "--night-look" => {
                    let look = &mut options.night_look;
                    (look.desaturation, look.blue) = pair(&arg, &value()?, ',')?;
                }
                "--lighting" => {
                    options.lighting = match value()?.as_str() {
                        "low" => Lighting::Low,
                        "medium" => Lighting::Medium,
                        "high" => Lighting::High,
                        other => return Err(format!("unknown lighting {other}")),
                    }
                }
                "--levels" => {
                    (options.levels.sun, options.levels.sky) = pair(&arg, &value()?, ',')?;
                }
                "--dim" => options.dim = number::<f32>(&arg, &value()?)?.clamp(0.0, 1.0),
                "--surface" => options.surface = true,
                "--sun" => options.sun = pair(&arg, &value()?, ',')?,
                "--relief" => options.relief = pair(&arg, &value()?, ',')?,
                "--spacing" => options.spacing = number::<f32>(&arg, &value()?)?.clamp(0.01, 4.0),
                "--fade" => options.fade = pair(&arg, &value()?, ',')?,
                "--street" => options.street = true,
                "--shadows" => options.shadow_quality = shadow_quality(&value()?)?,
                "--lamps" => options.lamps = true,
                "--show-cascades" => options.show_cascades = true,
                "--no-reuse" => reuse = false,
                "--sway" => options.sway = number(&arg, &value()?)?,
                "--through" => options.through = number(&arg, &value()?)?,
                "--shift" => options.shift = pair(&arg, &value()?, ',')?,
                "--glow" => options.glow = true,
                "--vfx" => options.vfx = true,
                "--day" => options.day = true,
                "--fog" => options.fog = Some(pair(&arg, &value()?, ',')?),
                "--hard" => options.hard = true,
                "--no-particles" => options.no_particles = true,
                "--particles" => options.particles = Some(number(&arg, &value()?)?),
                "--chimney" => options.chimney = pair(&arg, &value()?, ',')?,
                "--bloom" => {
                    let bloom = options.bloom.get_or_insert_default();
                    bloom.intensity = number(&arg, &value()?)?;
                }
                "--bloom-from" => {
                    let bloom = options.bloom.get_or_insert_default();
                    bloom.threshold = number(&arg, &value()?)?;
                }
                "--bloom-radius" => {
                    let bloom = options.bloom.get_or_insert_default();
                    bloom.radius = number(&arg, &value()?)?;
                }
                "--emissive" => options.emissive = number(&arg, &value()?)?,
                "--lit" => options.lit = Some(value()?),
                "--lights" => options.lights = Some(number(&arg, &value()?)?),
                "--flash" => options.flash = Some(number(&arg, &value()?)?),
                "--light-shadows" => options.local.shadows = number(&arg, &value()?)?,
                "--light-updates" => options.local.shadow_updates = number(&arg, &value()?)?,
                "--light-texels" => options.local.shadow_resolution = number(&arg, &value()?)?,
                "--beach" => options.beach = true,
                "--sea-state" => options.sea_state = number(&arg, &value()?)?,
                "--water" => {
                    options.water = match &*value()? {
                        "off" => WaterQuality::Off,
                        "low" => WaterQuality::Low,
                        "medium" => WaterQuality::Medium,
                        "high" => WaterQuality::High,
                        other => return Err(format!("unknown water quality {other}")),
                    };
                }
                "--figure" => {
                    (options.figure.0, options.figure.3) = pair(&arg, &value()?, ',')?;
                }
                "--figure-at" => {
                    (options.figure.1, options.figure.2) = pair(&arg, &value()?, ',')?;
                }
                "--stress" => options.stress = true,
                _ => return Err(format!("unknown option {arg}")),
            }
        }
        options.shadow_quality.reuse = reuse;
        Ok(options)
    }

    /// The direction that the light of the sun travels in.
    pub fn sunbeam(&self) -> Vec3 {
        let (up, level) = self.sun.0.to_radians().sin_cos();
        let (sin, cos) = self.sun.1.to_radians().sin_cos();
        -Vec3::new(sin * level, up, cos * level)
    }

    /// After this many frames.
    pub fn night(&self, frames: u64) -> Option<Night> {
        let (hour, age) = self.night?;
        let hour = hour + self.hours * frames as f32;
        Some(Night {
            brightness: self.night_light,
            stars: if self.stars { 1.0 } else { 0.0 },
            time: self.time.map(f64::from),
            ..Night::at(hour, self.latitude, age)
        })
    }

    /// Nobody is watching: no window and no sound.
    pub fn unattended(&self) -> bool {
        self.screenshot.is_some() || self.stress
    }
}

fn shadow_quality(value: &str) -> Result<ShadowQuality, String> {
    let numbers: Vec<_> = value.split(',').collect();
    Ok(match numbers[..] {
        ["single"] => ShadowQuality::SINGLE,
        ["low"] => ShadowQuality::LOW,
        ["medium"] => ShadowQuality::MEDIUM,
        ["high"] => ShadowQuality::HIGH,
        [cascades, resolution, first, distance] => ShadowQuality {
            cascades: number("--shadows", cascades)?,
            resolution: number("--shadows", resolution)?,
            first: number("--shadows", first)?,
            distance: number("--shadows", distance)?,
            reuse: true,
            still: false,
            live: 0,
        },
        _ => return Err(format!("unknown shadow quality {value}")),
    })
}

fn effects(list: &str) -> Result<Effects, String> {
    let mut effects = Effects::NONE;
    for name in list.split(',') {
        match name {
            "all" => effects = Effects::ALL,
            "none" => effects = Effects::NONE,
            "sky" => effects.sky_light = true,
            "ao" => effects.ambient_occlusion = AmbientOcclusion::High,
            "ao-low" => effects.ambient_occlusion = AmbientOcclusion::Low,
            "tone" => effects.tone_mapping = true,
            "fog" => effects.fog = true,
            "bumps" => effects.surface_detail = SurfaceDetail::NormalMaps,
            "displaced" => effects.surface_detail = SurfaceDetail::Displacement,
            "flat" => effects.surface_detail = SurfaceDetail::Off,
            _ => return Err(format!("unknown effect {name}")),
        }
    }
    Ok(effects)
}

fn number<T: std::str::FromStr>(arg: &str, value: &str) -> Result<T, String> {
    value.parse().map_err(|_| format!("bad value for {arg}"))
}

fn pair<T: std::str::FromStr>(arg: &str, value: &str, separator: char) -> Result<(T, T), String> {
    let (a, b) = value
        .split_once(separator)
        .ok_or(format!("bad value for {arg}"))?;
    Ok((number(arg, a)?, number(arg, b)?))
}
