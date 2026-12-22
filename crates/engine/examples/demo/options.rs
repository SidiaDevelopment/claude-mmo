use std::path::{Path, PathBuf};

use engine::{AmbientOcclusion, Effects, SurfaceDetail};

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
                       or some of sky,ao,ao-low,tone,fog,baked,bumps (normal
                       maps), displaced (and displacement); no-baked and flat
                       take them away again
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
  --baked              instead of the scene: light maps, ambient cubes and
                       ground with layers, all made up
  --surface            instead of the scene: normal maps, highlights and
                       displaced ground
  --sun <deg>,<deg>    with --surface: how high the sun is and from where it
                       shines, as --angle (default 40,80)
  --relief <m>,<level> with --surface: height of the ground and which part of
                       it stays in place (default 0.04,0.6)
  --spacing <m>        with --surface: between its vertices (default 0.05)
  --fade <m>,<m>       with --surface: where it gets flat (default 7,10)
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
    pub baked: bool,
    pub surface: bool,
    pub sun: (f32, f32),
    pub relief: (f32, f32),
    pub spacing: f32,
    pub fade: (f32, f32),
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
            baked: false,
            surface: false,
            sun: (40.0, 80.0),
            relief: (0.04, 0.6),
            spacing: 0.05,
            fade: (7.0, 10.0),
            stress: false,
            scale: 1,
        };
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
                "--baked" => options.baked = true,
                "--surface" => options.surface = true,
                "--sun" => options.sun = pair(&arg, &value()?, ',')?,
                "--relief" => options.relief = pair(&arg, &value()?, ',')?,
                "--spacing" => options.spacing = number::<f32>(&arg, &value()?)?.clamp(0.01, 4.0),
                "--fade" => options.fade = pair(&arg, &value()?, ',')?,
                "--stress" => options.stress = true,
                _ => return Err(format!("unknown option {arg}")),
            }
        }
        Ok(options)
    }

    /// Nobody is watching: no window and no sound.
    pub fn unattended(&self) -> bool {
        self.screenshot.is_some() || self.stress
    }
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
            "baked" => effects.baked_light = true,
            "no-baked" => effects.baked_light = false,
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
