use std::collections::HashSet;
use std::sync::Arc;

use bytemuck::{Pod, Zeroable};
use glam::{Mat4, Quat, Vec3};

/// Fades that overlap (a third clip started before the second was fully
/// faded in) are kept up to this number.
const MAX_LAYERS: usize = 4;

/// Position, rotation and scale of a node relative to its parent.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Trs {
    pub translation: Vec3,
    pub rotation: Quat,
    pub scale: Vec3,
}

impl Trs {
    fn matrix(&self) -> Mat4 {
        Mat4::from_scale_rotation_translation(self.scale, self.rotation, self.translation)
    }

    fn blend(&self, other: &Self, amount: f32) -> Self {
        Self {
            translation: self.translation.lerp(other.translation, amount),
            rotation: self.rotation.slerp(other.rotation, amount),
            scale: self.scale.lerp(other.scale, amount),
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct RigNode {
    pub name: String,
    /// Always smaller than the node's own index.
    pub parent: Option<usize>,
    pub rest: Trs,
}

/// One matrix of the skinning palette.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct SkinJoint {
    pub node: usize,
    pub inverse_bind: Mat4,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum Interpolation {
    Step,
    Linear,
    /// Three values per key: in-tangent, value, out-tangent.
    Cubic,
}

/// Values over time for one property of one node.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Track<T> {
    /// Ascending, not empty.
    pub times: Vec<f32>,
    /// As many as `times`, or three times as many for `Cubic`.
    pub values: Vec<T>,
    pub interpolation: Interpolation,
}

/// What tracks can interpolate.
pub(crate) trait Animated: Copy {
    fn mix(a: Self, b: Self, amount: f32) -> Self;
    /// `a * wa + ta * wta + b * wb + tb * wtb`
    fn hermite(terms: [(Self, f32); 4]) -> Self;
}

impl Animated for Vec3 {
    fn mix(a: Self, b: Self, amount: f32) -> Self {
        a.lerp(b, amount)
    }

    fn hermite(terms: [(Self, f32); 4]) -> Self {
        terms.iter().map(|(v, w)| *v * *w).sum()
    }
}

impl Animated for Quat {
    fn mix(a: Self, b: Self, amount: f32) -> Self {
        a.slerp(b, amount)
    }

    fn hermite(terms: [(Self, f32); 4]) -> Self {
        let sum = terms.iter().fold(glam::Vec4::ZERO, |sum, (q, w)| {
            sum + glam::Vec4::from(*q) * *w
        });
        Quat::from_vec4(sum.normalize_or(glam::Vec4::W))
    }
}

impl<T: Animated> Track<T> {
    /// Before the first key and after the last one the value stays constant.
    pub fn sample(&self, time: f32) -> T {
        let cubic = self.interpolation == Interpolation::Cubic;
        let value = |key: usize| self.values[if cubic { key * 3 + 1 } else { key }];
        let next = self.times.partition_point(|t| *t <= time);
        if next == 0 {
            return value(0);
        }
        let last = next - 1;
        if next == self.times.len() || self.interpolation == Interpolation::Step {
            return value(last);
        }
        let span = self.times[next] - self.times[last];
        let s = (time - self.times[last]) / span;
        if !cubic {
            return T::mix(value(last), value(next), s);
        }
        let (s2, s3) = (s * s, s * s * s);
        T::hermite([
            (value(last), 2.0 * s3 - 3.0 * s2 + 1.0),
            (self.values[last * 3 + 2], (s3 - 2.0 * s2 + s) * span),
            (value(next), -2.0 * s3 + 3.0 * s2),
            (self.values[next * 3], (s3 - s2) * span),
        ])
    }
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Channel {
    Translation(Track<Vec3>),
    Rotation(Track<Quat>),
    Scale(Track<Vec3>),
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Clip {
    pub name: String,
    /// Seconds.
    pub duration: f32,
    /// (node, values)
    pub channels: Vec<(usize, Channel)>,
}

/// The joints and animation clips of a model, without its mesh. Shared by all
/// instances; get one from [`AnimatedModel::rig`](crate::AnimatedModel::rig)
/// or [`load_animated_gltf`](crate::load_animated_gltf).
#[derive(Debug, PartialEq)]
pub struct Rig {
    pub(crate) nodes: Vec<RigNode>,
    pub(crate) skin: Vec<SkinJoint>,
    pub(crate) clips: Vec<Clip>,
}

impl Rig {
    pub fn clip_names(&self) -> impl Iterator<Item = &str> {
        self.clips.iter().map(|c| c.name.as_str())
    }

    /// Length of a clip in seconds.
    pub fn clip_duration(&self, clip: &str) -> Option<f32> {
        self.clip(clip).map(|i| self.clips[i].duration)
    }

    /// Every named node of the file, not only those that deform the mesh.
    pub fn joint_names(&self) -> impl Iterator<Item = &str> {
        self.nodes.iter().map(|n| n.name.as_str())
    }

    fn clip(&self, name: &str) -> Option<usize> {
        self.clips.iter().position(|c| c.name == name)
    }

    fn sample(&self, clip: usize, time: f32, pose: &mut Vec<Trs>) {
        pose.clear();
        pose.extend(self.nodes.iter().map(|n| n.rest));
        for (node, channel) in &self.clips[clip].channels {
            let node = &mut pose[*node];
            match channel {
                Channel::Translation(track) => node.translation = track.sample(time),
                Channel::Rotation(track) => node.rotation = track.sample(time),
                Channel::Scale(track) => node.scale = track.sample(time),
            }
        }
    }
}

/// How a clip ends.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PlayMode {
    /// Starts over (idle, walk).
    Loop,
    /// Stops at the last frame and stays there (attack, death).
    Once,
}

#[derive(Debug, Clone)]
struct Layer {
    clip: usize,
    mode: PlayMode,
    time: f32,
    speed: f32,
    /// Seconds since the layer was started, and until it is fully visible.
    age: f32,
    fade: f32,
}

impl Layer {
    fn weight(&self) -> f32 {
        if self.age >= self.fade {
            1.0
        } else {
            self.age / self.fade
        }
    }
}

/// The animation state of **one** character: which clip plays, how far it is,
/// and the resulting pose. Keep one per instance next to its position.
///
/// Per frame: call [`play`](Self::play) with the clip that fits the
/// character's state, then [`update`](Self::update), then
/// [`Context::draw_animated`](crate::Context::draw_animated).
#[derive(Debug, Clone)]
pub struct Animator {
    rig: Arc<Rig>,
    /// Bottom to top; each one covers those below by its weight.
    layers: Vec<Layer>,
    /// Model-space transform of every node.
    joints: Vec<Mat4>,
    pose: Vec<Trs>,
    scratch: Vec<Trs>,
}

impl Animator {
    /// Starts in the model's rest pose.
    pub fn new(rig: &Arc<Rig>) -> Self {
        let mut animator = Self {
            rig: rig.clone(),
            layers: Vec::new(),
            joints: Vec::new(),
            pose: Vec::new(),
            scratch: Vec::new(),
        };
        animator.evaluate();
        animator
    }

    pub fn rig(&self) -> &Arc<Rig> {
        &self.rig
    }

    /// Switches to a clip, fading over from the current pose in `fade`
    /// seconds (0.15 to 0.25 looks natural; 0 switches at once).
    ///
    /// Asking for the looping clip that already plays does nothing, so this
    /// can be called every frame. A [`PlayMode::Once`] clip starts again with
    /// every call: call it once per attack.
    ///
    /// Returns `false` and changes nothing if the model has no such clip.
    pub fn play(&mut self, clip: &str, mode: PlayMode, fade: f32) -> bool {
        let Some(clip) = self.rig.clip(clip) else {
            return false;
        };
        if let Some(top) = self.layers.last() {
            if mode == PlayMode::Loop && top.mode == mode && top.clip == clip {
                return true;
            }
        }
        // There is nothing to fade from before the first clip.
        let first = self.layers.is_empty();
        let fade = if first { 0.0 } else { fade.max(0.0) };
        self.layers.push(Layer {
            clip,
            mode,
            time: 0.0,
            speed: 1.0,
            age: 0.0,
            fade,
        });
        if self.layers.len() > MAX_LAYERS {
            self.layers.remove(0);
        }
        if first {
            // Right even if it is drawn before the first update.
            self.evaluate();
        }
        true
    }

    /// Playback speed of the current clip; 1 is as authored. Starting another
    /// clip resets it. For a walk cycle: actual speed / authored speed.
    pub fn set_speed(&mut self, speed: f32) {
        if let Some(top) = self.layers.last_mut() {
            top.speed = speed.max(0.0);
        }
    }

    /// Jumps to a time in the current clip, limited to its length, and ends
    /// any fade. `seek(f32::MAX)` after playing "death" shows a body that has
    /// been lying there already.
    pub fn seek(&mut self, seconds: f32) {
        if let Some(mut top) = self.layers.pop() {
            top.time = seconds.clamp(0.0, self.rig.clips[top.clip].duration);
            top.fade = 0.0;
            self.layers.clear();
            self.layers.push(top);
            self.evaluate();
        }
    }

    /// Advances time by `dt` seconds and computes the pose.
    pub fn update(&mut self, dt: f32) {
        for layer in &mut self.layers {
            layer.age += dt;
            let duration = self.rig.clips[layer.clip].duration;
            let time = layer.time + dt * layer.speed;
            layer.time = match layer.mode {
                PlayMode::Once => time.min(duration),
                PlayMode::Loop if duration > 0.0 => time.rem_euclid(duration),
                PlayMode::Loop => 0.0,
            };
        }
        // Whatever lies below a fully visible layer is hidden for good.
        if let Some(visible) = self.layers.iter().rposition(|l| l.weight() >= 1.0) {
            self.layers.drain(..visible);
        }
        self.evaluate();
    }

    /// Name of the clip played last, also while it is still fading in.
    pub fn current(&self) -> Option<&str> {
        let top = self.layers.last()?;
        Some(&self.rig.clips[top.clip].name)
    }

    /// Seconds into the current clip.
    pub fn time(&self) -> f32 {
        self.layers.last().map_or(0.0, |l| l.time)
    }

    /// A [`PlayMode::Once`] clip has reached its end (and holds it).
    pub fn finished(&self) -> bool {
        self.layers.last().is_some_and(|top| {
            top.mode == PlayMode::Once && top.time >= self.rig.clips[top.clip].duration
        })
    }

    /// Transform of a joint relative to the model, as of the last
    /// [`update`](Self::update); `None` if there is no joint of that name. In
    /// the world it is at `transform * joint`, with the transform the model is
    /// drawn with. Draw a weapon with that matrix to put it into a hand.
    pub fn joint(&self, name: &str) -> Option<Mat4> {
        let node = self.rig.nodes.iter().position(|n| n.name == name)?;
        Some(self.joints[node])
    }

    fn evaluate(&mut self) {
        let Self {
            rig,
            layers,
            joints,
            pose,
            scratch,
        } = self;
        match layers.first() {
            Some(bottom) => rig.sample(bottom.clip, bottom.time, pose),
            None => {
                pose.clear();
                pose.extend(rig.nodes.iter().map(|n| n.rest));
            }
        }
        for layer in layers.iter().skip(1) {
            rig.sample(layer.clip, layer.time, scratch);
            let weight = layer.weight();
            for (below, above) in pose.iter_mut().zip(scratch.iter()) {
                *below = below.blend(above, weight);
            }
        }
        joints.clear();
        for (node, pose) in rig.nodes.iter().zip(pose.iter()) {
            let local = pose.matrix();
            joints.push(match node.parent {
                Some(parent) => joints[parent] * local,
                None => local,
            });
        }
    }

    /// The matrices that move bind-pose vertices to the current pose.
    pub(crate) fn skinning(&self) -> impl Iterator<Item = Mat4> + '_ {
        self.rig
            .skin
            .iter()
            .map(|j| self.joints[j.node] * j.inverse_bind)
    }
}

/// Which palette matrices move a vertex, and how much. Weights sum to 1.
#[derive(Debug, Clone, Copy, PartialEq, Pod, Zeroable)]
#[repr(C)]
pub(crate) struct SkinVertex {
    pub(crate) joints: [u16; 4],
    pub(crate) weights: [f32; 4],
}

impl SkinVertex {
    pub(crate) fn rigid(joint: u16) -> Self {
        Self {
            joints: [joint, 0, 0, 0],
            weights: [1.0, 0.0, 0.0, 0.0],
        }
    }
}

/// An animated model in main memory; see
/// [`load_animated_gltf`](crate::load_animated_gltf).
#[derive(Debug, Clone, PartialEq)]
pub struct AnimatedModelData {
    /// In the pose the skeleton was bound in.
    pub mesh: crate::MeshData,
    /// One per vertex of `mesh`.
    pub(crate) skin: Vec<SkinVertex>,
    pub rig: Arc<Rig>,
}

impl AnimatedModelData {
    /// The mesh as deformed by the animator's current pose. The graphics
    /// device does this when drawing; this version is for tools and tests.
    pub fn posed(&self, animator: &Animator) -> crate::MeshData {
        let palette: Vec<Mat4> = animator.skinning().collect();
        let mut mesh = self.mesh.clone();
        for (vertex, skin) in mesh.vertices.iter_mut().zip(&self.skin) {
            let matrix = skin
                .joints
                .iter()
                .zip(skin.weights)
                .fold(Mat4::ZERO, |sum, (j, w)| sum + palette[usize::from(*j)] * w);
            let position = matrix.transform_point3(vertex.position.into());
            let normal = matrix.transform_vector3(vertex.normal.into());
            vertex.position = position.to_array();
            vertex.normal = normal.normalize_or(Vec3::Y).to_array();
        }
        mesh
    }
}

/// Clip or joint names that occur twice cannot be told apart by the game.
pub(crate) fn duplicate_name<'a>(names: impl Iterator<Item = &'a str>) -> Option<&'a str> {
    let mut seen = HashSet::new();
    names.filter(|n| !n.is_empty()).find(|n| !seen.insert(*n))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::f32::consts::{FRAC_PI_2, PI};

