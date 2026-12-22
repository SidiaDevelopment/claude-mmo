// Stars, the Milky Way and the moon. After `sky.wgsl`; nothing here is a
// picture, all of it is calculated.

// Three random numbers and one more for a cell (Jarzynski and Olano 2020).
fn random4(cell: vec4<u32>) -> vec4<f32> {
    var v = cell * 1664525u + 1013904223u;
    v.x += v.y * v.w;
    v.y += v.z * v.x;
    v.z += v.x * v.y;
    v.w += v.y * v.z;
    v ^= v >> vec4<u32>(16u);
    v.x += v.y * v.w;
    v.y += v.z * v.x;
    v.z += v.x * v.y;
    v.w += v.y * v.z;
    return vec4<f32>(v >> vec4<u32>(8u)) / 16777216.0;
}

// In the space of the stars: the pole of the Milky Way, and its bright middle.
const GALAXY_POLE: vec3<f32> = vec3<f32>(0.8780, 0.4540, 0.1514);
const GALAXY_MIDDLE: vec3<f32> = vec3<f32>(-0.0287, -0.2656, -0.9637);

// Seconds, as in `sky.rs`: how often the fastest and the slowest star twinkle
// in this time must be whole numbers.
const TWINKLE_SLOW: f32 = 50.0;
const TWINKLE_FAST: f32 = 190.0;

// Radians. A star is a spot of at least this size, which has `flux` as its
// brightness. Where a pixel is larger it is a larger and weaker spot, or it
// would come and go while it moves from pixel to pixel.
const STAR: f32 = 0.0006;
const STAR_PIXELS: f32 = 0.62;

// By 37 and 53 degrees.
fn around_z(v: vec3<f32>) -> vec3<f32> {
    return vec3<f32>(v.x * 0.8 + v.y * 0.6, v.y * 0.8 - v.x * 0.6, v.z);
}

fn around_x(v: vec3<f32>) -> vec3<f32> {
    return vec3<f32>(v.x, v.y * 0.6 + v.z * 0.8, v.z * 0.6 - v.y * 0.8);
}

struct Stars {
    // Along a side of the cube around the viewer: cells with at most one star.
    cells: f32,
    seed: u32,
    // How many cells have one, away from the Milky Way and in it.
    share: f32,
    band: f32,
    // Of the weakest star, and the most for the brightest.
    least: f32,
    most: f32,
}

// `direction` and `galaxy_pole` in the space of the stars, or turned from there;
// `pixel` in radians. A star never leaves its cell, not even with its edge, so
// that one cell is all to look at.
fn stars_at(
    direction: vec3<f32>,
    galaxy_pole: vec3<f32>,
    pixel: f32,
    air: f32,
    stars: Stars,
) -> vec3<f32> {
    let a = abs(direction);
    var side = 0u;
    var depth = direction.x;
    var place = direction.yz;
    if a.y >= a.x && a.y >= a.z {
        side = 1u;
        depth = direction.y;
        place = direction.zx;
    } else if a.z >= a.x {
        side = 2u;
        depth = direction.z;
        place = direction.xy;
    }
    // By angle: the cells have nearly the same size everywhere.
    let quarter = 0.7853982;
    let grid = (atan(place / abs(depth)) / quarter * 0.5 + 0.5) * stars.cells;
    let cell = clamp(floor(grid), vec2<f32>(0.0), vec2<f32>(stars.cells - 1.0));
    let face = side * 2u + select(0u, 1u, depth < 0.0);
    let random = random4(vec4<u32>(vec2<u32>(cell), face, stars.seed));

    let spot = cell + 0.5 + (random.xy - 0.5) * 0.6;
    let on_side = tan((spot / stars.cells * 2.0 - 1.0) * quarter);
    let ahead = sign(depth);
    var at = vec3<f32>(ahead, on_side);
    if side == 1u {
        at = vec3<f32>(on_side.y, ahead, on_side.x);
    } else if side == 2u {
        at = vec3<f32>(on_side, ahead);
    }
    at = normalize(at);
    let width = dot(at, galaxy_pole) / 0.2;
    let share = mix(stars.share, stars.band, exp(-width * width));
    if random.z >= share {
        return vec3<f32>(0.0);
    }
    let size = max(pixel * STAR_PIXELS, STAR);
    let away = direction - at;
    let from_middle = dot(away, away) / (2.0 * size * size);
    if from_middle > 12.0 {
        return vec3<f32>(0.0);
    }
    // As in the real sky, each magnitude has about three times as many stars as
    // the one before; here a little less than that.
    let luck = random.z / share;
    let flux = min(stars.least * pow(max(luck, 1e-5), -0.95), stars.most);

    let other = random4(vec4<u32>(vec2<u32>(cell), face + 8u, stars.seed));
    let times = floor(mix(TWINKLE_SLOW, TWINKLE_FAST, other.x));
    let phase = sky.to_stars[1].w * 6.2831853;
    let wave = sin(phase * times + other.y * 40.0)
        * sin(phase * floor(times * 0.37) + other.z * 40.0);
    // More near the horizon, where there is more air.
    let twinkle = 1.0 + (0.18 + 0.3 * (1.0 - air)) * wave;

    // Orange, white and blue; eyes only see a hint of it.
    let warm = mix(vec3<f32>(1.25, 0.95, 0.62), vec3<f32>(1.06, 1.0, 0.9), smoothstep(0.0, 0.35, random.w));
    let color = mix(warm, vec3<f32>(0.78, 0.92, 1.3), smoothstep(0.35, 1.0, random.w));
    let spread = STAR * STAR / (size * size);
    return color * flux * spread * twinkle * exp(-from_middle);
}

