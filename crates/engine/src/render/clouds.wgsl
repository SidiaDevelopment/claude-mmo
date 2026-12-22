// Clouds with a thickness: walks along the line of sight through them. Behind
// `common.wgsl` and `sky.wgsl`; see `clouds.rs`.

struct CloudModel {
    // Height of the lowest and the highest, how much light a metre of the thickest
    // cloud takes away, how much of the sky they cover.
    layer: vec4<f32>,
    // Where the large and small lumps on the map have moved to.
    map_offsets: vec4<f32>,
    // The same for the shapes, and for what frays their edges.
    shape_offset: vec4<f32>,
    detail_offset: vec4<f32>,
    // Of the light: the direction to it, and its colour up there.
    to_light: vec4<f32>,
    light: vec4<f32>,
    // Of the whole picture, and of the part that is new in this frame.
    sizes: vec4<f32>,
    // Which pixel of each 2 x 2 is new; 1 if there is an old picture; how much of
    // it a new pixel replaces at least.
    now: vec4<f32>,
    // How many along the line of sight and to the light; metres after which a third
    // of a cloud is left in the haze; where between two steps to look.
    steps: vec4<f32>,
    // On the map: the middle of the shadows, their size in metres, strength.
    shadow: vec4<f32>,
    // How far along x and z a beam of light gets for a metre up, and the height
    // that the picture of the shadows is for.
    slope: vec4<f32>,
    // How far the camera has moved since the last frame, compared with the clouds.
    moved: vec4<f32>,
    // As `view_forward` and so on, in the last frame.
    old_forward: vec4<f32>,
    old_right: vec4<f32>,
    old_up: vec4<f32>,
}

@group(1) @binding(0) var<uniform> clouds: CloudModel;
@group(1) @binding(1) var cloud_shape: texture_3d<f32>;
@group(1) @binding(2) var cloud_detail: texture_3d<f32>;
@group(1) @binding(3) var repeating: sampler;

// Metres after which each repeats; the same is in `clouds.rs`.
const MAP_LARGE: f32 = 15000.0;
const MAP_SMALL: f32 = 5300.0;
const SHAPE: f32 = 3700.0;
const DETAIL: f32 = 560.0;

// Smaller than the earth, so that the clouds come down to the horizon.
const PLANET: f32 = 1200000.0;
const FARTHEST: f32 = 45000.0;

struct FullOutput {
    @builtin(position) clip_position: vec4<f32>,
}

@vertex
fn vs_full(@builtin(vertex_index) index: u32) -> FullOutput {
    let x = f32(i32(index & 1u) * 4 - 1);
    let y = f32(i32(index >> 1u) * 4 - 1);
    return FullOutput(vec4<f32>(x, y, 0.0, 1.0));
}

// How much cloud there is at a place on the map: 0 none, 1 closed. Without the small
// parts of the map: they would become walls and folds from the bottom to the top.
fn cover_at(at: vec2<f32>) -> f32 {
    let large = textureSampleLevel(cloud_noise, repeating, at / MAP_LARGE + clouds.map_offsets.xy, 1.5).r;
    let small = textureSampleLevel(cloud_noise, repeating, at / MAP_SMALL + clouds.map_offsets.zw, 2.5).g;
    let least = 0.94 - 1.28 * clouds.layer.w;
    return smoothstep(least, least + 0.75, large + (small - 0.5) * 0.5);
}

