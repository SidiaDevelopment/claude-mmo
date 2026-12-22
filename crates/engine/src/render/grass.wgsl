// Grass. Each instance is a plant of one or more blades; see `grass.rs`. The
// light is calculated for each vertex: blades are so thin that nothing would be
// gained by doing it for each pixel.

struct GrassScene {
    // Where the wind blows to (x, z), its strength, angle of the flutter.
    wind: vec4<f32>,
    // Angles of the gusts, which move with the time.
    gusts: vec4<f32>,
    // Distance up to which all blades are drawn, distance at which they begin to
    // get shorter, 1 / (end - start), size of a pixel at a distance of 1.
    view: vec4<f32>,
    // Position and radius.
    pushers: array<vec4<f32>, 16>,
}

struct Patch {
    // Lowest corner; density.
    origin: vec4<f32>,
    // To the highest corner; number of all plants.
    size: vec4<f32>,
    // Height and width of the largest blade; 1 if there is a place in the light
    // map; 1 if there is an ambient cube.
    form: vec4<f32>,
    // In the light map: the origin, and how far it is for a metre along x...
    map: vec4<f32>,
    // ...and along z.
    map_z: vec4<f32>,
    root: vec4<f32>,
    tip: vec4<f32>,
    // Colour of the ground; how far the blades lean.
    ground: vec4<f32>,
    cube_xy: vec4<u32>,
    // The rest of the cube, then a bit for each pusher that is near.
    cube_z: vec4<u32>,
}

@group(1) @binding(0) var<uniform> scene: GrassScene;
@group(1) @binding(1) var<uniform> grass: Patch;

struct GrassInput {
    @builtin(instance_index) index: u32,
    // Of the mesh: side (-1 to 1, 0 at the tip), part of the height, place of the
    // blade in the plant.
    @location(0) at: vec4<f32>,
    // Direction in which the blade leans, part of the plant's height, how much it
    // leans.
    @location(1) blade: vec4<f32>,
    // Of the plant: place in the patch and rotation.
    @location(2) place: vec4<f32>,
    // Height, width, two random numbers.
    @location(3) form: vec4<f32>,
    @location(4) tint: vec4<f32>,
}

struct GrassVertex {
    world: vec3<f32>,
    root: vec3<f32>,
    // As it would be without wind, for the shadow.
    calm: vec3<f32>,
    normal: vec3<f32>,
    // 0 near the camera, 1 where the grass ends.
    fade: f32,
}

// Where the wind bends a blade to.
fn wind_at(root: vec2<f32>, random: f32) -> vec2<f32> {
    let along = dot(root, scene.wind.xy);
    let across = dot(root, vec2<f32>(-scene.wind.y, scene.wind.x));
    // Waves of different lengths that never repeat together: patches of stronger
    // wind that cross the field.
    let large = sin(along * 0.21 - scene.gusts.x + 1.3 * sin(across * 0.13 + scene.gusts.y));
    let small = sin(along * 0.83 - scene.gusts.z + 1.7 * sin(across * 0.47 - scene.gusts.y));
    let gust = saturate(0.5 + 0.38 * large + 0.16 * small);
    let turn = random * 6.2831853;
    // Whole multiples, or it would jump when the angle starts again.
    let flutter = sin(scene.wind.w * (3.0 + floor(random * 2.999)) + turn);
    let strength = scene.wind.z;
    let push = strength * (0.15 + 0.95 * gust * gust) + strength * 0.13 * flutter;
    let sideways = strength * 0.10 * sin(scene.wind.w * 3.0 + turn * 3.0);
    return scene.wind.xy * push + vec2<f32>(-scene.wind.y, scene.wind.x) * sideways;
}

// Direction and strength with which bodies push a blade aside.
fn pushed(root: vec3<f32>) -> vec3<f32> {
    var sum = vec3<f32>(0.0);
    var near = grass.cube_z.z;
    while near != 0u {
        let pusher = scene.pushers[firstTrailingBit(near)];
        near &= near - 1u;
        let away = root - pusher.xyz;
        let distance = length(away.xz);
        let amount = (1.0 - smoothstep(0.35, 1.0, distance / pusher.w))
            * saturate(2.0 - abs(away.y));
        sum += vec3<f32>(away.xz / max(distance, 1e-3), 1.0) * amount;
    }
    return vec3<f32>(sum.xy, min(sum.z, 1.0));
}

fn grow(in: GrassInput) -> GrassVertex {
    let turn = in.place.w * 6.2831853;
    let c = cos(turn);
    let s = sin(turn);
    let turned = mat2x2<f32>(c, s, -s, c);
    let middle = grass.origin.xyz + in.place.xyz * grass.size.xyz;
    let offset = turned * in.at.zw;
    let root = middle + vec3<f32>(offset.x, 0.0, offset.y);

    // The same as in `share_at`: the plants are in random order, so those with
    // the highest numbers are missing first. They get smaller before that.
    let distance = distance(middle, globals.camera_position.xyz);
    let thin = min(1.0, scene.view.x / max(distance, 1e-3));
    let share = grass.origin.w * thin;
    let soon = grass.origin.w * min(1.0 - thin, 0.15);
    let rank = (f32(in.index) + 0.5) / grass.size.w;
    let left = saturate((share - rank) / max(soon, 1e-5));
    let fade = saturate((distance - scene.view.y) * scene.view.z);
    let size = left * (1.0 - fade * fade);

    let height = grass.form.x * in.form.x * in.blade.z * size;
    // Fewer blades are wider ones, and none is much narrower than a pixel: that
    // would glitter.
    let width = max(
        grass.form.y * in.form.y * min(1.0 / sqrt(thin), 2.0),
        distance * scene.view.w * 0.8,
    ) * size;

    let lean = turned * in.blade.xy;
    let push = pushed(root);
    var bend = lean * in.blade.w * (0.5 + in.form.w) * (1.0 - push.z);
    let calm = bend;
    bend += wind_at(root.xz, in.form.z) * (1.0 - 0.8 * push.z) + push.xy * 0.95;
    bend *= min(1.0, 0.95 / max(length(bend), 1e-3));

    // The blade keeps about its length when it bends.
    let t = in.at.y;
    let sunk = -0.03 * (1.0 - t);
    let lower = (1.0 - 0.45 * dot(bend, bend) * t) * (1.0 - 0.35 * push.z);
    let side = vec3<f32>(-lean.y, 0.0, lean.x);
    var out: GrassVertex;
    out.root = root;
    out.world = root
        + vec3<f32>(bend.x * t * t, t * lower, bend.y * t * t) * height
        + side * (in.at.x * 0.5 * width)
        + vec3<f32>(0.0, sunk, 0.0);
    out.calm = root + vec3<f32>(calm.x * t * t, t, calm.y * t * t) * height;
    let along = vec3<f32>(bend.x * 2.0 * t, lower, bend.y * 2.0 * t);
    out.normal = normalize(cross(side, along));
    out.fade = fade;
    return out;
}