// The light of all the stars that are too weak to be seen alone.
fn milky_way(direction: vec3<f32>) -> vec3<f32> {
    let height = dot(direction, GALAXY_POLE);
    let along = dot(direction, GALAXY_MIDDLE);
    let round = atan2(dot(direction, cross(GALAXY_POLE, GALAXY_MIDDLE)), along);
    let middle = exp(-round * round * 0.9);
    if abs(height) > 0.6 {
        return vec3<f32>(0.0);
    }
    // The noise repeats; this goes round a whole number of times.
    let place = vec2<f32>(round / 6.2831853 * 3.0, height * 0.55);
    let large = textureSampleLevel(cloud_noise, cloud_sampler, place + 0.21, 0.0);
    let small = textureSampleLevel(cloud_noise, cloud_sampler, place * vec2<f32>(3.0, 3.0) + 0.6, 0.0);
    let waves = (large.r - 0.5) * 0.10;
    let width = 0.09 + 0.09 * middle;
    let h = (height + waves * 0.7) / width;
    let light = exp(-h * h) * (0.1 + 0.9 * large.g + 1.0 * small.g) * (0.5 + 0.9 * middle);
    // Dust in front of it, along the middle, in torn pieces.
    let lane = (height - 0.012 + waves * 1.1 + (small.g - 0.5) * 0.10) / 0.042;
    let dust = exp(-lane * lane) * smoothstep(0.25, 0.7, large.g + 0.35 * middle);
    let color = mix(vec3<f32>(0.72, 0.88, 1.2), vec3<f32>(1.08, 0.98, 0.9), middle * 0.8);
    return color * light * (1.0 - 0.75 * dust);
}

// Dark plains, and a few craters with bright rays. `at`: on the disc.
fn moon_ground(at: vec2<f32>) -> f32 {
    let large = textureSampleLevel(cloud_noise, cloud_sampler, at * 0.16 + vec2<f32>(0.33, 0.61), 0.0);
    let small = textureSampleLevel(cloud_noise, cloud_sampler, at * 0.55 + vec2<f32>(0.1, 0.4), 0.0);
    let plains = smoothstep(0.48, 0.68, large.r + (small.g - 0.5) * 0.35);
    var bright = 0.95 - 0.62 * plains + (small.g - 0.5) * 0.5;
    var craters = array<vec3<f32>, 5>(
        vec3<f32>(0.12, -0.68, 0.10),
        vec3<f32>(-0.35, 0.12, 0.07),
        vec3<f32>(-0.62, 0.38, 0.05),
        vec3<f32>(0.55, -0.25, 0.06),
        vec3<f32>(0.30, 0.62, 0.05),
    );
    for (var i = 0; i < 5; i++) {
        let off = length(at - craters[i].xy) / craters[i].z;
        bright += 0.22 * exp(-off * off) + 0.10 * exp(-off * 0.55);
    }
    return bright;
}

