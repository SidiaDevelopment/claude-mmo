// What comes before and after the walk through the clouds of `plumes.wgsl`, which
// happens in pictures of half the width and height: how far the scene is there,
// and laying such a picture over the scene without a blurred or jagged edge where
// something solid stands in the cloud. Compiled after `plume_share.wgsl`.

// The only place where clouds read the depth of the scene itself.
@group(1) @binding(1) var scene_depth: texture_depth_multisampled_2d;
// What `fs_depth` made of it, and a cloud. Only read by `fs_join`.
@group(1) @binding(2) var half_depth: texture_2d<f32>;
@group(1) @binding(3) var plume_picture: texture_2d<f32>;

// Pixels that differ in depth by this part of the length of the box still count
// as one surface.
const ONE_SURFACE: f32 = 0.01;

// How far the scene is at a pixel of the frame, in metres along the camera's axis.
fn metres_at(pixel: vec2<i32>) -> f32 {
    let d = textureLoad(scene_depth, pixel, 0);
    return plume_settings.near * plume_settings.far
        / (plume_settings.far - d * (plume_settings.far - plume_settings.near));
}

// One distance for two by two pixels: the nearest and the farthest in turns, like
// the fields of a chessboard. So beside every edge there are pixels for what is in
// front and for what is behind, and `fs_join` finds one that fits.
@fragment
fn fs_depth(in: PlumeOutput) -> @location(0) vec4<f32> {
    let texel = vec2<i32>(in.clip_position.xy);
    let last = vec2<i32>(plume_settings.size) - 1;
    var nearest = plume_settings.far;
    var farthest = 0.0;
    for (var i = 0; i < 4; i++) {
        let beside = vec2<i32>(i & 1, i >> 1u);
        let metres = metres_at(min(texel * 2 + beside, last));
        nearest = min(nearest, metres);
        farthest = max(farthest, metres);
    }
    let light_field = ((texel.x + texel.y) & 1) == 0;
    return vec4<f32>(select(farthest, nearest, light_field), 0.0, 0.0, 1.0);
}

// The four nearest pixels of the half picture, mixed as a filter would do it, but
// those count little where the line of sight ended at something else.
@fragment
fn fs_join(in: PlumeOutput) -> @location(0) vec4<f32> {
    let reach = plume_settings.sights[in.plume].reach;
    let metres = metres_at(vec2<i32>(in.clip_position.xy));
    if metres <= reach.x {
        // All of the cloud is behind it.
        discard;
    }
    // Behind the cloud it makes no difference how far something is.
    let here = min(metres, reach.y);
    let at = in.clip_position.xy * 0.5 - 0.5;
    let first = vec2<i32>(floor(at));
    let part = fract(at);
    let last = vec2<i32>(textureDimensions(half_depth)) - 1;
    let same = (reach.y - reach.x) * ONE_SURFACE + 1e-3;
    var sum = vec4<f32>(0.0);
    var weights = 0.0;
    for (var i = 0; i < 4; i++) {
        let beside = vec2<i32>(i & 1, i >> 1u);
        let texel = clamp(first + beside, vec2<i32>(0), last);
        let there = clamp(textureLoad(half_depth, texel, 0).r, reach.x, reach.y);
        let fits = same / (same + abs(there - here));
        let share = mix(1.0 - part, part, vec2<f32>(beside));
        let weight = share.x * share.y * fits * fits;
        sum += textureLoad(plume_picture, texel, 0) * weight;
        weights += weight;
    }
    let smoke = sum / max(weights, 1e-9);
    if smoke.a <= 0.0 {
        discard;
    }
    return smoke;
}
