//! Effects from `assets/vfx`: the library of the files, what is playing, and
//! the trails of blades. `crates/vfx/VFX.md` describes the files.
//!
//! The player takes over the clock of all particles of the engine, also of
//! chimney smoke, fires and blows. It is given the engine's own clock here, the
//! one they have always run on, so nothing changes for them.

use std::collections::HashMap;

use engine::{Context, Mat4, MeshData, Quat, Vec3};
use ids::AssetId;
use protocol::EntityId;

use assets::Reader;
pub use vfx::EffectSound;
use vfx::{EffectId, EffectRef, Library, Listening, PlayError, Player, Point, Points, Shake};

/// The effect behind a blade that swings: `sword_trail`.
pub const SWORD_TRAIL: AssetId = AssetId::known("2bdc8f29-0d8d-4c7a-8d94-f1e1c54e566a");
/// The two ends of the blade, as that effect calls them.
const BLADE_BASE: &str = "blade_base";
const BLADE_TIP: &str = "blade_tip";

/// The parts of a body that an effect can follow: what an effect calls the
/// point in its `points`, and the joint of the model that it is. Besides
/// these, `origin` is at the feet and faces as the body does, and
/// `blade_base` and `blade_tip` are the two ends of a drawn weapon.
pub const BODY_POINTS: [(&str, &str); 4] = [
    ("hand_right", "hand_r"),
    ("hand_left", "hand_l"),
    ("head", "head"),
    ("chest", "chest"),
];

/// Where a body is in a frame, for the effects that it carries.
#[derive(Debug, Clone)]
pub struct Carrier {
    /// The feet, and where the body faces.
    pub feet: Point,
    /// The points of [`BODY_POINTS`] that this body has, and its blade.
    pub parts: Vec<(&'static str, Point)>,
}

impl Carrier {
    /// `body`: where the model is drawn. `joint`: where a joint of this name
    /// is in the model. `blade`: base and tip of a drawn weapon in the world.
    pub fn of(
        (feet, yaw): (Vec3, f32),
        body: Mat4,
        joint: impl Fn(&str) -> Option<Mat4>,
        blade: Option<(Vec3, Vec3)>,
    ) -> Self {
        let mut parts = Vec::new();
        for (point, name) in BODY_POINTS {
            if let Some(joint) = joint(name) {
                let (_, turn, place) = (body * joint).to_scale_rotation_translation();
                parts.push((point, Point::new(place, turn)));
            }
        }
        if let Some((base, tip)) = blade {
            let (base, tip) = blade_points(base, tip);
            parts.extend([(BLADE_BASE, base), (BLADE_TIP, tip)]);
        }
        Self {
            feet: Point::new(feet, Quat::from_rotation_y(yaw)),
            parts,
        }
    }
}

/// Where the blade of every weapon leaves the guard, in metres along its +Y
/// from the middle of the grip, which is the origin of the model. The grip
/// ends at 0.075 and the guards at 0.10; the first row of each blade is at
/// 0.11 (`tools/blender/humanoids/weapons.py`, `tools/assetgen/src/weapons.rs`).
const BLADE_BEGINS: f32 = 0.11;
/// What is this close below the highest point of a weapon is its tip.
const TIP: f32 = 0.012;

/// The two ends of a blade in the weapon's own space, which is that of the
/// joint that holds it: the blade points along +Y.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Blade {
    pub base: Vec3,
    pub tip: Vec3,
}

impl Blade {
    /// From the model of a weapon. The base is on the axis of the grip, where
    /// every blade begins, straight or curved; the tip is the middle of the
    /// highest points, wherever a curved blade has taken it.
    pub fn of(weapon: &MeshData) -> Option<Self> {
        let (_, high) = weapon.bounds()?;
        let points = weapon.vertices.iter().map(|v| Vec3::from(v.position));
        let top = points.filter(|p| p.y > high.y - TIP);
        let (low, most) = top.fold((Vec3::INFINITY, Vec3::NEG_INFINITY), |(low, most), p| {
            (low.min(p), most.max(p))
        });
        let tip = (low + most) * 0.5;
        (tip.is_finite() && tip.y > BLADE_BEGINS * 2.0).then_some(Self {
            base: Vec3::Y * BLADE_BEGINS,
            tip,
        })
    }

