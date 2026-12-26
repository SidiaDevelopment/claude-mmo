//! What the player needs of the thing that draws. The engine is one; a
//! [`Recording`] is another, for tests without a graphics card.

use engine::{
    Color, Context, EffectLook, EffectShape, Mat4, ParticleStyle, Plume, PointLight, RibbonPoint,
    Vec3,
};

/// The names of the pictures of a look, as the file has them. The look itself
/// has the pictures only once the [`Library`](crate::Library) has loaded them
/// with a graphics card.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct PictureNames<'a> {
    pub picture: Option<&'a str>,
    pub mask: Option<&'a str>,
}

/// Where effects are shown. Surfaces, ribbons, lights, the darkening and the
/// flash are for one frame and are given again in the next; particles live on by themselves
/// once begun.
pub trait Stage {
    /// A surface in this frame; see `Context::draw_effect`.
    fn surface(
        &mut self,
        shape: EffectShape,
        transform: Mat4,
        look: &EffectLook,
        names: PictureNames<'_>,
    );

    /// A ribbon in this frame, the newest edge first; see `Context::draw_ribbon`.
    fn ribbon(&mut self, points: &[RibbonPoint], look: &EffectLook, names: PictureNames<'_>);

    /// A light in this frame; see `Context::draw_light`.
    fn light(&mut self, light: PointLight);

    /// A cloud of smoke with a body in this frame; see `Context::draw_plume`.
    fn plume(&mut self, transform: Mat4, plume: &Plume);

    /// Darkens the world in this frame, 0 (not at all) to 1 (black); see
    /// `Context::dim_scene`. The player asks once in a frame, and only when
    /// something is darkened: it has already chosen the strongest of all
    /// layers and effects for the camera that it was given. Not asked again,
    /// the world is as bright as ever.
    fn dim(&mut self, amount: f32);

    /// Fills the whole picture of the world with light of this colour (red,
    /// green and blue from 0 to 1, as the screen shows them) in this frame: 0
    /// not at all, 1 nothing but the colour; see `Context::flash_scene`. Like
    /// [`dim`](Self::dim) the player asks once in a frame, with the strongest
    /// of all layers and effects for its camera, and only when there is one.
    fn flash(&mut self, color: [f32; 3], amount: f32);

    /// A sound begins now and is played once to its end: the name of a file in
    /// `sounds`, where it comes from, how loud it is there (0 to 1) and the
    /// metres beyond which nothing of it is heard. The engine alone does not
    /// know the files and plays nothing: a game that has them takes this.
    fn sound(&mut self, _name: &str, _place: Vec3, _volume: f32, _reach: f32) {}

    /// A sound that goes on is heard in this frame; given again in the next
    /// for as long as it lasts. As [`sound`](Self::sound) otherwise.
    fn hum(&mut self, _name: &str, _place: Vec3, _volume: f32, _reach: f32) {}

    /// So many particles that began at `time`, which is now or a little
    /// earlier, on the clock that [`particle_time`](Self::particle_time) sets.
    fn burst(&mut self, style: &ParticleStyle, place: Mat4, count: u32, time: f64);

    /// What time it is for the particles. The player says so at the end of
    /// every update and every seek.
    fn particle_time(&mut self, time: f64);

    /// Removes every particle at once, before an effect is played again from
    /// its beginning.
    fn clear_particles(&mut self);
}

/// The engine. Mind that this takes over the clock of **all** particles of the
/// context: after [`Player::update`](crate::Player::update) it stands at the
/// time that was given there, as with `Context::set_particle_time(Some(time))`.
/// A game that gives `ctx.elapsed()` in every frame notices nothing.
impl Stage for Context {
    fn surface(
        &mut self,
        shape: EffectShape,
        transform: Mat4,
        look: &EffectLook,
        _names: PictureNames<'_>,
    ) {
        self.draw_effect(shape, transform, look);
    }

    fn ribbon(&mut self, points: &[RibbonPoint], look: &EffectLook, _names: PictureNames<'_>) {
        self.draw_ribbon(points, look);
    }

    fn light(&mut self, light: PointLight) {
        self.draw_light(light);
    }

    fn plume(&mut self, transform: Mat4, plume: &Plume) {
        self.draw_plume(transform, plume);
    }

    fn dim(&mut self, amount: f32) {
        self.dim_scene(amount);
    }

    fn flash(&mut self, [r, g, b]: [f32; 3], amount: f32) {
        self.flash_scene(Color::linear(r, g, b), amount);
    }

    fn burst(&mut self, style: &ParticleStyle, place: Mat4, count: u32, time: f64) {
        // The engine begins a burst at the time of its clock.
        self.set_particle_time(Some(time));
        Context::burst(self, style, place, count);
    }