// `above`: 0 below the horizon; `share`: how much clouds hide here.
fn with_night(
    sky_color: vec3<f32>,
    direction: vec3<f32>,
    pixel: f32,
    above: f32,
    share: f32,
) -> vec3<f32> {
    var color = sky_color;
    let size = sky.to_moon.w;
    let away = direction - sky.to_moon.xyz * dot(direction, sky.to_moon.xyz);
    let ahead = dot(direction, sky.to_moon.xyz) > 0.0;
    var from_middle = 1e3;
    if ahead && size > 0.0 {
        from_middle = length(away) / size;
    }
    let soft = max(pixel / max(size, 1e-4), 0.01);
    let disc = 1.0 - smoothstep(1.0 - 1.5 * soft, 1.0 + 0.7 * soft, from_middle);

    let brightness = sky.to_stars[0].w;
    if brightness > 0.0 && above > 0.0 {
        let d = vec3<f32>(
            dot(direction, sky.to_stars[0].xyz),
            dot(direction, sky.to_stars[1].xyz),
            dot(direction, sky.to_stars[2].xyz),
        );
        // More air and haze near the horizon.
        let air = exp(-(0.035 + 0.035 * sky.cloud_moonlit.w) / (max(direction.y, 0.0) + 0.03));
        // Eyes and films do not see them against a bright sky.
        let hidden = exp(-22.0 * max(sky_brightness(sky_color) - 0.012, 0.0));
        // Clouds hide them more than they hide the sky.
        let clear = (1.0 - share) * (1.0 - share);
        let pole = GALAXY_POLE;
        var stars = stars_at(d, pole, pixel, air, Stars(18.0, 3u, 0.35, 0.5, 0.9, 60.0));
        stars += stars_at(d, pole, pixel, air, Stars(90.0, 1u, 0.10, 0.42, 0.055, 1.5));
        // Each turned in another way, so that nobody sees the rows of cells.
        let a = around_z(d);
        let pole_a = around_z(pole);
        stars += stars_at(a, pole_a, pixel, air, Stars(107.0, 4u, 0.03, 0.42, 0.03, 0.4));
        let b = around_x(a);
        let pole_b = around_x(pole_a);
        stars += stars_at(b, pole_b, pixel, air, Stars(70.0, 2u, 0.10, 0.42, 0.055, 1.5));
        let c = around_z(b);
        let pole_c = around_z(pole_b);
        stars += stars_at(c, pole_c, pixel, air, Stars(97.0, 5u, 0.03, 0.42, 0.03, 0.4));
        stars += milky_way(d) * 0.028 * hidden;
        color += stars * brightness * air * hidden * clear * (1.0 - disc) * above;
    }

    // It is lit from where the sun is, however far below the horizon.
    if from_middle < 1.1 {
        let right = normalize(cross(sky.to_moon.xyz, sky.to_stars[1].xyz) + vec3<f32>(1e-5));
        let at = away / size;
        let height = sqrt(max(1.0 - dot(at, at), 0.0));
        let normal = at - sky.to_moon.xyz * height;
        let facing = dot(normal, sky.to_sun.xyz);
        // Its dust throws light back to where it came from: a full moon is a flat
        // disc, not a ball.
        let lit = pow(saturate(facing + 0.01), 0.6);
        let ground = moon_ground(vec2<f32>(dot(at, right), dot(at, cross(right, sky.to_moon.xyz))));
        // The dark side gets some light from the earth.
        color += sky.moon_disc.rgb * ground * (lit + 0.0035) * disc * disc * above;
    }
    // Light that the air around it scatters.
    let past = max(from_middle - 1.0, 0.0);
    let shine = 0.022 * exp(-past * 0.55) + 0.011 / (1.0 + past * past * 0.06);
    color += sky.moon_disc.rgb * sky.moon_disc.w * shine * above * (0.6 + 0.4 * sky.cloud_moonlit.w);
    return color;
}