// How thick the cloud is, 0 to 1. `part`: of the height of the layer. `fine`: with
// frayed edges.
fn cloud_density(at: vec3<f32>, part: f32, fine: bool) -> f32 {
    let cover = cover_at(at.xz);
    if cover <= 0.0 || part <= 0.0 || part >= 1.0 {
        return 0.0;
    }
    // Flat below; where there is more cloud it also gets higher.
    let top = mix(0.22, 1.0, cover * sqrt(cover));
    let form = smoothstep(0.0, 0.06, part) * (1.0 - smoothstep(top * 0.35, top, part));
    let shape = textureSampleLevel(cloud_shape, repeating, at / SHAPE + clouds.shape_offset.xyz, 0.0).r;
    let least = min(0.88 - 0.8 * cover + 0.22 * part * (1.0 - cover), 0.96);
    var density = saturate((shape * form - least) / (1.0 - least) * 1.6);
    if density <= 0.0 || !fine {
        return density;
    }
    let place = at / DETAIL + clouds.detail_offset.xyz;
    // Three times as often it still repeats together with the offset.
    let small = textureSampleLevel(cloud_detail, repeating, place, 0.0).r * 0.68
        + textureSampleLevel(cloud_detail, repeating, place * 3.0, 0.0).r * 0.32;
    // Threads below, round heads above.
    let frayed = mix(small, 1.0 - small, saturate(part * 6.0)) * 0.5;
    density = saturate((density - frayed * (1.0 - density)) / (1.0 - frayed));
    // Thinner below, so that not everything there is the same grey.
    return density * mix(0.3, 1.0, smoothstep(0.0, 0.3, part));
}

fn phase(cos_angle: f32, g: f32) -> f32 {
    let base = 1.0 + g * g - 2.0 * g * cos_angle;
    // 1 for light that is scattered evenly.
    return (1.0 - g * g) / (base * sqrt(base));
}

// How much of the light gets to a place, and from there to the eye. Light that was
// scattered several times gets further and has less of a direction (Wrenninge
// 2013).
fn lit_part(at: vec3<f32>, height: f32, cos_light: f32) -> f32 {
    let thickness = clouds.layer.y - clouds.layer.x;
    var depth = 0.0;
    var distance = 0.0;
    var step = thickness * 0.022;
    for (var i = 0; i < i32(clouds.steps.y); i++) {
        let there = distance + step * 0.5;
        let p = at + clouds.to_light.xyz * there;
        let part = (height + clouds.to_light.y * there - clouds.layer.x) / thickness;
        depth += cloud_density(p, part, false) * step;
        distance += step;
        step *= 1.75;
    }
    depth *= clouds.layer.z;
    var sum = 0.0;
    var strength = 1.0;
    var reach = 1.0;
    var direction = 1.0;
    for (var i = 0; i < 3; i++) {
        let forward = phase(cos_light, 0.78 * direction);
        let back = phase(cos_light, -0.25 * direction);
        sum += strength * exp(-depth * reach) * mix(back, forward, 0.42);
        strength *= 0.62;
        reach *= 0.22;
        direction *= 0.45;
    }
    return sum;
}

struct Seen {
    // Light of the clouds, and the part of what is behind them that is seen.
    @location(0) color: vec4<f32>,
    // Mean distance in metres.
    @location(1) distance: vec4<f32>,
}

// How far it is along a direction to a height above the camera.
fn distance_to(height: f32, up: f32) -> f32 {
    let bend = (1.0 - up * up) / (2.0 * PLANET);
    return 2.0 * height / (up + sqrt(max(up * up + 4.0 * bend * height, 1e-12)));
}