    /// Base and tip in the world. `weapon`: where the weapon is drawn, which is
    /// the body's place times the joint of its hand.
    pub fn ends(&self, weapon: Mat4) -> (Vec3, Vec3) {
        (
            weapon.transform_point3(self.base),
            weapon.transform_point3(self.tip),
        )
    }
}

/// What happens to the trail of one blade in a frame.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Trail {
    /// A blow has begun: a new trail, also in the middle of the one before.
    Begin,
    /// The blade has moved.
    Follow,
    /// The blow is over, or the blade is gone: the trail runs out.
    End,
    Nothing,
}

impl Trail {
    /// `armed`: a weapon is drawn in the hand. `struck`: a blow began in this
    /// frame. `swinging`: the body plays its blow. `trailing`: a trail of it
    /// is there.
    pub fn next(armed: bool, struck: bool, swinging: bool, trailing: bool) -> Self {
        match (armed && swinging, struck, trailing) {
            (true, true, _) => Self::Begin,
            (true, false, true) => Self::Follow,
            (false, _, true) => Self::End,
            _ => Self::Nothing,
        }
    }
}

/// One swing as the body sees it in a frame.
#[derive(Debug, Clone, Copy)]
pub struct Swing {
    /// A blow began in this frame.
    pub struck: bool,
    /// The blow is being played.
    pub swinging: bool,
    /// Base and tip of the blade in the world, if a weapon is drawn.
    pub blade: Option<(Vec3, Vec3)>,
    /// The feet of whoever swings, and where they face.
    pub feet: Vec3,
    pub yaw: f32,
}

/// Shared by all maps.
pub struct Vfx {
    library: Library,
    player: Player,
    /// The trail of each blade that swings, and whether its body was drawn in
    /// this frame.
    trails: HashMap<EntityId, (EffectId, bool)>,
    /// The effects that a body carries, and whether it was drawn in this frame.
    carried: HashMap<EffectId, (EntityId, bool)>,
    /// What was wrong with the files when that was last said.
    reported: Vec<String>,
    /// The sounds of the last frame; see [`Self::heard`].
    heard: Vec<EffectSound>,
    _files: Reader,
}

impl Vfx {
    /// Reads `vfx` in the folder of the assets. Never fails: what is wrong is
    /// logged, and those effects do not play.
    pub fn load(ctx: &Context, files: Reader) -> Self {
        // The library reads its folder by itself, and again when a file changes.
        let mut library = Library::open(files.path("vfx"));
        library.load_pictures(ctx);
        let mut vfx = Self {
            library,
            player: Player::new(),
            trails: HashMap::new(),
            carried: HashMap::new(),
            reported: Vec::new(),
            heard: Vec::new(),
            _files: files,
        };
        vfx.report();
        vfx
    }

    /// The single messages are logged by the library when it reads a file; this
    /// says once per change how things stand.
    fn report(&mut self) {
        let errors = self.library.errors();
        if errors == self.reported {
            return;
        }
        let folder = self.library.folder().display();
        if errors.is_empty() {
            tracing::info!("effects in {folder}: all files are sound again");
        } else {
            let all = errors.join("\n  ");
            tracing::error!(
                "effects in {folder}: {} problems; what is wrong does not play, or plays as it was before\n  {all}",
                errors.len()
            );
        }
        self.reported = errors;
    }

    /// The effect that somebody calls `NAME` or `NAME:VARIANT`. Err says what there is.
    pub fn find(&self, name: &str) -> Result<EffectRef, String> {
        self.library.find(name)
    }

    /// Starts an effect at `now`, the clock of [`update`](Self::update).
    pub fn play(
        &mut self,
        what: EffectRef,
        points: Points,
        now: f64,
    ) -> Result<EffectId, PlayError> {
        self.player.play(&self.library, what, points, now)
    }

    /// Starts an effect that a body carries: its origin stays at the feet of
    /// `who` and faces as the body does, and those of its points that are
    /// named in [`BODY_POINTS`], or are the ends of the blade, follow hands,
    /// head, chest and weapon. `points`: the others, such as `target`. One
    /// that loops goes out when the body is no longer drawn.
    pub fn play_on(
        &mut self,
        what: EffectRef,
        who: EntityId,
        points: Points,
        now: f64,
    ) -> Result<EffectId, PlayError> {
        let effect = self.player.play(&self.library, what, points, now)?;
        self.carried.insert(effect, (who, true));
        Ok(effect)
    }