    fn track<T>(times: &[f32], values: Vec<T>, interpolation: Interpolation) -> Track<T> {
        Track {
            times: times.to_vec(),
            values,
            interpolation,
        }
    }

    fn close(a: Vec3, b: Vec3) -> bool {
        (a - b).length() < 1e-4
    }

    fn x(v: f32) -> Vec3 {
        Vec3::X * v
    }

    #[test]
    fn linear_track_interpolates_and_holds_its_ends() {
        let t = track(
            &[1.0, 2.0, 4.0],
            vec![x(0.0), x(10.0), x(20.0)],
            Interpolation::Linear,
        );
        for (time, expected) in [
            (0.0, 0.0),
            (1.0, 0.0),
            (1.5, 5.0),
            (2.0, 10.0),
            (3.0, 15.0),
            (4.0, 20.0),
            (99.0, 20.0),
        ] {
            assert!(close(t.sample(time), x(expected)), "at {time}");
        }
    }

    #[test]
    fn step_track_jumps_at_the_key() {
        let t = track(&[0.0, 1.0], vec![x(1.0), x(2.0)], Interpolation::Step);
        assert_eq!(t.sample(0.999), x(1.0));
        assert_eq!(t.sample(1.0), x(2.0));
    }

    #[test]
    fn rotations_take_the_short_way() {
        // The same rotation as a quarter turn, with all signs flipped.
        let flipped = -Quat::from_rotation_y(FRAC_PI_2);
        let t = track(
            &[0.0, 1.0],
            vec![Quat::IDENTITY, flipped],
            Interpolation::Linear,
        );
        let half = t.sample(0.5) * Vec3::Z;
        assert!(close(
            half,
            Quat::from_rotation_y(FRAC_PI_2 / 2.0) * Vec3::Z
        ));
    }