// Like `light_visibility`, from fewer samples: nobody sees the edge of a shadow
// on grass.
fn grass_visibility(world: vec3<f32>) -> f32 {
    if globals.shadow.w == 0.0 {
        return 1.0;
    }
    let texel = globals.shadow.x;
    let position = world - globals.light_direction.xyz * texel * 2.0;
    let clip = globals.light_view_projection * vec4<f32>(position, 1.0);
    let edge = max(abs(clip.x), abs(clip.y));
    if edge >= 1.0 || clip.z >= 1.0 {
        return 1.0;
    }
    let uv = clip.xy * vec2<f32>(0.5, -0.5) + 0.5;
    let step = 1.0 / globals.shadow.y;
    let sum = lit_at(uv + vec2<f32>(-step, 0.0), clip.z) + lit_at(uv + vec2<f32>(step, 0.0), clip.z);
    return mix(sum * 0.5, 1.0, smoothstep(0.8, 1.0, edge));
}

fn grass_ambient(root: vec3<f32>, normal: vec3<f32>) -> vec3<f32> {
    if grass.form.z * globals.baked.y != 0.0 {
        let at = root.xz - grass.origin.xz;
        let uv = grass.map.xy + grass.map.zw * at.x + grass.map_z.xy * at.y;
        return textureSampleLevel(lightmap, lightmap_sampler, uv, 0.0).rgb;
    }
    if grass.form.w * globals.baked.x != 0.0 {
        return cube_light(grass.cube_xy, grass.cube_z.xy, normal);
    }
    return ambient_from(normal);
}

struct GrassOutput {
    @builtin(position) clip_position: vec4<f32>,
    @location(0) color: vec3<f32>,
    @location(1) distance: f32,
    @location(2) world: vec3<f32>,
}

@vertex
fn vs_grass(in: GrassInput) -> GrassOutput {
    let blade = grow(in);
    let t = in.at.y;
    let to_eye = globals.camera_position.xyz - blade.world;
    let distance = length(to_eye);
    let to_light = -globals.light_direction.xyz;

    // Both sides look the same. Real normals would make every blade a facet that
    // flickers; mostly up, the field is as bright as the ground below it.
    let facing = blade.normal * select(-1.0, 1.0, dot(blade.normal, to_eye) >= 0.0);
    let softness = mix(0.45, 0.0, smoothstep(0.3, 1.0, blade.fade));
    let normal = normalize(vec3<f32>(0.0, 1.0, 0.0) + facing * softness);

    // Far away nearly only tips are seen; what is left has to be the ground.
    let far = smoothstep(0.0, 0.8, blade.fade);
    let tint = in.tint.rgb * in.tint.rgb * 2.0;
    let height = in.form.x * in.blade.z;
    let color = mix(
        mix(grass.root.rgb, grass.tip.rgb, t * mix(0.75, 1.0, height)),
        grass.ground.rgb,
        far,
    ) * tint;
    // Between the blades little light gets down.
    let open = mix(mix(0.5, 1.0, smoothstep(0.0, 0.7, t)), 1.0, far);

    let sun = grass_visibility(blade.calm);
    // Light that comes through the blades when the sun is behind them.
    let through = pow(saturate(dot(-to_eye / max(distance, 1e-3), to_light)), 4.0)
        * 0.6 * t * (1.0 - far);
    let direct = globals.light_color.rgb * (max(dot(normal, to_light), 0.0) + through) * sun;
    let light = (grass_ambient(blade.root, normal) + direct) * open;

    var out: GrassOutput;
    out.clip_position = globals.view_projection * vec4<f32>(blade.world, 1.0);
    out.color = color * light;
    out.distance = distance;
    out.world = blade.world;
    return out;
}

@fragment
fn fs_grass(in: GrassOutput) -> @location(0) vec4<f32> {
    if has_sky() {
        return vec4<f32>(tone_map(with_sky_fog(in.color, in.world)), 1.0);
    }
    return vec4<f32>(with_fog(tone_map(in.color), in.distance), 1.0);
}

@vertex
fn vs_grass_shadow(in: GrassInput) -> @builtin(position) vec4<f32> {
    return globals.light_view_projection * vec4<f32>(grow(in).world, 1.0);
}

@vertex
fn vs_grass_depth(in: GrassInput) -> @builtin(position) vec4<f32> {
    return globals.view_projection * vec4<f32>(grow(in).world, 1.0);
}
