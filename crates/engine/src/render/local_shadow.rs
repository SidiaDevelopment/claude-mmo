//! Shadows of local lights: six maps around each of a few lights, or one for a
//! narrow cone. A map is only drawn again when something in it has changed.
//!
//! The game says each frame what it draws, not what has moved. So each map
//! remembers a number that follows from everything in it; as long as that is the
//! same, the map is still right. A lantern in an empty street is drawn once.
//!
//! There are two sets of them. The *sharp* ones are for the closest lights, as many
//! as the options say. The *plain* ones are for all lights: small maps in which only
//! what stands still is, so that no light ever shines through walls, however many
//! there are. Which lights are the closest changes all the time while the camera
//! moves; what is seen of that is only that a shadow gets sharper or softer.

use std::collections::HashSet;
use std::f32::consts::FRAC_PI_4;

use glam::camera::rh;
use glam::{Mat4, Vec3};

use super::batch::{Call, Caster, DrawList, Frustum, Instance};
use super::lights::{GpuShadow, SeenLight};
use super::shadow::ShadowMap;
use crate::lights::{ShiningLight, MOST_PLAIN_SHADOWS};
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
/// Texels along each side of a plain map.
const PLAIN_RESOLUTION: u32 = 128;
/// Plain maps that are drawn in one frame at most. They are small and nearly all
/// of them are only drawn when a map of the world begins.
const PLAIN_UPDATES: u32 = 12;
/// How many lights are looked at in one frame, whether their plain maps are still
/// right: little changes there, and nobody is close to it.
const PLAIN_CHECKS: usize = 8;
/// What is smaller than this (radius in metres) is not in a plain map.
const PLAIN_SMALLEST: f32 = 0.5;
/// Who walks this close (in metres) to what the camera is aimed at is the player's
/// own character, or somebody it has to do with.
const FOCUS: f32 = 1.5;
/// The part of the radius of a light in which its shadow of them has to be right.
const SEEN: f32 = 0.7;
/// Maps with somebody like that in them that are drawn in the same frame, whatever else
/// waits: those of the closest lights, where the shadow is seen best.
const MOST_FOCUSED: usize = 24;
/// A light this far (in metres) from there waits twice as long as one at that place.
const HALF_AS_URGENT: f32 = 8.0;
/// Plain maps are made for a multiple of so many lights.
const PLAIN_STEP: usize = 16;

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
    /// Whether somebody who walks is in it, where the camera is aimed at.
    focused: bool,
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

/// Which lights a set of maps is for, and what is in them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Kind {
    /// The closest lights, with everything.
    Sharp,
    /// All lights, only with what is large and stands still.
    Plain,
}

/// A map that no longer shows what is there.
struct Wrong {
    /// Its light has moved: its maps have to go together.
    moved: bool,
    /// Somebody who walks where the camera is aimed at is in it.
    focused: bool,
    seen: bool,
    /// It was never drawn.
    first: bool,
    /// The higher, the sooner it is drawn.
    urgency: f32,
    /// Metres from its light to where the camera is aimed at.
    far: f32,
    /// Its light in [`LocalShadows::checked`].
    near: usize,
    side: usize,
    contents: u64,
}

pub(super) struct LocalShadows {
    kind: Kind,
    pub map: ShadowMap,
    slots: Vec<Option<Slot>>,
    resolution: u32,
    clock: f64,
    /// The lights that were in view in the last frame.
    seen: HashSet<u64>,
    /// Whether there are more maps than the one that is always bound.
    pub used: bool,
    /// The place whose plain maps are looked at next.
    next: usize,
    /// Maps that may be drawn in this frame.
    updates: u32,
    /// The places that are looked at in this frame.
    checked: Vec<usize>,
    /// Where the camera is aimed at.
    middle: Vec3,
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
    pub fn new(device: &wgpu::Device, kind: Kind) -> Self {
        Self {
            kind,
            map: maps(device, 1, 1),
            slots: Vec::new(),
            resolution: 1,
            clock: 0.0,
            seen: HashSet::new(),
            used: false,
            next: 0,
            updates: 0,
            checked: Vec::new(),
            middle: Vec3::ZERO,
        }
    }

