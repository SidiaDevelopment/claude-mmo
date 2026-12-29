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
    // Of the light: the direction to it, and its colour up there; where between two
    // steps to it to look.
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
    // How far along x and z a beam of light gets for a metre up, the height that the
    // picture of the shadows is for, and how large everything is.
    slope: vec4<f32>,
    // How far the camera has moved since the last frame, compared with the clouds.
    moved: vec4<f32>,
    // As `view_forward` and so on, in the last frame.
    old_forward: vec4<f32>,
    old_right: vec4<f32>,
    old_up: vec4<f32>,
    // Of a front: the direction that it moves to, how far it is along that, 1 / the
    // metres in which one side becomes the other. All 0 without one.
    front: vec4<f32>,
    // Ahead of it and behind it: how much of the sky is covered, how bright it is.
    sides: vec4<f32>,
}

@group(1) @binding(0) var<uniform> clouds: CloudModel;
@group(1) @binding(1) var cloud_shape: texture_3d<f32>;
@group(1) @binding(2) var cloud_detail: texture_3d<f32>;
@group(1) @binding(3) var repeating: sampler;

// Metres after which each repeats, at a scale of 1; the same is in `clouds.rs`.
const MAP_LARGE: f32 = 26000.0;
const MAP_SMALL: f32 = 9400.0;
const SHAPE: f32 = 3900.0;
const DETAIL: f32 = 640.0;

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

// How bright it is at the last place, compared with above the camera.
var<private> shade_here: f32 = 1.0;

// How much of the sky is covered around a place. `lump`: 0 to 1, so that a front is
// no straight line.
fn share_at(at: vec2<f32>, lump: f32) -> f32 {
    if clouds.front.w == 0.0 {
        return clouds.layer.w;
    }
    let ahead = dot(at, clouds.front.xy) - clouds.front.z + (lump - 0.5) * 5000.0;
    let passed = 1.0 - smoothstep(-0.5, 0.5, ahead * clouds.front.w);
    shade_here = mix(clouds.sides.y, clouds.sides.w, passed);
    return mix(clouds.sides.x, clouds.sides.z, passed);
}

// The sky itself is as bright as above the camera. Where the weather is another one
// it is not: what that adds, in the place where this line of sight gets to the clouds.
fn other_sky(direction: vec3<f32>) -> vec3<f32> {
    if clouds.front.w == 0.0 || direction.y <= 0.0 {
        return vec3<f32>(0.0);
    }
    let eye = globals.camera_position.xyz;
    let far = min(distance_to(clouds.layer.x - eye.y, direction.y), FARTHEST);
    share_at(eye.xz + direction.xz * far, 0.5);
    let more = clamp(shade_here - 1.0, -0.7, 4.0) * smoothstep(0.0, 0.14, direction.y);
    return calm_haze(direction) * more;
}

// How much cloud there is at a place on the map: 0 none, 1 closed. Groups of clouds
// with blue between them, and in the groups the single masses. Without the small
// parts of the map: they would become walls and folds from the bottom to the top.
fn cover_at(at: vec2<f32>) -> f32 {
    let place = at / clouds.slope.w;
    let group = textureSampleLevel(cloud_noise, repeating, place / MAP_LARGE + clouds.map_offsets.xy, 1.5).r;
    let mass = textureSampleLevel(cloud_noise, repeating, place / MAP_SMALL + clouds.map_offsets.zw, 2.0).g;
    let share = share_at(at, group);
    let least = 0.80 - 0.85 * share + 0.5 * saturate(1.0 - share / 0.15);
    // A wide rise: the masses grow together, and thin out slowly at their sides.
    return smoothstep(least - 0.12, least + 0.55, 1.3 * group + 0.3 * mass - 0.3);
}

// Part of the height of the layer that a cloud reaches: those in the middle of a
// group are towers.
fn top_at(cover: f32) -> f32 {
    // Like a dome, not like a tent.
    let aside = 1.0 - cover;
    return 1.0 - 0.82 * aside * aside * aside;
}

// Between 0 and 1: where between two steps to the light to look.
var<private> scatter: f32;

// What `cloud_density` has found out about the map at its last place.
var<private> cover_here: f32;

