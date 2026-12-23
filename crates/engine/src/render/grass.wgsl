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
    // Of tips that have turned to straw.
    dry: vec4<f32>,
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
    // Of the plant: place in the patch, and rotation with slope.
    @location(2) place: vec4<f32>,
    // Height, width, two random numbers.
    @location(3) form: vec4<f32>,
    // And how dry the tips are.
    @location(4) tint: vec4<f32>,
}

struct GrassVertex {
    world: vec3<f32>,
    root: vec3<f32>,
    // As it would be without wind, for the shadow.
    calm: vec3<f32>,
    normal: vec3<f32>,
    // Of the ground.
    up: vec3<f32>,
    // 0 near the camera, 1 where the grass ends.
    fade: f32,
}

// Metres, as it has grown: not smaller far away, and the same whatever else
// stands in the patch, or the squares could be told apart.
fn grown_height(in: GrassInput) -> f32 {
    return grass.form.x * in.form.x * in.blade.z;
}

// Where the wind bends a blade to.
fn wind_at(root: vec2<f32>, random: f32) -> vec2<f32> {
    return wind_push(root, random, scene.wind, scene.gusts);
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

// See `turn_and_slope` in `grass.rs`: the rotation, and how much the ground
// rises along x and z.
fn turn_and_slope(packed: f32) -> vec3<f32> {
    let bits = u32(packed * 65535.0 + 0.5);
    if bits < 0x8000u {
        return vec3<f32>(f32(bits) / 32768.0 * 6.2831853, 0.0, 0.0);
    }
    let slope = vec2<f32>(f32((bits >> 5u) & 31u), f32(bits & 31u)) - 15.0;
    return vec3<f32>(f32((bits >> 10u) & 31u) / 32.0 * 6.2831853, slope * (0.9 / 15.0));
}

fn grow(in: GrassInput) -> GrassVertex {
    let turn_slope = turn_and_slope(in.place.w);
    let turn = turn_slope.x;
    let slope = turn_slope.yz;
    let c = cos(turn);
    let s = sin(turn);
    let turned = mat2x2<f32>(c, s, -s, c);
    let middle = grass.origin.xyz + in.place.xyz * grass.size.xyz;
    let offset = turned * in.at.zw;
    let root = middle + vec3<f32>(offset.x, dot(offset, slope), offset.y);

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

    let grown = grown_height(in);
    let height = grown * size;
    // Short grass is stiff; long blades hang over and give way to the wind.
    let supple = mix(0.7, 1.25, smoothstep(0.1, 0.5, grown));
    // Fewer blades are wider ones, and none is much narrower than a pixel: that
    // would glitter.
    let width = max(
        grass.form.y * in.form.y * min(1.0 / sqrt(thin), 2.0),
        distance * scene.view.w * 0.8,
    ) * size;

    let lean = turned * in.blade.xy;
    let push = pushed(root);
    var bend = lean * in.blade.w * (0.5 + in.form.w) * supple * (1.0 - push.z);
    let calm = bend;
    bend += wind_at(root.xz, in.form.z) * supple * (1.0 - 0.8 * push.z) + push.xy * 0.95;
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
    out.up = normalize(vec3<f32>(-slope.x, 1.0, -slope.y));
    out.fade = fade;
    return out;
}

fn grass_ambient(root: vec3<f32>, normal: vec3<f32>) -> vec3<f32> {
    if grass.form.z * globals.baked.y != 0.0 {
        let at = root.xz - grass.origin.xz;
        let uv = grass.map.xy + grass.map.zw * at.x + grass.map_z.xy * at.y;
        return textureSampleLevel(lightmap, lightmap_sampler, uv, 0.0).rgb * globals.detail.z;
    }
    if grass.form.w * globals.baked.x != 0.0 {
        return cube_light(grass.cube_xy, grass.cube_z.xy, normal) * globals.detail.z;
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
    let normal = normalize(blade.up + facing * softness);

    // Far away nearly only tips are seen; what is left has to be the ground.
    let far = smoothstep(0.0, 0.8, blade.fade);
    let tint = in.tint.rgb * in.tint.rgb * 2.0;
    let height = saturate(grown_height(in) / 0.35);
    let tip = mix(grass.tip.rgb, grass.dry.rgb, in.tint.a * smoothstep(0.3, 1.0, t));
    let color = mix(
        mix(grass.root.rgb, tip, t * mix(0.75, 1.0, height)),
        grass.ground.rgb,
        far,
    ) * tint;
    // Between the blades little light gets down.
    let open = mix(mix(0.5, 1.0, smoothstep(0.0, 0.7, t)), 1.0, far);

    let sun = thin_visibility(blade.calm);
    // Light that comes through the blades when the sun is behind them.
    let through = pow(saturate(dot(-to_eye / max(distance, 1e-3), to_light)), 4.0)
        * 0.6 * t * (1.0 - far);
    let direct = globals.light_color.rgb * (max(dot(normal, to_light), 0.0) + through) * sun;
    var light = (grass_ambient(blade.root, normal) + direct) * open;
    if has_local_lights() {
        light += local_light_soft(blade.calm, blade.world, normal, 0.2, true) * open;
    }

    var out: GrassOutput;
    out.clip_position = globals.view_projection * vec4<f32>(blade.world, 1.0);
    out.color = show_cascade(color * light, blade.world);
    out.distance = distance;
    out.world = blade.world;
    return out;
}

@fragment
fn fs_grass(in: GrassOutput) -> @location(0) vec4<f32> {
    if has_sky() {
        return vec4<f32>(with_sky_fog(in.color, in.world), 1.0);
    }
    return vec4<f32>(with_fog(in.color, in.distance), 1.0);
}

@vertex
fn vs_grass_shadow(in: GrassInput) -> @builtin(position) vec4<f32> {
    return globals.light_view_projection * vec4<f32>(grow(in).world, 1.0);
}

@vertex
fn vs_grass_depth(in: GrassInput) -> @builtin(position) vec4<f32> {
    return globals.view_projection * vec4<f32>(grow(in).world, 1.0);
}