    #[test]
    fn cubic_track_matches_hermite_by_hand() {
        // Tangents scaled by the 2 s span: p(0.5) = 0.5*0 + 0.125*2*3 + 0.5*8 - 0.125*2*1
        let t = track(
            &[0.0, 2.0],
            vec![x(9.0), x(0.0), x(3.0), x(1.0), x(8.0), x(9.0)],
            Interpolation::Cubic,
        );
        assert_eq!(t.sample(0.0), x(0.0));
        assert!(close(t.sample(1.0), x(4.5)), "{}", t.sample(1.0));
        assert_eq!(t.sample(2.0), x(8.0));
    }

    /// Upper arm of length 2 at x = 1, forearm of length 1 with a tip.
    /// "bend" turns the elbow from 0 to 90 degrees about Z within one second;
    /// "lift" moves the root from y = 0 to y = 4 within two seconds.
    fn arm() -> Arc<Rig> {
        let node = |name: &str, parent, at: Vec3| RigNode {
            name: name.into(),
            parent,
            rest: Trs {
                translation: at,
                rotation: Quat::IDENTITY,
                scale: Vec3::ONE,
            },
        };
        let bend = track(
            &[0.0, 1.0],
            vec![Quat::IDENTITY, Quat::from_rotation_z(FRAC_PI_2)],
            Interpolation::Linear,
        );
        let lift = track(
            &[0.0, 2.0],
            vec![x(1.0), Vec3::new(1.0, 4.0, 0.0)],
            Interpolation::Linear,
        );
        Arc::new(Rig {
            nodes: vec![
                node("shoulder", None, x(1.0)),
                node("elbow", Some(0), x(2.0)),
                node("tip", Some(1), x(1.0)),
            ],
            skin: vec![
                SkinJoint {
                    node: 0,
                    inverse_bind: Mat4::from_translation(x(-1.0)),
                },
                SkinJoint {
                    node: 1,
                    inverse_bind: Mat4::from_translation(x(-3.0)),
                },
            ],
            clips: vec![
                Clip {
                    name: "bend".into(),
                    duration: 1.0,
                    channels: vec![(1, Channel::Rotation(bend))],
                },
                Clip {
                    name: "lift".into(),
                    duration: 2.0,
                    channels: vec![(0, Channel::Translation(lift))],
                },
            ],
        })
    }