    fn particle_time(&mut self, time: f64) {
        self.set_particle_time(Some(time));
    }

    fn clear_particles(&mut self) {
        Context::clear_particles(self);
    }
}

/// One thing that a [`Recording`] was asked to do.
#[derive(Debug, Clone, PartialEq)]
pub enum Call {
    Surface {
        shape: EffectShape,
        transform: Mat4,
        look: EffectLook,
        picture: Option<String>,
        mask: Option<String>,
    },
    Ribbon {
        points: Vec<RibbonPoint>,
        look: EffectLook,
        picture: Option<String>,
        mask: Option<String>,
    },
    Light(PointLight),
    Plume {
        transform: Mat4,
        plume: Plume,
    },
    Dim(f32),
    Sound {
        name: String,
        place: Vec3,
        volume: f32,
        reach: f32,
    },
    Hum {
        name: String,
        place: Vec3,
        volume: f32,
    },
    Flash {
        color: [f32; 3],
        amount: f32,
    },
    Burst {
        style: ParticleStyle,
        place: Mat4,
        count: u32,
        time: f64,
    },
    ParticleTime(f64),
    ClearParticles,
}

/// A stage that draws nothing and writes down what it was asked for, in order.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Recording {
    pub calls: Vec<Call>,
}

impl Recording {
    pub fn new() -> Self {
        Self::default()
    }

    /// Forgets everything, as the engine forgets surfaces and lights after a
    /// frame.
    pub fn clear(&mut self) {
        self.calls.clear();
    }

    /// The surfaces: shape, transform and look.
    pub fn surfaces(&self) -> Vec<(EffectShape, Mat4, &EffectLook)> {
        let mut found = Vec::new();
        for call in &self.calls {
            if let Call::Surface {
                shape,
                transform,
                look,
                ..
            } = call
            {
                found.push((*shape, *transform, look));
            }
        }
        found
    }

    /// The points of each ribbon.
    pub fn ribbons(&self) -> Vec<&[RibbonPoint]> {
        let mut found = Vec::new();
        for call in &self.calls {
            if let Call::Ribbon { points, .. } = call {
                found.push(points.as_slice());
            }
        }
        found
    }

    pub fn lights(&self) -> Vec<PointLight> {
        let mut found = Vec::new();
        for call in &self.calls {
            if let Call::Light(light) = call {
                found.push(*light);
            }
        }
        found
    }

    /// The clouds of smoke: where and what.
    pub fn plumes(&self) -> Vec<(Mat4, &Plume)> {
        let mut found = Vec::new();
        for call in &self.calls {
            if let Call::Plume { transform, plume } = call {
                found.push((*transform, plume));
            }
        }
        found
    }

    /// By how much the world was darkened: 0 if nothing asked for it.
    pub fn dimmed(&self) -> f32 {
        let amounts = self.calls.iter().filter_map(|call| match call {
            Call::Dim(amount) => Some(*amount),
            _ => None,
        });
        amounts.fold(0.0, f32::max)
    }

    /// The flash that filled the picture: its colour and how much of it, the
    /// strongest if there were several; nothing if none was asked for.
    pub fn flashed(&self) -> Option<([f32; 3], f32)> {
        let flashes = self.calls.iter().filter_map(|call| match call {
            Call::Flash { color, amount } => Some((*color, *amount)),
            _ => None,
        });
        flashes.fold(None, |best, flash| match best {
            Some((_, amount)) if amount >= flash.1 => best,
            _ => Some(flash),
        })
    }

    /// The sounds that began, by their names.
    pub fn sounds(&self) -> Vec<&str> {
        let sounds = self.calls.iter().filter_map(|call| match call {
            Call::Sound { name, .. } => Some(name.as_str()),
            _ => None,
        });
        sounds.collect()
    }

    /// The sounds that went on, with how loud they were.
    pub fn hums(&self) -> Vec<(&str, f32)> {
        let hums = self.calls.iter().filter_map(|call| match call {
            Call::Hum { name, volume, .. } => Some((name.as_str(), *volume)),
            _ => None,
        });
        hums.collect()
    }

    /// The bursts: how many, where and when.
    pub fn bursts(&self) -> Vec<(u32, Mat4, f64)> {
        let mut found = Vec::new();
        for call in &self.calls {
            if let Call::Burst {
                count, place, time, ..
            } = call
            {
                found.push((*count, *place, *time));
            }
        }
        found
    }

    /// How many particles were begun in all.
    pub fn particles(&self) -> u32 {
        self.bursts().iter().map(|(count, ..)| count).sum()
    }
}

impl Stage for Recording {
    fn surface(
        &mut self,
        shape: EffectShape,
        transform: Mat4,
        look: &EffectLook,
        names: PictureNames<'_>,
    ) {
        self.calls.push(Call::Surface {
            shape,
            transform,
            look: look.clone(),
            picture: names.picture.map(str::to_owned),
            mask: names.mask.map(str::to_owned),
        });
    }

