//! Shadows of local lights: six maps around each of a few lights, or one for a
//! narrow cone. A map is only drawn again when something in it has changed.
//!
//! The game says each frame what it draws, not what has moved. So each map
//! remembers a number that follows from everything in it; as long as that is the
//! same, the map is still right. A lantern in an empty street is drawn once.

use std::collections::HashSet;
use std::f32::consts::FRAC_PI_4;

use glam::camera::rh;
use glam::{Mat4, Vec3};

use super::batch::{Call, Caster, DrawList, Frustum, Instance};
use super::lights::{GpuShadow, SeenLight};
use super::shadow::ShadowMap;
use crate::lights::{ShiningLight, MOST_LIGHT_SHADOWS};
use crate::{LocalLighting, PointLight, ShadowQuality};

/// Texels around the 90 degrees of each map, for the filter.
const BORDER: f32 = 3.0;
/// Up to this angle a cone has one map.
const NARROW: f32 = 65.0;
/// How far a light may move before its maps count as wrong, in metres.
const MOVED: f32 = 0.004;
/// Seconds in which a shadow appears and disappears.
const FADE: f64 = 0.6;
/// A light that has shadows keeps them unless another is closer by this factor:
/// otherwise two could take turns.
const KEEP: f32 = 0.85;

/// Directions of the maps and what is up in them; the shader has the same order.
const SIDES: [(Vec3, Vec3); 6] = [
    (Vec3::X, Vec3::Y),
    (Vec3::NEG_X, Vec3::Y),
    (Vec3::Y, Vec3::Z),
    (Vec3::NEG_Y, Vec3::Z),
    (Vec3::Z, Vec3::Y),
    (Vec3::NEG_Z, Vec3::Y),
];

#[derive(Debug, Clone, Copy, Default)]
struct Side {
    view: Mat4,
    /// What was in it; `None` before it was drawn.
    contents: Option<u64>,
    /// Frames since it became wrong.
    late: u32,
}

/// The maps of one light.
#[derive(Debug, Clone)]
struct Slot {
    id: u64,
    /// As it was when the maps were drawn.
    light: PointLight,
    sides: Vec<Side>,
    strength: f32,
    /// Whether its light is in view. If not, nobody sees its shadow come and go.
    seen: bool,
    /// Its shadow is there as soon as the maps are, because its light has only just
    /// come into view.
    at_once: bool,
    /// Where the light is now, if that is somewhere else, and for how many
    /// frames.
    moved: Option<(PointLight, u32)>,
    /// Whether its light is among the chosen. If not, the maps are left as they are.
    active: bool,
}

/// A light that would have shadows.
#[derive(Debug, Clone, Copy)]
struct Wanted {
    id: u64,
    light: PointLight,
    seen: bool,
    /// From the middle of the picture.
    distance: f32,
}

impl Slot {
    fn new(id: u64, light: PointLight, resolution: u32) -> Self {
        let mut slot = Self {
            id,
            light,
            sides: Vec::new(),
            strength: 0.0,
            seen: true,
            at_once: false,
            moved: None,
            active: true,
        };
        slot.place(light, resolution);
        slot
    }

    fn narrow(light: &PointLight) -> Option<(Vec3, f32)> {
        let cone = light.cone.filter(|cone| cone.outer <= NARROW)?;
        Some((cone.direction, cone.outer.to_radians()))
    }

    /// Half the width of a map at a distance of one metre.
    fn half(light: &PointLight, resolution: u32) -> f32 {
        let resolution = resolution as f32;
        let tan = Self::narrow(light).map_or(FRAC_PI_4, |n| n.1).tan();
        tan * resolution / (resolution - 2.0 * BORDER)
    }

    /// Puts the maps around the light. What is in them is wrong then.
    fn place(&mut self, light: PointLight, resolution: u32) {
        self.light = light;
        self.moved = None;
        let angle = 2.0 * Self::half(&light, resolution).atan();
        let far = light.radius.max(light.shadow_start * 1.01);
        let projection = rh::proj::directx::perspective(angle, 1.0, light.shadow_start, far);
        let side = |(direction, up): (Vec3, Vec3)| Side {
            view: projection * rh::view::look_to_mat4(light.position, direction, up),
            ..Side::default()
        };
        self.sides = match Self::narrow(&light) {
            Some((direction, _)) => {
                let up = if direction.y.abs() > 0.9 {
                    Vec3::Z
                } else {
                    Vec3::Y
                };
                vec![side((direction, up))]
            }
            None => SIDES.map(side).to_vec(),
        };
    }