    fn at(animator: &Animator, joint: &str) -> Vec3 {
        animator.joint(joint).unwrap().w_axis.truncate()
    }

    #[test]
    fn joints_follow_their_parents() {
        let mut a = Animator::new(&arm());
        assert!(close(at(&a, "tip"), x(4.0)), "rest pose");
        assert!(a.play("bend", PlayMode::Once, 0.0));
        a.update(1.0);
        assert!(close(at(&a, "elbow"), x(3.0)));
        assert!(close(at(&a, "tip"), Vec3::new(3.0, 1.0, 0.0)));
        assert!(a.joint("nose").is_none());
    }

    #[test]
    fn skinning_matrices_match_hand_computed_values() {
        let mut a = Animator::new(&arm());
        for m in a.skinning() {
            assert!(
                m.abs_diff_eq(Mat4::IDENTITY, 1e-5),
                "rest pose moves nothing"
            );
        }
        a.play("bend", PlayMode::Once, 0.0);
        a.update(1.0);
        let palette: Vec<_> = a.skinning().collect();
        // The bind-pose point (4, 0, 0) is the tip; (3, 1, 0) lies above the elbow.
        assert!(close(
            palette[1].transform_point3(x(4.0)),
            Vec3::new(3.0, 1.0, 0.0)
        ));
        assert!(close(
            palette[1].transform_point3(Vec3::new(3.0, 1.0, 0.0)),
            x(2.0)
        ));
        assert!(close(palette[0].transform_point3(x(2.0)), x(2.0)));
    }

