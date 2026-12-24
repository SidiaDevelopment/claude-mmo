// Sunlight that the sea throws up onto what stands close above it: hulls, posts, stones, the
// underside of a pier. Behind `water_model.wgsl` and `shadow.wgsl`, for meshes. The net of
// bright lines comes from `water_light.wgsl`, which follows the waves of this moment.

// Metres above the calm water from which on it gets weaker, and where it ends: `HIGHEST` in
// `water_light.rs`.
const GLINTS_FADE: f32 = 0.9;
const GLINTS_END: f32 = 2.4;
// Part of the sunlight that comes back up. In nature it is less, but there the eye gets used
// to the dark below a pier.
const GLINTS_SHARE: f32 = 0.7;
// Of that, what is left where the water below lies in the shade: waves throw light sideways
// too, a little way under a pier and around a hull.
const GLINTS_IN_SHADE: f32 = 0.45;

// How much the waves have gathered where light leaves the water. `blur`: metres.
fn thrown_light(at: vec2<f32>, blur: f32) -> f32 {
    let side = f32(textureDimensions(light_map).x);
    var light = 0.0;
    // As `light_through_waves` in `water.wgsl`, but beyond the large square there is none.
    for (var i = 1; i >= 0; i--) {
        let area = water.light_areas[i];
        let size = area.z * side;
        let middle = select(water.light_middles.zw, water.light_middles.xy, i == 0);
        let away = abs(at - middle) / size;
        let share = 1.0 - smoothstep(0.36, 0.47, max(away.x, away.y));
        if share > 0.0 {
            let level = log2(max(blur / area.z, 1.0));
            let there = textureSampleLevel(light_map, sky_sampler, (at - area.xy) / size, level);
            light = mix(light, there[i + 2], share);
        }
    }
    return light;
}

// Light that arrives at a surface from the water below it.
fn light_from_water(world: vec3<f32>, normal: vec3<f32>) -> vec3<f32> {
    let above = world.y - water.place.x;
    if water.glints.z == 0.0 || above <= 0.0 || above >= GLINTS_END {
        return vec3<f32>(0.0);
    }
    let far = distance(world, globals.camera_position.xyz);
    // The light goes on as if it came from a sun below the water.
    let to_light = normalize(vec3<f32>(water.glints.x, -1.0, water.glints.y));
    // Waves spread it, so it also reaches walls that this sun would only graze and the sides
    // of stones, but nothing that lies flat.
    let facing = saturate((dot(normal, to_light) + 0.6) / 1.6) * (1.0 - smoothstep(0.5, 0.95, normal.y));
    var share = GLINTS_SHARE * facing
        // A low sun sheds less on each piece of the water.
        * saturate(-1.5 * globals.light_direction.y)
        // Right above the water light has not come together yet; what is wet there is seen
        // through waves now and then.
        * smoothstep(0.0, 0.25, above) * (1.0 - smoothstep(GLINTS_FADE, GLINTS_END, above))
        * (1.0 - smoothstep(25.0, 45.0, far));
    if share <= 0.002 {
        return vec3<f32>(0.0);
    }
    // Where on the water it was thrown up.
    let source = world.xz + water.glints.xy * above;
    let coast = coast_at(source);
    share *= smoothstep(0.0, 0.3, coast.depth) * (1.0 - stillness(coast));
    if share <= 0.002 {
        return vec3<f32>(0.0);
    }
    let there = vec3<f32>(source.x, water.place.x, source.y);
    let clouds = below_clouds(there);
    var open = clouds;
    if globals.cascades.numbers.x != 0.0 {
        open *= mix(GLINTS_IN_SHADE, 1.0, sun_at(there, vec3<f32>(0.0, 2.0, 0.0), 1.0, true));
    }
    let sun = globals.light_color.rgb * open;
    // As with the net below the water: none under the moon, hardly any below clouds.
    share *= smoothstep(0.25, 1.3, sky_brightness(globals.light_color.rgb) * clouds);
    if share <= 0.002 {
        return vec3<f32>(0.0);
    }
    // Further up lines are wider. Of what is seen at a flat angle a pixel covers more.
    let to_eye = (globals.camera_position.xyz - world) / max(far, 1e-3);
    let pixel = far * length(globals.view_up.xyz) * 0.002 / max(abs(dot(normal, to_eye)), 0.25);
    let gathered = thrown_light(source, max(0.03 * above, pixel));
    // The dark parts between the lines stay dark.
    return sun * (share * min(max(gathered - 0.3, 0.0) * 1.4, 4.0));
}