    /// Whether this body carries an effect: only then is [`carry`](Self::carry)
    /// worth the asking.
    pub fn carries(&self, who: EntityId) -> bool {
        self.carried.values().any(|(carrier, _)| *carrier == who)
    }

    /// Call for a body that [`carries`](Self::carries) something in every
    /// frame in which it is drawn, before [`update`](Self::update).
    pub fn carry(&mut self, who: EntityId, body: &Carrier) {
        let mine = self.carried.iter_mut();
        for (effect, (_, seen)) in mine.filter(|(_, (carrier, _))| *carrier == who) {
            *seen = true;
            self.player.set_point(*effect, "origin", body.feet);
            for (name, point) in &body.parts {
                self.player.set_point(*effect, name, *point);
            }
        }
    }

    /// Everything goes out softly.
    pub fn stop_all(&mut self) {
        self.player.stop_all();
        self.carried.clear();
        self.trails.clear();
    }

    /// Everything is gone at once: the world is left.
    pub fn cut_all(&mut self) {
        self.player.cut_all();
        self.carried.clear();
        self.trails.clear();
    }

    /// Call for every body with a hand in every frame in which it is drawn,
    /// before [`update`](Self::update).
    pub fn swing(&mut self, id: EntityId, swing: Swing, now: f64) {
        let trailing = self.trails.get_mut(&id).map(|(effect, seen)| {
            *seen = true;
            *effect
        });
        let next = Trail::next(
            swing.blade.is_some(),
            swing.struck,
            swing.swinging,
            trailing.is_some(),
        );
        let origin = Point::new(swing.feet, Quat::from_rotation_y(swing.yaw));
        match (next, swing.blade, trailing) {
            (Trail::Begin, Some((base, tip)), _) => {
                if let Some(old) = trailing {
                    self.player.stop(old);
                }
                self.trails.remove(&id);
                let blade = blade_points(base, tip);
                let points = Points::new(origin)
                    .with(BLADE_BASE, blade.0)
                    .with(BLADE_TIP, blade.1);
                // Without the file there is no trail; the library has said so.
                if let Ok(effect) = self.player.play(&self.library, SWORD_TRAIL, points, now) {
                    self.trails.insert(id, (effect, true));
                }
            }
            (Trail::Follow, Some((base, tip)), Some(effect)) => {
                let blade = blade_points(base, tip);
                self.player.set_point(effect, "origin", origin);
                self.player.set_point(effect, BLADE_BASE, blade.0);
                self.player.set_point(effect, BLADE_TIP, blade.1);
            }
            (Trail::End, _, Some(effect)) => {
                self.player.stop(effect);
                self.trails.remove(&id);
            }
            _ => {}
        }
    }

    /// The frame of a screen without a world: nothing plays there, but the
    /// particles of its backdrop need their clock.
    pub fn outside_the_world(&mut self, ctx: &mut Context, now: f64) {
        self.cut_all();
        let camera = ctx.camera().position;
        self.update(ctx, now, camera, true);
    }

    /// Call once in every frame, also when nothing plays, after everything
    /// that moves points. `now` is the engine's clock, on which all particles
    /// run. `particles`: the option of the scene; without it effects keep their
    /// surfaces, trails, lights, shake, darkening and flash and begin no
    /// particles.
    pub fn update(&mut self, ctx: &mut Context, now: f64, camera: Vec3, particles: bool) -> Shake {
        if self.library.refresh() {
            self.library.load_pictures(ctx);
            self.report();
        }
        // Whoever was not drawn has gone out of view or out of the world.
        let player = &mut self.player;
        self.trails.retain(|_, (effect, seen)| {
            if !*seen {
                player.stop(*effect);
            }
            std::mem::take(seen)
        });
        // A body that went out of view takes along what goes on without an
        // end; what plays once plays to its end where the body last was.
        let library = &self.library;
        self.carried.retain(|effect, (_, seen)| {
            let playing = player.playing().find(|(id, _)| id == effect);
            let Some((_, what)) = playing else {
                return false;
            };
            let goes_on = library.get(what).is_some_and(|effect| effect.looping);
            if !*seen && goes_on {
                player.stop(*effect);
                return false;
            }
            *seen = false;
            true
        });
        self.heard.clear();
        let mut stage = Listening {
            stage: ctx,
            particles,
            heard: &mut self.heard,
        };
        player.update(&mut stage, &self.library, now, camera)
    }