    fn ribbon(&mut self, points: &[RibbonPoint], look: &EffectLook, names: PictureNames<'_>) {
        self.calls.push(Call::Ribbon {
            points: points.to_vec(),
            look: look.clone(),
            picture: names.picture.map(str::to_owned),
            mask: names.mask.map(str::to_owned),
        });
    }

    fn light(&mut self, light: PointLight) {
        self.calls.push(Call::Light(light));
    }

    fn plume(&mut self, transform: Mat4, plume: &Plume) {
        self.calls.push(Call::Plume {
            transform,
            plume: plume.clone(),
        });
    }

    fn dim(&mut self, amount: f32) {
        self.calls.push(Call::Dim(amount));
    }

    fn flash(&mut self, color: [f32; 3], amount: f32) {
        self.calls.push(Call::Flash { color, amount });
    }

    fn sound(&mut self, name: &str, place: Vec3, volume: f32, reach: f32) {
        self.calls.push(Call::Sound {
            name: name.to_owned(),
            place,
            volume,
            reach,
        });
    }

    fn hum(&mut self, name: &str, place: Vec3, volume: f32, _reach: f32) {
        self.calls.push(Call::Hum {
            name: name.to_owned(),
            place,
            volume,
        });
    }

    fn burst(&mut self, style: &ParticleStyle, place: Mat4, count: u32, time: f64) {
        self.calls.push(Call::Burst {
            style: style.clone(),
            place,
            count,
            time,
        });
    }

    fn particle_time(&mut self, time: f64) {
        self.calls.push(Call::ParticleTime(time));
    }

    fn clear_particles(&mut self) {
        self.calls.push(Call::ClearParticles);
    }
}

/// A sound of an effect, as a [`Listening`] stage heard it.
#[derive(Debug, Clone, PartialEq)]
pub struct EffectSound {
    /// The name of a file in `sounds`, without `.wav`.
    pub name: String,
    pub place: Vec3,
    /// 0 to 1 at its place.
    pub volume: f32,
    /// Metres beyond which nothing of it is heard.
    pub reach: f32,
    /// Goes on: heard in this frame, and given again in the next.
    pub goes_on: bool,
}

impl EffectSound {
    /// How loud it is for ears at this place, 0 to 1: all of its volume at its
    /// own place, less further away as a shake gets weaker, nothing beyond its
    /// reach.
    pub fn heard_at(&self, ears: Vec3) -> f32 {
        let near = (1.0 - ears.distance(self.place) / self.reach).clamp(0.0, 1.0);
        if near.is_finite() {
            self.volume * near * near
        } else {
            0.0
        }
    }
}

/// Another stage that also keeps the sounds, for a game to play them: the
/// engine knows no files. Clear `heard` before every update.
pub struct Listening<'a, S: Stage> {
    pub stage: &'a mut S,
    /// `false`: no new particles begin.
    pub particles: bool,
    pub heard: &'a mut Vec<EffectSound>,
}

impl<S: Stage> Stage for Listening<'_, S> {
    fn surface(
        &mut self,
        shape: EffectShape,
        transform: Mat4,
        look: &EffectLook,
        names: PictureNames<'_>,
    ) {
        self.stage.surface(shape, transform, look, names);
    }

    fn ribbon(&mut self, points: &[RibbonPoint], look: &EffectLook, names: PictureNames<'_>) {
        self.stage.ribbon(points, look, names);
    }

    fn light(&mut self, light: PointLight) {
        self.stage.light(light);
    }

    fn plume(&mut self, transform: Mat4, plume: &Plume) {
        self.stage.plume(transform, plume);
    }

    fn dim(&mut self, amount: f32) {
        self.stage.dim(amount);
    }

    fn flash(&mut self, color: [f32; 3], amount: f32) {
        self.stage.flash(color, amount);
    }

    fn sound(&mut self, name: &str, place: Vec3, volume: f32, reach: f32) {
        self.heard.push(EffectSound {
            name: name.to_owned(),
            place,
            volume,
            reach,
            goes_on: false,
        });
    }

    fn hum(&mut self, name: &str, place: Vec3, volume: f32, reach: f32) {
        self.heard.push(EffectSound {
            name: name.to_owned(),
            place,
            volume,
            reach,
            goes_on: true,
        });
    }

    fn burst(&mut self, style: &ParticleStyle, place: Mat4, count: u32, time: f64) {
        if self.particles {
            self.stage.burst(style, place, count, time);
        }
    }

    fn particle_time(&mut self, time: f64) {
        self.stage.particle_time(time);
    }

    fn clear_particles(&mut self) {
        self.stage.clear_particles();
    }
}