    #[test]
    fn looping_wraps_and_once_stops() {
        let mut a = Animator::new(&arm());
        a.play("lift", PlayMode::Loop, 0.0);
        a.update(4.5);
        assert!((a.time() - 0.5).abs() < 1e-5);
        assert!(!a.finished());
        assert!(close(at(&a, "shoulder"), Vec3::new(1.0, 1.0, 0.0)));

        a.play("lift", PlayMode::Once, 0.0);
        a.update(1.9);
        assert!(!a.finished());
        a.update(100.0);
        assert!(a.finished());
        assert!(close(at(&a, "shoulder"), Vec3::new(1.0, 4.0, 0.0)));
    }

    #[test]
    fn speed_applies_to_the_current_clip_only() {
        let mut a = Animator::new(&arm());
        a.play("lift", PlayMode::Loop, 0.0);
        a.set_speed(2.0);
        a.update(0.5);
        assert!((a.time() - 1.0).abs() < 1e-5);
        a.play("bend", PlayMode::Loop, 0.0);
        a.update(0.5);
        assert!((a.time() - 0.5).abs() < 1e-5);
    }

    #[test]
    fn cross_fade_moves_from_one_clip_to_the_other() {
        let mut a = Animator::new(&arm());
        a.play("lift", PlayMode::Once, 0.0);
        a.update(2.0); // shoulder at y = 4
        a.play("bend", PlayMode::Loop, 0.4); // shoulder at y = 0
        a.update(0.1);
        assert!((at(&a, "shoulder").y - 3.0).abs() < 1e-4, "weight 0.25");
        a.update(0.1);
        assert!((at(&a, "shoulder").y - 2.0).abs() < 1e-4, "weight 0.5");
        a.update(0.2);
        assert!(at(&a, "shoulder").y.abs() < 1e-4, "weight 1");
        assert_eq!(a.layers.len(), 1, "the hidden clip is dropped");
    }

