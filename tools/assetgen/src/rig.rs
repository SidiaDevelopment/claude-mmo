//! Models with a skeleton: building the skinned mesh, posing it, and turning
//! motion written as code into animation clips.

use engine::{Mat4, MeshData, Quat, Vec3};

use crate::shape::{band, cap, Material, Plane, Section};

/// Keys per second in the written clips.
const KEY_RATE: f32 = 30.0;

pub struct Joint {
    pub name: String,
    pub parent: Option<usize>,
    /// Position in the bind pose, relative to the model.
    pub at: Vec3,
    /// Orientation in the bind pose. Only joints without children may have one.
    pub turned: Quat,
}

/// Up to four joints with their weights; unused ones have weight 0.
pub type Influence = [(usize, f32); 4];

/// What a ring of a limb moves with.
#[derive(Debug, Clone, Copy)]
pub enum Bind {
    One(usize),
    /// The share of the second joint, 0 to 1.
    Two(usize, usize, f32),
    /// Cloth around the legs: (body, joint on the +X side, joint on the -X
    /// side, share of the legs).
    Skirt(usize, usize, usize, f32),
}

impl Bind {
    fn influence(self, at: Vec3) -> Influence {
        let none = (0, 0.0);
        match self {
            Self::One(joint) => [(joint, 1.0), none, none, none],
            Self::Two(a, b, share) => [(a, 1.0 - share), (b, share), none, none],
            Self::Skirt(body, left, right, share) => {
                // Changes gradually from one leg to the other.
                let to_left = (at.x / 0.24 + 0.5).clamp(0.0, 1.0);
                [
                    (body, 1.0 - share),
                    (left, share * to_left),
                    (right, share * (1.0 - to_left)),
                    none,
                ]
            }
        }
    }
}

/// One ring of a limb; its material reaches up to the next ring.
pub struct Ring {
    pub section: Section,
    pub bind: Bind,
    pub material: Material,
}

pub fn ring(center: [f32; 3], half: (f32, f32), bind: Bind, material: impl Into<Material>) -> Ring {
    Ring {
        section: crate::shape::section(center, half),
        bind,
        material: material.into(),
    }
}

pub struct Part {
    pub material: Material,
    pub mesh: MeshData,
    /// One per vertex.
    pub influences: Vec<Influence>,
}

/// Rotations as differences from the bind pose, in the axes of the model as
/// far as the parents are not turned: x tilts forward, y turns to the left,
/// z leans to the right.
#[derive(Clone)]
pub struct Pose {
    pub turns: Vec<Quat>,
    /// Offset of the whole figure. Added after it was put on the ground.
    pub shift: Vec3,
}

impl Pose {
    pub fn turn(&mut self, joint: usize, x: f32, y: f32, z: f32) -> &mut Self {
        let [x, y, z] = [x, y, z].map(f32::to_radians);
        self.turns[joint] =
            Quat::from_rotation_y(y) * Quat::from_rotation_x(x) * Quat::from_rotation_z(z);
        self
    }

    fn mix(&self, other: &Self, amount: f32) -> Self {
        let turns = self.turns.iter().zip(&other.turns);
        Self {
            turns: turns.map(|(a, b)| a.slerp(*b, amount)).collect(),
            shift: self.shift.lerp(other.shift, amount),
        }
    }
}

pub struct Clip {
    pub name: &'static str,
    pub times: Vec<f32>,
    /// Per key: position of the first joint, and the rotation of every joint
    /// relative to its parent.
    pub keys: Vec<(Vec3, Vec<Quat>)>,
}

#[derive(Default)]
pub struct Figure {
    pub joints: Vec<Joint>,
    pub parts: Vec<Part>,
    pub clips: Vec<Clip>,
}

impl Figure {
    /// Parents first; the first joint is the root.
    pub fn joint(&mut self, name: impl Into<String>, parent: Option<usize>, at: [f32; 3]) -> usize {
        self.joints.push(Joint {
            name: name.into(),
            parent,
            at: at.into(),
            turned: Quat::IDENTITY,
        });
        self.joints.len() - 1
    }

    fn push(&mut self, material: Material, mesh: &MeshData, influences: Vec<Influence>) {
        match self.parts.iter_mut().find(|p| p.material == material) {
            Some(part) => {
                part.mesh.append(mesh);
                part.influences.extend(influences);
            }
            None => self.parts.push(Part {
                material,
                mesh: mesh.clone(),
                influences,
            }),
        }
    }

    /// A part that moves with one joint, placed in the bind pose.
    pub fn add(
        &mut self,
        joint: usize,
        material: impl Into<Material>,
        transform: Mat4,
        mesh: MeshData,
    ) {
        let mesh = mesh.transformed(transform);
        let influences = vec![Bind::One(joint).influence(Vec3::ZERO); mesh.vertices.len()];
        self.push(material.into(), &mesh, influences);
    }

    /// A part and its mirror image at the opposite x, both on one joint.
    pub fn add_pair(
        &mut self,
        joint: usize,
        material: impl Into<Material>,
        transform: Mat4,
        mesh: MeshData,
    ) {
        let material = material.into();
        let mirror = Mat4::from_scale(Vec3::new(-1.0, 1.0, 1.0));
        self.add(joint, material, transform, mesh.clone());
        self.add(joint, material, mirror * transform, mesh);
    }