    /// Chooses the lights that get shadows. Returns whether there is a new texture.
    /// `all`: every light that shines, `in_view`: those of them that may reach
    /// something in the picture. Then come [`Self::spheres`] and [`Self::outdated`].
    pub fn choose(
        &mut self,
        device: &wgpu::Device,
        settings: &LocalLighting,
        all: impl Iterator<Item = ShiningLight>,
        in_view: &[SeenLight],
        middle: Vec3,
        clock: f64,
    ) -> bool {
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
        let (count, resolution, updates) = match self.kind {
            Kind::Sharp => (
                settings.shadows as usize,
                settings.shadow_resolution,
                settings.shadow_updates,
            ),
            Kind::Plain if settings.shadows == 0 => (0, PLAIN_RESOLUTION, 0),
            Kind::Plain => {
                let layers = device.limits().max_texture_array_layers as usize;
                let most = (MOST_PLAIN_SHADOWS as usize).min(layers / 6);
                let count = wanted.len().next_multiple_of(PLAIN_STEP).min(most);
                // New maps are empty: not whenever a light goes out.
                (count.max(self.slots.len()), PLAIN_RESOLUTION, PLAIN_UPDATES)
            }
        };
        // The maps are made when the first light needs them.
        let needed = count > 0 && (self.used || wanted.iter().any(|w| w.seen));
        let mut new = false;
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
        self.updates = updates;
        self.middle = middle;
        new
    }

    /// Where the things are that the maps have to be compared with, for
    /// [`DrawList::near`]. `covered`: the lights whose shadow in this set nobody
    /// sees, because they have a better one.
    pub fn spheres(&mut self, covered: &HashSet<u64>) -> Vec<(Vec3, f32)> {
        self.checked = self.next_to_check(covered);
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
            if let (Some((light, _)), true) = (slot.moved, together < self.updates as usize) {
                slot.place(light, resolution);
                together += slot.sides.len();
            }
        }
        let places = self.checked.iter().filter_map(|i| self.slots[*i].as_ref());
        places.map(|s| (s.light.position, s.light.radius)).collect()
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

    /// The places whose maps are compared with what is there now: all sharp ones; of
    /// the plain ones those that are not finished, and some others in turn.
    fn next_to_check(&mut self, covered: &HashSet<u64>) -> Vec<usize> {
        let count = self.slots.len();
        let slot = |place: usize| self.slots[place].as_ref().filter(|slot| slot.active);
        if self.kind == Kind::Sharp {
            return (0..count).filter(|i| slot(*i).is_some()).collect();
        }
        let urgent = |slot: &Slot| !slot.complete() || slot.moved.is_some();
        let mut places: Vec<_> = (0..count)
            .filter(|i| slot(*i).is_some_and(urgent))
            .collect();
        let in_turn = (0..count)
            .map(|i| (self.next + i) % count)
            .filter(|i| slot(*i).is_some_and(|s| !urgent(s) && !covered.contains(&s.id)))
            .take(PLAIN_CHECKS);
        let in_turn: Vec<_> = in_turn.collect();
        if let Some(last) = in_turn.last() {
            self.next = last + 1;
        }
        places.extend(in_turn);
        places
    }