fn walk(direction: vec3<f32>, offset: f32) -> Seen {
    let eye = globals.camera_position.xyz;
    let nothing = Seen(vec4<f32>(0.0, 0.0, 0.0, 1.0), vec4<f32>(FARTHEST, 0.0, 0.0, 0.0));
    if direction.y < 0.004 || eye.y >= clouds.layer.x {
        return nothing;
    }
    let begin = distance_to(clouds.layer.x - eye.y, direction.y);
    let end = min(distance_to(clouds.layer.y - eye.y, direction.y), begin + 11000.0);
    if begin >= FARTHEST {
        return nothing;
    }
    let bend = (1.0 - direction.y * direction.y) / (2.0 * PLANET);
    let thickness = clouds.layer.y - clouds.layer.x;
    let count = i32(clouds.steps.x);
    let step = (end - begin) / f32(count);
    let cos_light = dot(direction, clouds.to_light.xyz);
    let has_light = any(clouds.light.rgb > vec3<f32>(1e-4));
    // Seen against the light, edges are bright; with the light behind the eye they
    // are a little darker than the rest (Schneider's powder).
    let powder = 0.55 * saturate(0.5 - 0.5 * cos_light);

    var color = vec3<f32>(0.0);
    var open = 1.0;
    var far = 0.0;
    var weight = 0.0;
    var t = begin + step * offset;
    for (var i = 0; i < count; i++) {
        let at = eye + direction * t;
        let height = at.y + t * t * bend;
        let part = (height - clouds.layer.x) / thickness;
        let density = cloud_density(at, part, true);
        if density > 0.0 {
            let taken = density * clouds.layer.z;
            let left = exp(-taken * step);
            // From the sky above and, below, from the ground.
            let above = mix(0.5, 1.0, smoothstep(0.0, 0.75, part)) * (1.0 - 0.35 * density);
            var light = sky.cloud_shade.rgb * above
                + sky.ground.rgb * 0.3 * (1.0 - smoothstep(0.0, 0.5, part));
            if has_light {
                let edge = 1.0 - powder * exp(-density * 9.0);
                light += clouds.light.rgb * lit_part(at, height, cos_light) * edge;
            }
            let share = open * (1.0 - left);
            color += light * share;
            far += t * share;
            weight += share;
            open *= left;
            if open < 0.01 {
                open = 0.0;
                break;
            }
        }
        t += step;
    }
    if weight <= 0.0 {
        return nothing;
    }
    let distance = far / weight;
    // The air in between has the colour of the sky behind them, but still nothing
    // that shines gets through a cloud.
    let clear = exp(-pow(distance / clouds.steps.z, 1.4));
    color = mix(haze_color(direction) * (1.0 - open), color, clear);
    // None at all where the layer would end.
    let there = smoothstep(0.012, 0.085, direction.y);
    return Seen(
        vec4<f32>(color * there, 1.0 - (1.0 - open) * there),
        vec4<f32>(distance, 0.0, 0.0, 0.0),
    );
}

// Where the camera looks to at a place of the picture.
fn direction_at(uv: vec2<f32>) -> vec3<f32> {
    let x = uv.x * 2.0 - 1.0;
    let y = 1.0 - uv.y * 2.0;
    let direction = globals.view_forward + globals.view_right * x + globals.view_up * y;
    return normalize(direction.xyz);
}

@fragment
fn fs_walk(in: FullOutput) -> Seen {
    // The pixel of the whole picture that this one is for.
    let pixel = floor(in.clip_position.xy) * 2.0 + clouds.now.xy;
    // Another place between the steps for each pixel (Jimenez 2014), and each time
    // that it is new: the mean of them has no steps.
    let mine = fract(52.9829189 * fract(dot(pixel, vec2<f32>(0.06711056, 0.00583715))));
    let offset = fract(mine + clouds.steps.w);
    return walk(direction_at((pixel + 0.5) / clouds.sizes.xy), offset);
}

// The light that is left below the clouds.
@fragment
fn fs_shadow(in: FullOutput) -> @location(0) vec4<f32> {
    let uv = in.clip_position.xy / vec2<f32>(256.0);
    let ground = clouds.shadow.xy + (uv - 0.5) * clouds.shadow.z;
    let thickness = clouds.layer.y - clouds.layer.x;
    // At most as slanted as the slope says, or the last sun would look through
    // kilometres of cloud.
    let along = length(vec3<f32>(clouds.slope.x, 1.0, clouds.slope.y));
    var depth = 0.0;
    for (var i = 0; i < 7; i++) {
        let part = (f32(i) + 0.4) / 7.0;
        let up = clouds.layer.x + part * thickness;
        let at = ground + clouds.slope.xy * (up - clouds.slope.z);
        depth += cloud_density(vec3<f32>(at.x, up, at.y), part, false);
    }
    depth *= thickness / 7.0 * min(along, 2.0) * clouds.layer.z;
    let left = exp(-depth * 0.22);
    return vec4<f32>(mix(1.0, left, clouds.shadow.w), 0.0, 0.0, 1.0);
}