    /// What the effects sounded like in the last [`update`](Self::update):
    /// sounds that began then, and those that go on.
    pub fn heard(&self) -> &[EffectSound] {
        &self.heard
    }
}

/// The blade as two points: Y along the blade, for layers that are placed at
/// one of them.
fn blade_points(base: Vec3, tip: Vec3) -> (Point, Point) {
    let along = (tip - base).normalize_or(Vec3::Y);
    let turn = Quat::from_rotation_arc(Vec3::Y, along);
    (Point::new(base, turn), Point::new(tip, turn))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_blade_is_found_in_every_weapon() {
        let assets = crate::game::testing::assets();
        // Length of the blade's chord and how far the tip is off the grip's axis.
        for (model, length, aside) in [
            ("sword", 0.78..0.90, 0.0..0.01),
            ("saber", 0.78..0.92, 0.10..0.22),
            ("fang_blade", 0.78..0.92, 0.0..0.22),
        ] {
            let path = assets.join(format!("models/{model}.glb"));
            let mesh = engine::load_gltf(path).unwrap();
            let blade = Blade::of(&mesh).unwrap();
            assert_eq!(blade.base, Vec3::Y * BLADE_BEGINS);
            let chord = blade.tip - blade.base;
            assert!(length.contains(&chord.length()), "{model}: {blade:?}");
            assert!(blade.tip.x.abs() < 0.005, "{model}: flat sides face X");
            assert!(aside.contains(&blade.tip.z.abs()), "{model}: {blade:?}");
            // The base is inside the steel: the model has points around it.
            let around = mesh.vertices.iter().map(|v| Vec3::from(v.position));
            let near = around.filter(|p| (p.y - BLADE_BEGINS).abs() < 0.03);
            let (low, high) = near.fold((Vec3::INFINITY, Vec3::NEG_INFINITY), |(l, h), p| {
                (l.min(p), h.max(p))
            });
            assert!(low.z < 0.0 && high.z > 0.0, "{model}: {low} {high}");
        }
    }

    #[test]
    fn something_without_a_blade_has_none() {
        assert_eq!(Blade::of(&MeshData::default()), None);
        let flat = MeshData::ring(0.5, 1.0, 8);
        assert_eq!(Blade::of(&flat), None);
    }

    #[test]
    fn the_ends_follow_the_hand() {
        let blade = Blade {
            base: Vec3::Y * 0.11,
            tip: Vec3::new(0.0, 0.9, -0.1),
        };
        // A hand 1.2 m up, in front of a body that stands at (10, 2, -4) and
        // looks along +X; the blade points forwards out of the fist.
        let body = Mat4::from_translation(Vec3::new(10.0, 2.0, -4.0))
            * Mat4::from_rotation_y(std::f32::consts::FRAC_PI_2);
        let hand = Mat4::from_translation(Vec3::new(0.0, 1.2, 0.3))
            * Mat4::from_rotation_x(std::f32::consts::FRAC_PI_2);
        let (base, tip) = blade.ends(body * hand);
        // In the body: +Y of the hand is +Z, forwards; +Z of the hand is down.
        // In the world, forwards is +X.
        assert!(
            base.abs_diff_eq(Vec3::new(10.41, 3.2, -4.0), 1e-4),
            "{base}"
        );
        assert!(tip.abs_diff_eq(Vec3::new(11.2, 3.3, -4.0), 1e-4), "{tip}");
        // Twice as large a body, twice as long a blade.
        let large = body * Mat4::from_scale(Vec3::splat(2.0)) * hand;
        let (base, tip) = blade.ends(large);
        assert!((tip.distance(base) - 2.0 * blade.tip.distance(blade.base)).abs() < 1e-4);
    }

    #[test]
    fn a_trail_begins_with_the_blow_and_ends_with_it() {
        // armed, struck, swinging, trailing
        assert_eq!(Trail::next(true, true, true, false), Trail::Begin);
        assert_eq!(Trail::next(true, false, true, true), Trail::Follow);
        assert_eq!(Trail::next(true, false, false, true), Trail::End);
        assert_eq!(Trail::next(true, false, false, false), Trail::Nothing);
        // The next blow in the middle of this one.
        assert_eq!(Trail::next(true, true, true, true), Trail::Begin);
        // Fists and paws leave nothing.
        assert_eq!(Trail::next(false, true, true, false), Trail::Nothing);
        // The sword is taken off in the middle of the blow.
        assert_eq!(Trail::next(false, false, true, true), Trail::End);
        // One that is put on in the middle of a blow waits for the next.
        assert_eq!(Trail::next(true, false, true, false), Trail::Nothing);
        // Dying while striking is no blow.
        assert_eq!(Trail::next(true, true, false, true), Trail::End);
    }

    fn library() -> Library {
        let mut library = Library::empty();
        let text = r#"{"description": "a trail", "length": 0.5,
            "points": ["blade_base", "blade_tip"],
            "layers": [{"name": "trail", "kind": "ribbon", "from": "blade_base", "to": "blade_tip"}]}"#;
        let (effect, problems) = vfx::Effect::parse(text, None);
        let effect = effect.unwrap_or_else(|| panic!("{problems:?}"));
        library.insert(SWORD_TRAIL, "sword_trail", effect);
        library
    }

    fn swing(struck: bool, swinging: bool, armed: bool) -> Swing {
        Swing {
            struck,
            swinging,
            blade: armed.then_some((Vec3::Y, Vec3::Y * 2.0)),
            feet: Vec3::ZERO,
            yaw: 0.0,
        }
    }

    #[test]
    fn trails_are_played_and_stopped() {
        let mut vfx = Vfx {
            library: library(),
            player: Player::new(),
            trails: HashMap::new(),
            carried: HashMap::new(),
            reported: Vec::new(),
            heard: Vec::new(),
            _files: crate::game::testing::reader(),
        };
        let mut stage = vfx::Recording::default();
        let (me, other) = (EntityId(1), EntityId(2));
        let playing = |vfx: &Vfx| vfx.player.playing().count();
        let mut frame = |vfx: &mut Vfx, now: f64| {
            let trails = &mut vfx.trails;
            let player = &mut vfx.player;
            trails.retain(|_, (effect, seen)| {
                if !*seen {
                    player.stop(*effect);
                }
                std::mem::take(seen)
            });
            player.update(&mut stage, &vfx.library, now, Vec3::ZERO);
        };

        vfx.swing(me, swing(false, false, true), 1.0);
        vfx.swing(other, swing(true, true, false), 1.0);
        assert_eq!(playing(&vfx), 0, "no blow, and no blade");
        vfx.swing(me, swing(true, true, true), 1.0);
        frame(&mut vfx, 1.0);
        assert_eq!(playing(&vfx), 1);
        let first = vfx.trails[&me].0;
        vfx.swing(me, swing(false, true, true), 1.1);
        frame(&mut vfx, 1.1);
        assert_eq!(vfx.trails[&me].0, first, "the same blow, the same trail");
        // The next blow comes early: a new trail, the old one runs out.
        vfx.swing(me, swing(true, true, true), 1.2);
        assert_ne!(vfx.trails[&me].0, first);
        frame(&mut vfx, 1.2);
        // The blow is over.
        vfx.swing(me, swing(false, false, true), 1.4);
        assert!(vfx.trails.is_empty());
        frame(&mut vfx, 1.4);
        frame(&mut vfx, 3.0);
        assert_eq!(playing(&vfx), 0, "nothing is left hanging");

        // Whoever goes out of view in the middle of a blow takes the trail along.
        vfx.swing(other, swing(true, true, true), 4.0);
        frame(&mut vfx, 4.0);
        assert_eq!(vfx.trails.len(), 1);
        frame(&mut vfx, 4.1);
        assert!(vfx.trails.is_empty());
        frame(&mut vfx, 6.0);
        assert_eq!(playing(&vfx), 0);
    }

    /// The code names it by its id, so that has to stay the one of its file.
    #[test]
    fn the_trail_of_blades_is_there() {
        let folder = concat!(env!("CARGO_MANIFEST_DIR"), "/../assets/vfx");
        let library = Library::open(folder);
        assert_eq!(
            library.name(&SWORD_TRAIL.into()).as_deref(),
            Some("sword_trail")
        );
        assert!(library.get(&SWORD_TRAIL.into()).is_some());
    }
}
