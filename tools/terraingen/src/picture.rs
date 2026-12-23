//! A map from above: heights as colours with a line for every metre, ground one
//! cannot walk on in red, and what the map file places.

use anyhow::Context;
use gamedata::{MapDef, Obstacle};

const PIXELS_PER_METRE: f32 = 10.0;

type Color = [f32; 3];

pub fn from_above(map: &MapDef) -> anyhow::Result<Vec<u8>> {
    let terrain = map.terrain.as_ref().context("the map is flat")?;
    let heights = terrain.heights();
    let size = [0, 1].map(|i| ((map.max[i] - map.min[i]) * PIXELS_PER_METRE) as u32);
    let mut pixels = Vec::with_capacity((size[0] * size[1] * 3) as usize);
    for row in 0..size[1] {
        for column in 0..size[0] {
            let x = map.min[0] + (column as f32 + 0.5) / PIXELS_PER_METRE;
            let z = map.min[1] + (row as f32 + 0.5) / PIXELS_PER_METRE;
            let height = heights.height_at(x, z);
            let mut color = colors(height);
            if !terrain.is_walkable(x, z) {
                color = [0.75, 0.12, 0.08];
            }
            // Light from the upper left.
            let [nx, ny, nz] = heights.normal_at(x, z);
            let light = (0.55 * ny - 0.6 * nx - 0.6 * nz).clamp(0.0, 1.2) / 0.55;
            color = color.map(|c| c * (0.35 + 0.65 * light));
            // As wide as two pixels, however steep the ground is.
            let slope = heights.slope_at(x, z).max(0.02);
            let to_line = (height - height.round()).abs() / slope * PIXELS_PER_METRE;
            if to_line < 1.0 {
                color = mix(color, [0.1, 0.12, 0.08], 0.55);
            }
            if let Some(mark) = mark(map, [x, z]) {
                color = mark;
            }
            pixels.extend(color.map(|c| (c.clamp(0.0, 1.0) * 255.0) as u8));
        }
    }
    let mut file = Vec::new();
    let mut encoder = png::Encoder::new(&mut file, size[0], size[1]);
    encoder.set_color(png::ColorType::Rgb);
    encoder.set_depth(png::BitDepth::Eight);
    let mut writer = encoder.write_header()?;
    writer.write_image_data(&pixels)?;
    writer.finish()?;
    Ok(file)
}

/// Dark green for the lowest ground, light yellow for the highest.
fn colors(height: f32) -> Color {
    const STEPS: [(f32, Color); 4] = [
        (-2.5, [0.13, 0.30, 0.26]),
        (0.0, [0.33, 0.52, 0.25]),
        (3.5, [0.66, 0.68, 0.36]),
        (8.0, [0.95, 0.90, 0.72]),
    ];
    let mut color = STEPS[0].1;
    for pair in STEPS.windows(2) {
        let ((from, a), (to, b)) = (pair[0], pair[1]);
        if height > from {
            color = mix(a, b, ((height - from) / (to - from)).min(1.0));
        }
    }
    color
}

fn mix(a: Color, b: Color, part: f32) -> Color {
    [0, 1, 2].map(|i| a[i] + (b[i] - a[i]) * part)
}

/// Spawn white, portals blue, spawners orange with a ring around the ground
/// their monsters appear on, NPCs pink, obstacles grey.
fn mark(map: &MapDef, [x, z]: [f32; 2]) -> Option<Color> {
    let distance = |to: [f32; 2]| ((x - to[0]).powi(2) + (z - to[1]).powi(2)).sqrt();
    let on = |to: [f32; 2], radius: f32| (distance(to) - radius).abs() < 0.12;
    if distance(map.spawn) < 0.6 || on(map.spawn, map.spawn_radius) {
        return Some([1.0; 3]);
    }
    let portal = |p: &gamedata::Portal| distance(p.center) < p.radius;
    if map.portal.iter().any(portal) {
        return Some([0.2, 0.45, 1.0]);
    }
    if map.npc.iter().any(|n| distance(n.position) < 0.6) {
        return Some([1.0, 0.4, 0.8]);
    }
    let spawner = |s: &gamedata::Spawner| distance(s.center) < 0.8 || on(s.center, s.radius);
    if map.spawner.iter().any(spawner) {
        return Some([1.0, 0.55, 0.1]);
    }
    let solid = |o: &Obstacle| match o {
        Obstacle::Box {
            center,
            half_extents,
            ..
        } => (x - center[0]).abs() < half_extents[0] && (z - center[1]).abs() < half_extents[1],
        Obstacle::Cylinder { center, radius, .. } => distance(*center) < *radius,
    };
    map.obstacle
        .iter()
        .any(solid)
        .then_some([0.35, 0.35, 0.38])
}