    fn fits(&self, light: &PointLight) -> bool {
        let old = &self.light;
        old.position.distance(light.position) < MOVED
            && (old.radius, old.shadow_start) == (light.radius, light.shadow_start)
            && Self::narrow(old) == Self::narrow(light)
    }

    fn complete(&self) -> bool {
        self.sides.iter().all(|side| side.contents.is_some())
    }
}

/// A map to be drawn in this frame.
pub(super) struct SideDraw<'a> {
    /// Its number in [`LocalShadows::map`].
    pub layer: usize,
    pub view: Mat4,
    pub calls: Vec<Call<'a>>,
}

pub(super) struct LocalShadows {
    pub map: ShadowMap,
    slots: Vec<Option<Slot>>,
    resolution: u32,
    clock: f64,
    /// The lights that were in view in the last frame.
    seen: HashSet<u64>,
    /// Whether there are more maps than the one that is always bound.
    pub used: bool,
}

fn maps(device: &wgpu::Device, count: u32, resolution: u32) -> ShadowMap {
    ShadowMap::new(
        device,
        &ShadowQuality {
            cascades: count,
            resolution,
            ..ShadowQuality::SINGLE
        },
    )
}

impl LocalShadows {
    pub fn new(device: &wgpu::Device) -> Self {
        Self {
            map: maps(device, 1, 1),
            slots: Vec::new(),
            resolution: 1,
            clock: 0.0,
            seen: HashSet::new(),
            used: false,
        }
    }

