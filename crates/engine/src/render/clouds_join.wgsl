// Puts the pixels of this frame and those of the last ones together. Clouds are so
// far away that it is known where each was seen before. Behind `clouds.wgsl`.

@group(2) @binding(0) var new_color: texture_2d<f32>;
@group(2) @binding(1) var new_distance: texture_2d<f32>;
@group(2) @binding(2) var old_color: texture_2d<f32>;
@group(2) @binding(3) var old_known: texture_2d<f32>;
@group(2) @binding(4) var smoothly: sampler;

struct Joined {
    @location(0) color: vec4<f32>,
    // How often the pixel was calculated itself, 1 is COUNTED; 0: it is a mean of
    // others.
    @location(1) known: vec4<f32>,
}

const COUNTED: f32 = 32.0;

// After how many times a pixel does without its neighbours.
const ALONE: f32 = 6.0;

// The mean of sixteen new pixels: a single one is only a few places in a cloud.
fn smoothed(place: vec2<f32>) -> vec4<f32> {
    let step = 1.0 / clouds.sizes.zw;
    return 0.25 * (textureSampleLevel(new_color, smoothly, place + step * vec2<f32>(-1.0, -1.0), 0.0)
        + textureSampleLevel(new_color, smoothly, place + step * vec2<f32>(1.0, -1.0), 0.0)
        + textureSampleLevel(new_color, smoothly, place + step * vec2<f32>(-1.0, 1.0), 0.0)
        + textureSampleLevel(new_color, smoothly, place + step, 0.0));
}

@fragment
fn fs_join(in: FullOutput) -> Joined {
    let pixel = floor(in.clip_position.xy);
    let uv = in.clip_position.xy / clouds.sizes.xy;
    // The new pixels lie a little aside in each frame.
    let place = ((pixel - clouds.now.xy) * 0.5 + 0.5) / clouds.sizes.zw;
    let is_new = all(vec2<u32>(pixel) % 2u == vec2<u32>(clouds.now.xy));
    let mine = vec2<i32>(pixel) / 2;
    let fresh = textureLoad(new_color, mine, 0);
    var between = fresh;
    if !is_new {
        between = textureSampleLevel(new_color, smoothly, place, 0.0);
    }

    // Where this was in the last frame.
    let distance = textureLoad(new_distance, mine, 0).r;
    let then = direction_at(uv) * distance + clouds.moved.xyz;
    let ahead = dot(then, clouds.old_forward.xyz);
    let side = vec2<f32>(
        dot(then, clouds.old_right.xyz) / dot(clouds.old_right.xyz, clouds.old_right.xyz),
        -dot(then, clouds.old_up.xyz) / dot(clouds.old_up.xyz, clouds.old_up.xyz),
    ) / max(ahead, 1e-3);
    let old_uv = side * 0.5 + 0.5;
    if clouds.now.z == 0.0 || ahead <= 0.0 || any(old_uv < vec2<f32>(0.0)) || any(old_uv > vec2<f32>(1.0)) {
        // It was not in the picture.
        return Joined(smoothed(place), vec4<f32>(select(0.0, 1.0 / COUNTED, is_new)));
    }
    var old = textureLoad(old_color, vec2<i32>(pixel), 0);
    var known = textureLoad(old_known, vec2<i32>(pixel), 0).r;
    let shift = abs(old_uv - uv) * clouds.sizes.xy;
    // Not for less than that: reading between pixels again and again would blur a
    // picture that stands still.
    if max(shift.x, shift.y) > 0.02 {
        old = sharp_read(old_color, smoothly, old_uv);
        known = textureSampleLevel(old_known, smoothly, old_uv, 0.0).r;
    }
    if is_new {
        // The mean of all, or if something moves of the latest. If nothing does, the
        // picture is finished at some time and stands still.
        let count = round(known * COUNTED);
        var share = max(1.0 / (count + 1.0), clouds.now.w);
        if clouds.now.w > 0.0 {
            // Reading between pixels blurs what is old.
            share = max(share, 0.35 * saturate(max(shift.x, shift.y) * 0.25));
        } else if count >= COUNTED {
            share = 0.0;
        }
        var latest = fresh;
        if count < ALONE {
            latest = mix(smoothed(place), fresh, count / ALONE);
        }
        return Joined(mix(old, latest, share), vec4<f32>((count + 1.0) / COUNTED));
    }
    // What was only a guess is guessed again.
    if known * COUNTED < 1.0 {
        between = smoothed(place);
    }
    return Joined(mix(between, old, saturate(known * COUNTED)), vec4<f32>(known));
}
