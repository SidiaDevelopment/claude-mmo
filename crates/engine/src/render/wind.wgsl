// The wind, the same for grass and for meshes. Behind `common.wgsl`.

// Where the wind pushes something that stands at `root`; 1 is a storm. `wind`
// and `gusts` as in `GrassScene`.
fn wind_push(root: vec2<f32>, random: f32, wind: vec4<f32>, gusts: vec4<f32>) -> vec2<f32> {
    let along = dot(root, wind.xy);
    let across = dot(root, vec2<f32>(-wind.y, wind.x));
    // Waves of different lengths that never repeat together: patches of stronger
    // wind that cross the field.
    let large = sin(along * 0.21 - gusts.x + 1.3 * sin(across * 0.13 + gusts.y));
    let small = sin(along * 0.83 - gusts.z + 1.7 * sin(across * 0.47 - gusts.y));
    let gust = saturate(0.5 + 0.38 * large + 0.16 * small);
    let turn = random * 6.2831853;
    // Whole multiples, or it would jump when the angle starts again.
    let flutter = sin(wind.w * (3.0 + floor(random * 2.999)) + turn);
    let strength = wind.z;
    let push = strength * (0.15 + 0.95 * gust * gust) + strength * 0.13 * flutter;
    let sideways = strength * 0.10 * sin(wind.w * 3.0 + turn * 3.0);
    return wind.xy * push + vec2<f32>(-wind.y, wind.x) * sideways;
}