    /// Chooses the lights that get shadows and what has to be drawn for them,
    /// whose instances are added to `out`. Also returns whether there is a new
    /// texture. `all`: every light that shines, `in_view`: those of them that may
    /// reach something in the picture.
    #[allow(clippy::too_many_arguments)]
    pub fn prepare<'a>(
        &mut self,
        device: &wgpu::Device,
        settings: &LocalLighting,
        all: impl Iterator<Item = ShiningLight>,
        in_view: &[SeenLight],
        middle: Vec3,
        clock: f64,
        draws: &'a DrawList,
        out: &mut Vec<Instance>,
    ) -> (bool, Vec<SideDraw<'a>>) {
        let seen: HashSet<u64> = in_view.iter().filter_map(|l| l.shining.id).collect();
        let casts = |shining: ShiningLight| {
            let id = shining.id.filter(|_| shining.light.shadows)?;
            Some(Wanted {
                id,
                light: shining.light,
                seen: seen.contains(&id),
                distance: shining.light.position.distance(middle),
            })
        };
        let wanted: Vec<_> = all.filter_map(casts).collect();
        let count = settings.shadows as usize;
        // The maps are made when the first light needs them.
        let needed = count > 0 && (self.used || wanted.iter().any(|w| w.seen));
        let mut new = false;
        let resolution = settings.shadow_resolution;
        if needed != self.used
            || (needed && (self.slots.len(), self.resolution) != (count, resolution))
        {
            new = true;
            self.used = needed;
            self.resolution = resolution;
            self.slots = vec![None; if needed { count } else { 0 }];
            self.map = if needed {
                maps(device, count as u32 * 6, resolution)
            } else {
                maps(device, 1, 1)
            };
        }
        let passed = (clock - self.clock).clamp(0.0, 0.1);
        self.clock = clock;
        if needed {
            self.assign(wanted, &seen, (passed / FADE) as f32);
        }
        self.seen = seen;
        if !needed {
            return (new, Vec::new());
        }
        (new, self.outdated(settings.shadow_updates, draws, out))
    }

    /// Gives the maps to the closest lights in view. Those that are left over are made
    /// ready for the closest that are not, so that they have their shadows when the
    /// camera turns. What is `fade` further on is seen more, or less if it has to go.
    fn assign(&mut self, mut closest: Vec<Wanted>, seen: &HashSet<u64>, fade: f32) {
        for wanted in &mut closest {
            if self.slot(wanted.id).is_some() {
                wanted.distance *= KEEP;
            }
        }
        closest.sort_by(|a, b| {
            let by_distance = || a.distance.total_cmp(&b.distance);
            b.seen.cmp(&a.seen).then_with(by_distance)
        });
        closest.truncate(self.slots.len());
        let resolution = self.resolution;
        for slot in self.slots.iter_mut().flatten() {
            slot.active = false;
            slot.seen = seen.contains(&slot.id);
        }

        for Wanted { id, light, .. } in &closest {
            if let Some(slot) = self.slots.iter_mut().flatten().find(|s| s.id == *id) {
                slot.active = true;
                slot.moved = if slot.fits(light) {
                    None
                } else {
                    Some((*light, slot.moved.map_or(0, |m| m.1) + 1))
                };
                if slot.complete() && (slot.at_once || !slot.seen) {
                    slot.strength = 1.0;
                    slot.at_once = false;
                } else if slot.complete() || slot.strength > 0.0 {
                    slot.strength = (slot.strength + fade).min(1.0);
                }
                continue;
            }
            let free = self.slots.iter().position(Option::is_none).or_else(|| {
                // One that has already begun to go, or else any of them.
                let unwanted = |s: &Slot| !closest.iter().any(|c| c.id == s.id);
                let slots = self.slots.iter().enumerate();
                slots
                    .filter_map(|(i, s)| s.as_ref().filter(|s| unwanted(s)).map(|s| (i, s)))
                    .min_by(|a, b| a.1.strength.total_cmp(&b.1.strength))
                    .map(|(i, _)| i)
            });
            let Some(place) = free else {
                continue;
            };
            match &mut self.slots[place] {
                // Its shadow goes before the next one comes.
                Some(old) if old.seen && old.strength > fade => old.strength -= fade,
                slot => {
                    *slot = Some(Slot {
                        seen: seen.contains(id),
                        at_once: !self.seen.contains(id),
                        ..Slot::new(*id, *light, resolution)
                    });
                }
            }
        }
    }

    /// Finds the maps that are wrong, and as many of them as may be drawn, those
    /// that wait longest first.
    fn outdated<'a>(
        &mut self,
        updates: u32,
        draws: &'a DrawList,
        out: &mut Vec<Instance>,
    ) -> Vec<SideDraw<'a>> {
        // The six maps of a light that has moved go together: they have to fit
        // each other. If there are too many, a light keeps its old ones.
        let resolution = self.resolution;
        let mut moved: Vec<_> = self
            .slots
            .iter_mut()
            .flatten()
            .filter(|slot| slot.active && slot.moved.is_some())
            .collect();
        moved.sort_by_key(|slot| std::cmp::Reverse(slot.moved.map(|m| m.1)));
        let mut together = 0;
        for slot in moved {
            if let (Some((light, _)), true) = (slot.moved, together < updates as usize) {
                slot.place(light, resolution);
                together += slot.sides.len();
            }
        }

        let spheres: Vec<_> = self
            .slots
            .iter()
            .map(|slot| {
                let light = slot.as_ref().filter(|slot| slot.active);
                let light = light.map(|s| (s.light.position, s.light.radius));
                light.unwrap_or((Vec3::ZERO, -1.0))
            })
            .collect();
        let casters = draws.near(&spheres);
        let mut wrong = Vec::new();
        for (i, slot) in self.slots.iter_mut().enumerate() {
            let Some(slot) = slot.as_mut().filter(|slot| slot.active) else {
                continue;
            };
            // Those from above.
            let moved =
                slot.strength > 0.0 && slot.sides.iter().all(|side| side.contents.is_none());
            for (j, side) in slot.sides.iter_mut().enumerate() {
                let frustum = Frustum::new(side.view);
                let inside = |c: &&Caster| frustum.touches(c.middle, c.radius);
                let contents = casters[i].iter().filter(inside).fold(1, |sum: u64, c| {
                    (sum.rotate_left(5) ^ c.contents).wrapping_mul(0x9e37_79b9_7f4a_7c15)
                });
                if side.contents == Some(contents) {
                    side.late = 0;
                } else {
                    side.late += 1;
                    let first = side.contents.is_none();
                    wrong.push((moved, slot.seen, first, side.late, i, j, contents));
                }
            }
        }
        // Then those in view, and of them those that were never drawn.
        wrong.sort_by_key(|w| std::cmp::Reverse((w.0, w.1, w.2, w.3)));
        let mut sides = Vec::new();
        for (moved, _, _, _, i, j, contents) in wrong {
            if sides.len() >= updates as usize && !moved {
                break;
            }
            let Some(slot) = &mut self.slots[i] else {
                continue;
            };
            let side = &mut slot.sides[j];
            (side.contents, side.late) = (Some(contents), 0);
            let frustum = Frustum::new(side.view);
            let inside = casters[i]
                .iter()
                .filter(|c| frustum.touches(c.middle, c.radius));
            sides.push(SideDraw {
                layer: i * 6 + j,
                view: side.view,
                calls: draws.calls(inside, out),
            });
        }
        sides
    }

    /// Which shadow a light has.
    pub fn slot(&self, id: u64) -> Option<usize> {
        let holds = |slot: &Option<Slot>| slot.as_ref().is_some_and(|s| s.id == id);
        self.slots.iter().position(holds)
    }

    /// Lights in view that have shadows.
    pub fn shadowed(&self) -> usize {
        let slots = self.slots.iter().flatten();
        slots.filter(|s| s.active && s.seen).count()
    }

    pub fn settings(&self) -> [GpuShadow; MOST_LIGHT_SHADOWS as usize] {
        let mut all = [GpuShadow::default(); MOST_LIGHT_SHADOWS as usize];
        for (i, (out, slot)) in all.iter_mut().zip(&self.slots).enumerate() {
            let Some(slot) = slot else {
                continue;
            };
            let resolution = self.map.resolution as f32;
            let half = Slot::half(&slot.light, self.resolution);
            *out = GpuShadow {
                origin: slot.light.position.extend(slot.strength).to_array(),
                numbers: [
                    (i * 6) as f32,
                    slot.sides.len() as f32,
                    2.0 * half / resolution,
                    resolution,
                ],
                ..*out
            };
            for (view, side) in out.maps.iter_mut().zip(&slot.sides) {
                *view = side.view;
            }
        }
        all
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::render::lights::lights_in_view;
    use crate::render::mesh::Uploader;
    use crate::render::Mesh;
    use crate::{Camera, Color, Cone, MeshData};

    const NONE: [usize; 0] = [];

    /// Which side the shader takes.
    fn side_of(way: Vec3) -> usize {
        let size = way.abs();
        if size.x >= size.y && size.x >= size.z {
            usize::from(way.x < 0.0)
        } else if size.y >= size.z {
            2 + usize::from(way.y < 0.0)
        } else {
            4 + usize::from(way.z < 0.0)
        }
    }

    #[test]
    fn every_direction_is_in_its_map_with_a_border() {
        let light = PointLight::campfire(Vec3::new(3.0, 1.0, -2.0));
        let slot = Slot::new(1, light, 512);
        for x in -5..=5 {
            for y in -5..=5 {
                for z in -5..=5 {
                    let way = Vec3::new(x as f32, y as f32, z as f32);
                    if way == Vec3::ZERO {
                        continue;
                    }
                    let view = slot.sides[side_of(way)].view;
                    let at = view.project_point3(light.position + way);
                    assert!(at.z > 0.0 && at.z < 1.0, "{way}: {at}");
                    let edge = at.x.abs().max(at.y.abs());
                    assert!(edge <= 1.0 - 2.0 * BORDER / 512.0 + 1e-4, "{way}: {at}");
                }
            }
        }
    }

    struct Test {
        shadows: LocalShadows,
        device: wgpu::Device,
        mesh: Mesh,
        settings: LocalLighting,
        clock: f64,
    }

    impl Test {
        fn new() -> Self {
            let (device, queue) = wgpu::Device::noop(&wgpu::DeviceDescriptor::default());
            let uploader = Uploader::new(&device, &queue);
            let cube = MeshData::cuboid(Vec3::ONE);
            Self {
                shadows: LocalShadows::new(&device),
                mesh: Mesh::upload(&uploader, &cube, None).unwrap(),
                device,
                settings: LocalLighting {
                    shadows: 2,
                    shadow_updates: 100,
                    ..LocalLighting::default()
                },
                clock: 0.0,
            }
        }

        /// Lights at these places, with the place as their number, and cubes.
        /// Returns the maps that were drawn.
        fn frame(&mut self, lights: &[(u64, Vec3)], cubes: &[Vec3]) -> Vec<usize> {
            let camera = Camera::look_at(Vec3::new(0.0, 20.0, 40.0), Vec3::ZERO);
            let frustum = Frustum::new(camera.view_projection(1.0));
            let lights = lights.iter().map(|(id, at)| ShiningLight {
                id: Some(*id),
                light: PointLight {
                    radius: 5.0,
                    ..PointLight::lantern(*at)
                },
                now: 1.0,
            });
            let in_view = lights_in_view(lights.clone(), &camera, &frustum);
            let mut draws = DrawList::default();
            for at in cubes {
                draws.add(&self.mesh, [(Mat4::from_translation(*at), Color::WHITE)]);
            }
            self.clock += 0.1;
            let mut out = Vec::new();
            let (_, sides) = self.shadows.prepare(
                &self.device,
                &self.settings,
                lights,
                &in_view,
                Vec3::ZERO,
                self.clock,
                &draws,
                &mut out,
            );
            sides.iter().map(|side| side.layer).collect()
        }

        fn strengths(&self) -> Vec<(u64, f32)> {
            let slots = self.shadows.slots.iter().flatten();
            slots.map(|s| (s.id, s.strength)).collect()
        }
    }

    #[test]
    fn only_what_changed_is_drawn_again() {
        let mut test = Test::new();
        let light = [(7, Vec3::ZERO)];
        let (right, left) = (Vec3::X * 3.0, Vec3::X * -3.0);
        assert!(!test.shadows.used);
        assert_eq!(test.frame(&[], &[right]), NONE);
        assert!(!test.shadows.used, "no memory without lights");
        let mut all = test.frame(&light, &[right, left]);
        all.sort_unstable();
        assert_eq!(all, [0, 1, 2, 3, 4, 5]);
        assert_eq!(test.frame(&light, &[right, left]), NONE);
        assert_eq!(test.frame(&light, &[right + Vec3::Y * 0.1, left]), [0]);
        assert_eq!(test.frame(&light, &[left]), [0], "it went away");
        assert_eq!(test.frame(&light, &[left, Vec3::X * 90.0]), NONE, "too far");
        // The light itself moves.
        assert_eq!(test.frame(&[(7, Vec3::Y * 0.1)], &[left]).len(), 6);
        assert_eq!(test.frame(&[(7, Vec3::Y * 0.101)], &[left]), NONE, "barely");
    }

    #[test]
    fn few_maps_in_a_frame_but_all_in_the_end() {
        let mut test = Test::new();
        test.settings.shadow_updates = 4;
        let lights = [(1, Vec3::X * -8.0), (2, Vec3::X * 8.0)];
        let mut drawn = Vec::new();
        for frame in 0..3 {
            assert!(test.strengths().iter().filter(|s| s.1 > 0.0).count() <= frame);
            let sides = test.frame(&lights, &[]);
            assert_eq!(sides.len(), 4);
            drawn.extend(sides);
        }
        drawn.sort_unstable();
        assert_eq!(drawn, (0..12).collect::<Vec<_>>());
        // The maps of a light that already has a shadow stay together.
        for _ in 0..5 {
            assert_eq!(test.frame(&lights, &[]), NONE);
        }
        let moved = [(1, Vec3::X * -7.0), (2, Vec3::X * 8.0)];
        assert_eq!(test.frame(&moved, &[]).len(), 6);
    }

    #[test]
    fn the_closest_lights_have_shadows() {
        let mut test = Test::new();
        let at = |x: f32| Vec3::X * x;
        let lights = [(1, at(2.0)), (2, at(-3.0)), (3, at(9.0))];
        for _ in 0..6 {
            test.frame(&lights, &[]);
        }
        assert_eq!(test.strengths(), [(1, 1.0), (2, 1.0)]);
        // The third is closer than the second now, but not by much.
        let lights = [(1, at(2.0)), (2, at(-3.0)), (3, at(2.8))];
        test.frame(&lights, &[]);
        assert_eq!(test.strengths(), [(1, 1.0), (2, 1.0)]);
        // Now it is. The old shadow goes before the new one comes.
        let lights = [(1, at(2.0)), (2, at(-3.0)), (3, at(1.0))];
        test.frame(&lights, &[]);
        let [(1, 1.0), (2, less)] = test.strengths()[..] else {
            panic!("{:?}", test.strengths());
        };
        assert!(less > 0.0 && less < 1.0);
        for _ in 0..12 {
            test.frame(&lights, &[]);
        }
        assert_eq!(test.strengths(), [(1, 1.0), (3, 1.0)]);
        // One that is gone gives its place up when somebody needs it.
        test.settings.shadows = 0;
        assert_eq!(test.frame(&lights, &[]), NONE);
        assert!(!test.shadows.used && test.strengths().is_empty());
    }

    #[test]
    fn who_comes_into_view_has_its_shadow_at_once() {
        let mut test = Test::new();
        test.settings.shadows = 1;
        // Behind the camera, which looks at the middle from there.
        let (near, behind) = ((1, Vec3::ZERO), (2, Vec3::Z * 80.0));
        test.frame(&[near, behind], &[]);
        test.frame(&[near, behind], &[]);
        assert_eq!(test.strengths(), [(1, 1.0)], "it was not there before");
        // A place that is left over is made ready for one that is not in view.
        test.settings.shadows = 2;
        for _ in 0..2 {
            test.frame(&[near, behind], &[]);
        }
        assert_eq!(test.strengths().last(), Some(&(2, 1.0)));
        assert_eq!(test.shadows.shadowed(), 1, "one of them in view");
        // It gives its place up without delay.
        let other = (3, Vec3::X * 9.0);
        test.frame(&[near, other, behind], &[]);
        assert_eq!(test.shadows.slot(2), None);
        assert_eq!(test.frame(&[near, other, behind], &[]), NONE);
        assert_eq!(test.strengths().last(), Some(&(3, 1.0)));
    }

    #[test]
    fn a_shadow_comes_slowly_to_a_light_that_was_there() {
        let mut test = Test::new();
        test.settings.shadows = 1;
        let lights = |x: f32| [(1, Vec3::X * 3.0), (2, Vec3::X * x)];
        for _ in 0..3 {
            test.frame(&lights(9.0), &[]);
        }
        let mut last = 1.0;
        let mut frames = [0, 0];
        for _ in 0..20 {
            test.frame(&lights(1.0), &[]);
            let [(id, strength)] = test.strengths()[..] else {
                panic!("one place");
            };
            let step = if id == 1 { last - strength } else { strength };
            if id == 2 && strength == 1.0 {
                break;
            }
            frames[id as usize - 1] += 1;
            assert!(step < 0.2 || id == 2, "{step}");
            last = strength;
        }
        // Tenths of a second, each way.
        assert!(frames.iter().all(|n| (5..=7).contains(n)), "{frames:?}");
    }

    #[test]
    fn a_narrow_cone_has_one_map() {
        let with = |outer: f32| {
            let light = PointLight {
                cone: Some(Cone {
                    direction: Vec3::NEG_Y,
                    inner: 10.0,
                    outer,
                }),
                ..PointLight::default()
            };
            Slot::new(1, light, 256)
        };
        assert_eq!(with(80.0).sides.len(), 6);
        let slot = with(40.0);
        assert_eq!(slot.sides.len(), 1);
        let edge = Vec3::new(40f32.to_radians().sin(), -40f32.to_radians().cos(), 0.0);
        let at = slot.sides[0].view.project_point3(edge * 3.0);
        assert!(at.x.abs() > 0.9 && at.x.abs() < 1.0);
    }
}