    /// A closed limb that bends smoothly where its rings change joints.
    pub fn limb(&mut self, plane: Plane, rings: &[Ring]) {
        let influences = |mesh: &MeshData, bind: &dyn Fn(usize) -> Bind| -> Vec<Influence> {
            let vertices = mesh.vertices.iter().enumerate();
            vertices
                .map(|(i, v)| bind(i).influence(v.position.into()))
                .collect()
        };
        for pair in rings.windows(2) {
            let (mesh, second) = band(plane, &pair[0].section, &pair[1].section);
            let bound = influences(&mesh, &|i| pair[usize::from(second[i])].bind);
            self.push(pair[0].material, &mesh, bound);
        }
        if let [first, .., last] = rings {
            let along = last.section.center - first.section.center;
            let forward = match plane {
                Plane::Level => along.y >= 0.0,
                Plane::Upright => along.z >= 0.0,
            };
            for (ring, up) in [(first, !forward), (last, forward)] {
                let mesh = cap(plane, &ring.section, up);
                let bound = influences(&mesh, &|_| ring.bind);
                self.push(ring.material, &mesh, bound);
            }
        }
    }

    pub fn rest(&self) -> Pose {
        Pose {
            turns: vec![Quat::IDENTITY; self.joints.len()],
            shift: Vec3::ZERO,
        }
    }

    /// Position of a joint relative to its parent in the bind pose.
    pub fn offset(&self, joint: usize) -> Vec3 {
        let joint = &self.joints[joint];
        joint.at - joint.parent.map_or(Vec3::ZERO, |p| self.joints[p].at)
    }

    /// `turns` are relative to the parents, as in [`Clip::keys`].
    fn skinning(&self, turns: &[Quat], root: Vec3) -> Vec<Mat4> {
        let mut world: Vec<Mat4> = Vec::new();
        for (i, joint) in self.joints.iter().enumerate() {
            let at = if i == 0 { root } else { self.offset(i) };
            let local = Mat4::from_rotation_translation(turns[i], at);
            world.push(joint.parent.map_or(local, |p| world[p] * local));
        }
        let bound = self.joints.iter().zip(world);
        bound
            .map(|(joint, m)| m * self.inverse_bind(joint))
            .collect()
    }

    pub fn inverse_bind(&self, joint: &Joint) -> Mat4 {
        Mat4::from_rotation_translation(joint.turned, joint.at).inverse()
    }

    /// All vertices of the mesh in a pose.
    fn posed(&self, turns: &[Quat], root: Vec3) -> Vec<Vec3> {
        let skinning = self.skinning(turns, root);
        let vertices = self
            .parts
            .iter()
            .flat_map(|p| p.mesh.vertices.iter().zip(&p.influences));
        vertices
            .map(|(vertex, influence)| {
                let position = Vec3::from(vertex.position);
                influence
                    .iter()
                    .map(|(joint, weight)| skinning[*joint].transform_point3(position) * weight)
                    .sum()
            })
            .collect()
    }

    /// Metres per second at which the feet of a looping clip do not slide.
    pub fn ground_speed(&self, clip: &Clip) -> f32 {
        let mut speeds = Vec::new();
        for (i, times) in clip.times.windows(2).enumerate() {
            let [now, next] = [i, i + 1].map(|key| {
                let (root, turns) = &clip.keys[key];
                self.posed(turns, *root)
            });
            // Whatever touches the ground is pushed backwards.
            for (now, next) in now.iter().zip(&next) {
                if now.y < 0.01 && next.y < 0.02 && next.z < now.z {
                    speeds.push((now.z - next.z) / (times[1] - times[0]));
                }
            }
        }
        speeds.iter().sum::<f32>() / speeds.len().max(1) as f32
    }

    /// Height of the lowest point of the posed mesh.
    fn lowest(&self, turns: &[Quat]) -> f32 {
        let vertices = self.posed(turns, self.joints[0].at);
        vertices.iter().map(|v| v.y).fold(f32::INFINITY, f32::min)
    }

    /// Records a motion. `pose` gets the time as a share of the duration.
    /// Every key stands (or lies) exactly on the ground, whatever the limbs
    /// do, unless the pose shifts it. The mesh must be complete.
    pub fn clip(&mut self, name: &'static str, duration: f32, pose: impl Fn(&Self, f32) -> Pose) {
        let count = (duration * KEY_RATE).round().max(1.0) as usize;
        let mut clip = Clip {
            name,
            times: Vec::new(),
            keys: Vec::new(),
        };
        for key in 0..=count {
            let share = key as f32 / count as f32;
            let pose = pose(self, share);
            let mut root = self.joints[0].at + pose.shift;
            let turns = pose.turns.iter().zip(&self.joints);
            let turns: Vec<Quat> = turns.map(|(turn, joint)| *turn * joint.turned).collect();
            root.y -= self.lowest(&turns);
            clip.times.push(share * duration);
            clip.keys.push((root, turns));
        }
        self.clips.push(clip);
    }

    pub fn triangles(&self) -> usize {
        self.parts.iter().map(|p| p.mesh.indices.len() / 3).sum()
    }
}

/// Moves through poses at the given shares of a clip, slowing down at each.
pub fn between(share: f32, poses: &[(f32, Pose)]) -> Pose {
    let next = poses.partition_point(|(at, _)| *at <= share);
    if next == 0 {
        return poses[0].1.clone();
    }
    let Some((end, to)) = poses.get(next) else {
        return poses[poses.len() - 1].1.clone();
    };
    let (start, from) = &poses[next - 1];
    let t = (share - start) / (end - start);
    from.mix(to, t * t * (3.0 - 2.0 * t))
}

/// A wave that repeats with the clip: `turns` periods, starting at `phase`.
pub fn wave(share: f32, turns: f32, phase: f32) -> f32 {
    ((share * turns + phase) * std::f32::consts::TAU).sin()
}