    #[test]
    fn an_interrupted_fade_continues_from_the_visible_pose() {
        let mut a = Animator::new(&arm());
        a.play("lift", PlayMode::Once, 0.0);
        a.update(2.0);
        a.play("bend", PlayMode::Loop, 0.4);
        a.update(0.2);
        let before = at(&a, "shoulder");
        a.play("lift", PlayMode::Once, 0.4);
        a.update(0.0);
        assert!(close(at(&a, "shoulder"), before));
        for _ in 0..50 {
            a.play("bend", PlayMode::Once, 10.0);
        }
        assert!(a.layers.len() <= MAX_LAYERS);
    }

    #[test]
    fn repeated_play_calls() {
        let mut a = Animator::new(&arm());
        a.play("lift", PlayMode::Loop, 0.2);
        a.update(0.7);
        a.play("lift", PlayMode::Loop, 0.2);
        assert!((a.time() - 0.7).abs() < 1e-5, "loop keeps running");
        a.play("bend", PlayMode::Once, 0.0);
        a.update(0.7);
        a.play("bend", PlayMode::Once, 0.0);
        assert_eq!(a.time(), 0.0, "a new attack starts over");
        assert!(!a.play("fly", PlayMode::Loop, 0.2));
        assert_eq!(a.current(), Some("bend"));
    }

    #[test]
    fn seek_shows_the_end_at_once() {
        let mut a = Animator::new(&arm());
        a.play("lift", PlayMode::Loop, 0.0);
        a.update(0.1);
        a.play("bend", PlayMode::Once, 5.0);
        a.seek(f32::MAX);
        assert!(a.finished());
        assert!(close(at(&a, "tip"), Vec3::new(3.0, 1.0, 0.0)));
    }

    #[test]
    fn instances_are_independent() {
        let rig = arm();
        let (mut a, mut b) = (Animator::new(&rig), Animator::new(&rig));
        a.play("bend", PlayMode::Loop, 0.0);
        b.play("lift", PlayMode::Loop, 0.0);
        a.update(0.5);
        b.update(1.0);
        assert!((at(&a, "tip") - at(&a, "elbow")).angle_between(Vec3::X) - PI / 4.0 < 1e-3);
        assert!(close(at(&b, "tip"), Vec3::new(4.0, 2.0, 0.0)));
    }
}