// How thick the cloud is, 0 to 1. `part`: of the height of the layer. `fine`: with
// frayed edges.
fn cloud_density(at: vec3<f32>, part: f32, fine: bool) -> f32 {
    if part <= 0.0 || part >= 1.0 {
        return 0.0;
    }
    let cover = cover_at(at.xz);
    cover_here = cover;
    let top = top_at(cover);
    if cover <= 0.0 || part >= top {
        return 0.0;
    }
    // Not one flat floor: at the sides of a mass the underside is higher, and it
    // begins slowly, so that the lumps hang down to different heights.
    let aside = 1.0 - cover;
    let low = 0.16 * aside * aside;
    if part <= low - 0.03 {
        return 0.0;
    }
    let form = smoothstep(low - 0.03, low + 0.2, part)
        * (1.0 - smoothstep(mix(low, top, 0.45), top, part));
    let place = at / clouds.slope.w;
    let shape = textureSampleLevel(cloud_shape, repeating, place / SHAPE + clouds.shape_offset.xyz, 0.0).r;
    let least = 0.86 - 0.72 * cover;
    let whole = (shape * form - least) / (1.0 - least);
    if whole <= 0.0 {
        return 0.0;
    }
    if !fine {
        return saturate(whole * 2.8 - 0.4);
    }
    // Longer than wide, so that much of it is left when it is seen from below.
    let near = place * vec3<f32>(1.0, 0.55, 1.0) / DETAIL + clouds.detail_offset.xyz;
    // Four times as often it still repeats together with the offset.
    let small = textureSampleLevel(cloud_detail, repeating, near, 0.0).r * 0.66
        + textureSampleLevel(cloud_detail, repeating, near * 4.0, 0.0).r * 0.34;
    // Threads below, round heads above.
    let frayed = mix(small, 1.0 - small, saturate(part * 25.0));
    // A slow rise from nothing: the edges fade into the air.
    let rest = saturate((whole - 0.9 * frayed * (1.0 - whole)) * 1.7);
    return rest * rest * (3.0 - 2.0 * rest) * mix(0.55, 1.0, smoothstep(low, low + 0.25, part));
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
    var step = 38.0;
    for (var i = 0; i < i32(clouds.steps.y); i++) {
        let there = distance + step * scatter;
        let p = at + clouds.to_light.xyz * there;
        let part = (height + clouds.to_light.y * there - clouds.layer.x) / thickness;
        // The near ones make the small shadows between the heads.
        depth += cloud_density(p, part, i < 1) * step;
        distance += step;
        step *= 2.3;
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
    let behind = other_sky(direction);
    let nothing = Seen(vec4<f32>(behind, 1.0), vec4<f32>(FARTHEST, 0.0, 0.0, 0.0));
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
    var light = vec3<f32>(0.0);
    var shade = 1.0;
    // Far from any cloud the steps are longer.
    for (var i = 0; i < count && t < end; i++) {
        let at = eye + direction * t;
        let height = at.y + t * t * bend;
        let part = (height - clouds.layer.x) / thickness;
        cover_here = 0.0;
        let density = cloud_density(at, part, true);
        if density > 0.0 {
            let here = shade_here;
            let taken = density * clouds.layer.z;
            let left = exp(-taken * step);
            // What is behind much of the cloud adds little: like the place before it.
            if open > 0.12 || weight == 0.0 {
                light = light_at(at, height, part, density, cos_light, powder, has_light) * here;
            }
            let share = open * (1.0 - left);
            color += light * share;
            far += t * share;
            weight += share;
            shade = mix(shade, here, share / max(weight, 1e-6));
            open *= left;
            if open < 0.01 {
                open = 0.0;
                break;
            }
        }
        t += select(step, step * 2.0, cover_here == 0.0);
    }
    if weight <= 0.0 {
        return nothing;
    }
    let distance = far / weight;
    // The air in between has the colour of the sky behind them, but still nothing
    // that shines gets through a cloud.
    let clear = exp(-pow(distance / clouds.steps.z, 1.4));
    color = mix(calm_haze(direction) * (1.0 - open) * mix(1.0, shade, 0.75), color, clear);
    // None at all where the layer would end.
    let there = smoothstep(0.012, 0.085, direction.y);
    let left = 1.0 - (1.0 - open) * there;
    return Seen(
        vec4<f32>(color * there + behind * left, left),
        vec4<f32>(distance, 0.0, 0.0, 0.0),
    );
}

// Light that a place of the clouds sends to the eye.
fn light_at(
    at: vec3<f32>,
    height: f32,
    part: f32,
    density: f32,
    cos_light: f32,
    powder: f32,
    has_light: bool,
) -> vec3<f32> {
    // From the sky: less, the more cloud there is above.
    let cover = cover_here;
    let deep = max(top_at(cover) - part, 0.0) * cover;
    // From below and aside: only what hangs down gets that.
    let lower = part - 70.0 / (clouds.layer.y - clouds.layer.x);
    let hidden = cloud_density(at - vec3<f32>(0.0, 70.0, 0.0), lower, true);
    let aside = (1.0 - hidden) * (1.0 - 0.4 * density);
    var light = sky.cloud_shade.rgb * (0.1 + 0.56 * exp(-3.5 * deep) + 0.3 * aside)
        + sky.ground.rgb * 0.45 * aside * (1.0 - smoothstep(0.0, 0.5, part));
    if has_light {
        let edge = 1.0 - powder * exp(-density * 9.0);
        light += clouds.light.rgb * lit_part(at, height, cos_light) * edge;
    }
    return light;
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
    scatter = fract(mine * 5.3 + clouds.light.w);
    return walk(direction_at((pixel + 0.5) / clouds.sizes.xy), offset);
}

// Metres of a pixel of the shadows; the same is in `clouds.rs`.
const SHADOW_PIXEL: f32 = 3.90625;

// The light that is left below the clouds.
@fragment
fn fs_shadow(in: FullOutput) -> @location(0) vec4<f32> {
    let ground = clouds.shadow.xy + in.clip_position.xy * SHADOW_PIXEL - 0.5 * clouds.shadow.z;
    let thickness = clouds.layer.y - clouds.layer.x;
    // At most as slanted as the slope says, or the last sun would look through
    // kilometres of cloud.
    let along = length(vec3<f32>(clouds.slope.x, 1.0, clouds.slope.y));
    var depth = 0.0;
    for (var i = 0; i < 10; i++) {
        let part = (f32(i) + 0.5) / 10.0;
        let up = clouds.layer.x + part * thickness;
        let at = ground + clouds.slope.xy * (up - clouds.slope.z);
        depth += cloud_density(vec3<f32>(at.x, up, at.y), part, true);
    }
    depth *= thickness / 10.0 * min(along, 2.0) * clouds.layer.z;
    let left = exp(-depth * 1.1);
    return vec4<f32>(mix(1.0, left, clouds.shadow.w), 0.0, 0.0, 1.0);
}