    /// Finds the maps that are wrong, given what is near each of [`Self::spheres`],
    /// and as many of them as may be drawn: first those with the player's own character,
    /// which do not count, then those that wait longest, the closer the sooner. Adds
    /// their instances to `out`.
    pub fn outdated<'a>(
        &mut self,
        casters: &[Vec<Caster>],
        draws: &'a DrawList,
        out: &mut Vec<Instance>,
    ) -> Vec<SideDraw<'a>> {
        let updates = self.updates;
        let mut wrong = Vec::new();
        let (kind, middle) = (self.kind, self.middle);
        // At the edge of a light nobody sees its shadow among those of the others.
        let focused = |c: &Caster, light: &PointLight| {
            c.animated
                && c.middle.distance(middle) < c.radius + FOCUS
                && c.middle.distance(light.position) < SEEN * light.radius
        };
        let counts =
            |c: &&Caster| kind == Kind::Sharp || (!c.animated && c.radius > PLAIN_SMALLEST);
        for (near, place) in self.checked.iter().enumerate() {
            let Some(slot) = &mut self.slots[*place] else {
                continue;
            };
            // Those from above.
            let moved =
                slot.strength > 0.0 && slot.sides.iter().all(|side| side.contents.is_none());
            for (j, side) in slot.sides.iter_mut().enumerate() {
                let frustum = Frustum::new(side.view);
                let inside = |c: &&Caster| frustum.touches(c.middle, c.radius);
                let counted = casters[near].iter().filter(counts);
                side.focused = false;
                let contents = counted.filter(inside).fold(1, |sum: u64, c| {
                    side.focused |= focused(c, &slot.light);
                    (sum.rotate_left(5) ^ c.contents).wrapping_mul(0x9e37_79b9_7f4a_7c15)
                });
                if side.contents == Some(contents) {
                    side.late = 0;
                } else {
                    side.late += 1;
                    let far = slot.light.position.distance(middle);
                    wrong.push(Wrong {
                        moved,
                        focused: side.focused && slot.seen,
                        seen: slot.seen,
                        first: side.contents.is_none(),
                        urgency: side.late as f32 / (HALF_AS_URGENT + far),
                        far,
                        near,
                        side: j,
                        contents,
                    });
                }
            }
        }
        // Of those with the own character only the closest go before all others.
        wrong.sort_by(|a, b| (b.focused.cmp(&a.focused)).then_with(|| a.far.total_cmp(&b.far)));
        for late in wrong.iter_mut().skip(MOST_FOCUSED) {
            late.focused = false;
        }
        // Then those in view, and of them those that were never drawn.
        wrong.sort_by(|a, b| {
            let order = |w: &Wrong| (w.moved, w.focused, w.seen, w.first);
            (order(b).cmp(&order(a))).then_with(|| b.urgency.total_cmp(&a.urgency))
        });
        let mut sides = Vec::new();
        let mut counted = 0;
        for late in wrong {
            let (near, j, contents) = (late.near, late.side, late.contents);
            let i = self.checked[near];
            if !late.focused {
                if counted >= updates as usize && !late.moved {
                    break;
                }
                counted += 1;
            }
            let Some(slot) = &mut self.slots[i] else {
                continue;
            };
            let side = &mut slot.sides[j];
            (side.contents, side.late) = (Some(contents), 0);
            let frustum = Frustum::new(side.view);
            let inside = casters[near]
                .iter()
                .filter(counts)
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

    /// The lights whose shadow is there entirely and up to date.
    pub fn finished(&self) -> HashSet<u64> {
        let slots = self.slots.iter().flatten();
        slots
            .filter(|s| s.active && s.strength >= 1.0)
            .map(|s| s.id)
            .collect()
    }

    /// Lights in view that have shadows.
    pub fn shadowed(&self) -> usize {
        let slots = self.slots.iter().flatten();
        slots.filter(|s| s.active && s.seen).count()
    }

    /// Of the maps in view that are wrong: how many, for how many frames the oldest has
    /// been, and the oldest of those with the player's own character.
    pub fn waiting(&self) -> (usize, u32, u32) {
        let slots = self.slots.iter().flatten().filter(|s| s.active && s.seen);
        let sides = slots.flat_map(|s| &s.sides).filter(|side| side.late > 0);
        sides.fold((0, 0, 0), |(count, oldest, own), side| {
            let own = if side.focused {
                own.max(side.late)
            } else {
                own
            };
            (count + 1, oldest.max(side.late), own)
        })
    }

    /// Writes what the shader has to know, to as many places as there are.
    pub fn write_settings(&self, all: &mut [GpuShadow]) {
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
        /// The cubes are somebody who walks.
        walkers: bool,
    }

    impl Test {
        fn new() -> Self {
            Self::of(Kind::Sharp)
        }

        fn of(kind: Kind) -> Self {
            let (device, queue) = crate::render::gpu::noop();
            let uploader = Uploader::new(&device, &queue);
            let cube = MeshData::cuboid(Vec3::ONE);
            Self {
                shadows: LocalShadows::new(&device, kind),
                mesh: Mesh::upload(&uploader, &cube, None).unwrap(),
                device,
                settings: LocalLighting {
                    shadows: 2,
                    shadow_updates: 100,
                    ..LocalLighting::default()
                },
                clock: 0.0,
                walkers: false,
            }
        }

        /// Lights at these places, with the place as their number, and cubes.
        /// Returns the maps that were drawn.
        fn frame(&mut self, lights: &[(u64, Vec3)], cubes: &[Vec3]) -> Vec<usize> {
            self.frame_beside(lights, cubes, &HashSet::new())
        }

        fn frame_beside(
            &mut self,
            lights: &[(u64, Vec3)],
            cubes: &[Vec3],
            covered: &HashSet<u64>,
        ) -> Vec<usize> {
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
            self.shadows.choose(
                &self.device,
                &self.settings,
                lights,
                &in_view,
                Vec3::ZERO,
                self.clock,
            );
            let mut near = draws.near(&self.shadows.spheres(covered));
            for caster in near.iter_mut().flatten() {
                caster.animated = self.walkers;
            }
            let sides = self.shadows.outdated(&near, &draws, &mut out);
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

    /// Every map changes in every frame; which of them are drawn?
    #[test]
    fn the_own_character_never_waits_and_who_is_close_waits_less() {
        let wait = |own: bool| {
            let mut test = Test::new();
            test.settings.shadow_updates = 2;
            test.walkers = own;
            // The camera is aimed at the middle.
            let lights = [(1, Vec3::X * 2.0), (2, Vec3::X * -20.0)];
            for _ in 0..12 {
                test.frame(&lights, &[]);
            }
            let mut drawn = [0; 12];
            for i in 0..60 {
                let up = Vec3::Y * 0.01 * i as f32;
                // One in the middle, and some on four sides of the light far away.
                let far = [Vec3::X, Vec3::NEG_X, Vec3::Z, Vec3::NEG_Z];
                let far = far.map(|way| Vec3::X * -20.0 + way * 3.0 + up);
                let near = [Vec3::X, Vec3::NEG_X, Vec3::Z, Vec3::NEG_Z];
                let near = near.map(|way| Vec3::X * 2.0 + way * 2.0 + up);
                for layer in test.frame(&lights, &[&near[..], &far[..]].concat()) {
                    drawn[layer] += 1;
                }
            }
            drawn
        };
        let drawn = wait(false);
        assert_eq!(drawn.iter().sum::<i32>(), 120);
        let sum = |all: &[i32]| all.iter().sum::<i32>();
        assert!(sum(&drawn[..6]) > sum(&drawn[6..]), "{drawn:?}");
        assert!(sum(&drawn[6..]) > 20, "nobody is forgotten: {drawn:?}");
        // Side 1 looks from the first light to the middle.
        let drawn = wait(true);
        assert_eq!(drawn[1], 60, "in every frame: {drawn:?}");
        assert!(sum(&drawn) > 120, "beside the others: {drawn:?}");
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
    fn every_light_has_a_plain_shadow() {
        let mut test = Test::of(Kind::Plain);
        let lights: Vec<_> = (0..40)
            .map(|i| (i, Vec3::new((i % 8) as f32, 0.0, (i / 8) as f32) * 2.0))
            .collect();
        for _ in 0..40 * 6 / PLAIN_UPDATES + 8 {
            assert!(test.frame(&lights, &[]).len() <= PLAIN_UPDATES as usize);
        }
        assert_eq!(test.shadows.finished().len(), 40, "two would be sharp");
        // Fewer lights are no reason to begin anew.
        assert_eq!(test.frame(&lights[..5], &[]), NONE);
        assert_eq!(test.shadows.finished().len(), 5);
        test.settings.shadows = 0;
        test.frame(&lights, &[]);
        assert!(!test.shadows.used, "switched off");
    }

    #[test]
    fn plain_shadows_follow_what_stands_and_wait_while_there_are_sharp_ones() {
        let mut test = Test::of(Kind::Plain);
        let light = [(7, Vec3::ZERO)];
        assert_eq!(test.frame(&light, &[Vec3::X * 3.0]).len(), 6);
        assert_eq!(test.frame(&light, &[Vec3::X * 3.0]), NONE);
        let covered = HashSet::from([7]);
        assert_eq!(test.frame_beside(&light, &[Vec3::X * 2.0], &covered), NONE);
        assert_eq!(test.frame(&light, &[Vec3::X * 2.0]), [0]);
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
