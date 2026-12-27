//! The model of the player's character, and how it stands on the ground.

use assets::{Assets, Handle, Reader};
use engine::{AnimatedModel, Animator, Context, Mat4, ModelError, Quat, Vec2, Vec3};
use scenery::land::{self, Land};

use crate::camera::Build;
use crate::fading::{self, Shown};

/// Below the folder of the assets.
pub const MODEL: &str = "models/player.glb";
/// Metres per second at which the feet of people do not slide.
pub const STRIDE: f32 = 4.8;
/// Within which grass gives way to a person.
pub const IN_GRASS: f32 = 0.75;
/// Half the distance between two feet: on a slope a person stands so much
/// deeper that neither is in the air.
const STANCE: f32 = 0.13;

pub struct PlayerModel {
    pub whole: Handle<AnimatedModel>,
    /// The same with more and more holes, see [`fading`].
    pub faded: Vec<AnimatedModel>,
    /// What the camera has to know about it.
    pub build: Build,
    /// What it was made of: when that changes, it has to be loaded again.
    pub files: Reader,
}

impl PlayerModel {
    pub fn load(ctx: &Context, assets: &Assets) -> Result<Self, ModelError> {
        let files = assets.reader();
        let player = files.animated(MODEL)?;
        let faded = fading::steps(&player.mesh).map(|mesh| {
            let mut faded = player.clone();
            faded.mesh = mesh;
            ctx.create_animated_model(&faded)
        });
        let rest = Animator::new(&player.rig);
        let top = player.mesh.bounds().map_or(1.8, |(_, high)| high.y);
        let joint = |name: &str| rest.joint(name).map(|at| at.w_axis.y);
        Ok(Self {
            build: Build::new(
                top,
                joint("chest").unwrap_or(top * 0.7),
                joint("head").unwrap_or(top * 0.84),
            ),
            faded: faded.collect::<Result<_, _>>()?,
            whole: assets.animated_of(ctx, MODEL, &player)?,
            files,
        })
    }

    /// The one to draw while `part` of it is to be seen, if any.
    pub fn shown(&self, part: f32) -> Option<AnimatedModel> {
        match fading::step(part) {
            Shown::Whole => self.whole.get(),
            Shown::Faded(step) => {
                let faded = self.faded.get(step).cloned();
                faded.or_else(|| self.whole.get())
            }
            Shown::Nothing => None,
        }
    }
}

/// Puts a body on the ground at `at`, facing `yaw`. `tilt`: the slope along which it
/// lies, none for who stands upright.
pub fn standing(land: &Land, at: Vec3, yaw: f32, tilt: Vec2) -> Mat4 {
    // Whoever lies along the slope has all feet on it.
    let slope = land.gradient(Vec2::new(at.x, at.z));
    let deeper = (slope - tilt).length() * STANCE;
    Mat4::from_translation(at - Vec3::Y * deeper)
        * Mat4::from_quat(Quat::from_rotation_arc(Vec3::Y, land::normal(tilt)))
        * Mat4::from_rotation_y(yaw)
}
