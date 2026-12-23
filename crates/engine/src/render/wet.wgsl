// How rain changes what the scene looks like: wet things are darker and shine, and
// water stands on flat ground. After `water_model.wgsl`, whose noise it uses.

// How much water is on a surface that faces this way: walls get less, undersides
// nothing. 0 without rain, which costs nothing.
fn rain_on(normal: vec3<f32>) -> f32 {
    return sky.weather.x * smoothstep(-0.15, 0.75, normal.y);
}

// Where water stands, 0 to 1.
fn puddle_at(world: vec3<f32>, normal: vec3<f32>) -> f32 {
    let wet = sky.weather.x;
    if wet < 0.3 || normal.y < 0.97 {
        return 0.0;
    }
    let hollows = water_noise(world.xz * 0.42, 41u) * 0.65 + water_noise(world.xz * 1.7, 42u) * 0.35;
    // They grow with the rain, at most to a quarter of the ground.
    let from_height = 0.95 - 0.33 * wet;
    return smoothstep(from_height, from_height + 0.10, hollows) * smoothstep(0.97, 0.99, normal.y);
}

// The colour of a surface, which water between its grains makes darker and fuller.
fn wet_color(dry: vec3<f32>, world: vec3<f32>, normal: vec3<f32>) -> vec3<f32> {
    let wet = rain_on(normal);
    if wet <= 0.0 {
        return dry;
    }
    let grey = sky_brightness(dry);
    let full = max(dry + (dry - grey) * 0.2, vec3<f32>(0.0));
    return full * mix(1.0, 0.56, wet);
}

// How the ground leans below a drop that has just hit a puddle.
fn rings_at(world: vec2<f32>, seed: u32) -> vec2<f32> {
    let place = world * 3.2 + vec2<f32>(f32(seed) * 0.37);
    let cell = floor(place);
    let i = vec2<i32>(cell);
    let turns = sky.weather.z * 1.4 + water_random(i.x, i.y, seed);
    let turn = u32(i32(floor(turns))) & 1023u;
    let age = fract(turns);
    let middle = vec2<f32>(
        0.3 + 0.4 * water_random(i.x, i.y, seed + 7u + turn),
        0.3 + 0.4 * water_random(i.x, i.y, seed + 1031u + turn),
    );
    if water_random(i.x, i.y, seed + 2063u + turn) > sky.weather.y * 1.3 {
        return vec2<f32>(0.0);
    }
    let away = place - cell - middle;
    let distance = length(away);
    let from_ring = (distance - age * 0.3) / 0.05;
    let wave = sin(from_ring * 3.0) * exp(-from_ring * from_ring) * (1.0 - age);
    return away / max(distance, 1e-3) * wave;
}

struct WetSurface {
    normal: vec3<f32>,
    roughness: f32,
    puddle: f32,
}

fn wet_surface(
    bumpy: vec3<f32>,
    smooth_normal: vec3<f32>,
    roughness: f32,
    world: vec3<f32>,
) -> WetSurface {
    let wet = rain_on(smooth_normal);
    if wet <= 0.0 {
        return WetSurface(bumpy, roughness, 0.0);
    }
    let puddle = puddle_at(world, smooth_normal);
    var normal = bumpy;
    if puddle > 0.0 {
        var lean = vec2<f32>(0.0);
        let near = 1.0 - smoothstep(8.0, 16.0, distance(world, globals.camera_position.xyz));
        if near > 0.0 && sky.weather.y > 0.0 {
            lean = (rings_at(world.xz, 51u) + rings_at(world.xz, 52u)) * 0.22 * near;
        }
        let surface = normalize(smooth_normal + vec3<f32>(lean.x, 0.0, lean.y));
        normal = normalize(mix(bumpy, surface, puddle));
    }
    let film = mix(roughness, max(roughness * 0.55, 0.25), wet);
    return WetSurface(normal, mix(film, 0.07, puddle), puddle);
}
